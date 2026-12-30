//! Event logging + outbound notifications (Telegram, Discord, generic webhook,
//! Gotify, Pushover, Matrix).

use crate::config::NotificationsCfg;
use parking_lot::Mutex;
use serde_json::json;
use std::fmt;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    StreamerOnline,
    StreamerOffline,
    GainForRaid,
    GainForClaim,
    GainForWatch,
    GainForWatchStreak,
    BetWin,
    BetLose,
    BetRefund,
    BetFilters,
    BetGeneral,
    BetFailed,
    BetStart,
    BonusClaim,
    MomentClaim,
    JoinRaid,
    DropClaim,
    DropStatus,
    ChatMention,
    /// Anything without a dedicated event (never notified).
    Other,
}

impl Event {
    pub fn name(self) -> &'static str {
        use Event::*;
        match self {
            StreamerOnline => "STREAMER_ONLINE",
            StreamerOffline => "STREAMER_OFFLINE",
            GainForRaid => "GAIN_FOR_RAID",
            GainForClaim => "GAIN_FOR_CLAIM",
            GainForWatch => "GAIN_FOR_WATCH",
            GainForWatchStreak => "GAIN_FOR_WATCH_STREAK",
            BetWin => "BET_WIN",
            BetLose => "BET_LOSE",
            BetRefund => "BET_REFUND",
            BetFilters => "BET_FILTERS",
            BetGeneral => "BET_GENERAL",
            BetFailed => "BET_FAILED",
            BetStart => "BET_START",
            BonusClaim => "BONUS_CLAIM",
            MomentClaim => "MOMENT_CLAIM",
            JoinRaid => "JOIN_RAID",
            DropClaim => "DROP_CLAIM",
            DropStatus => "DROP_STATUS",
            ChatMention => "CHAT_MENTION",
            Other => "OTHER",
        }
    }

    /// Map a PubSub reason code ("WATCH", "CLAIM", ...) to its GAIN_FOR_* event.
    pub fn gain_for(reason: &str) -> Event {
        match reason {
            "RAID" => Event::GainForRaid,
            "CLAIM" => Event::GainForClaim,
            "WATCH" => Event::GainForWatch,
            "WATCH_STREAK" => Event::GainForWatchStreak,
            _ => Event::Other,
        }
    }

    pub fn bet_result(kind: &str) -> Event {
        match kind {
            "WIN" => Event::BetWin,
            "LOSE" => Event::BetLose,
            "REFUND" => Event::BetRefund,
            _ => Event::Other,
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

fn wants(events: &[String], e: Event) -> bool {
    events.iter().any(|x| x.eq_ignore_ascii_case(e.name()))
}

pub struct Notifier {
    http: reqwest::Client,
    cfg: NotificationsCfg,
    matrix_token: Mutex<Option<String>>,
    /// Recent events for the web GUI: (unix seconds, message).
    recent: Mutex<std::collections::VecDeque<(f64, String)>>,
}

impl Notifier {
    pub fn new(http: reqwest::Client, cfg: NotificationsCfg) -> Arc<Self> {
        let token = cfg.matrix.as_ref().and_then(|m| m.access_token.clone());
        Arc::new(Notifier { http, cfg, matrix_token: Mutex::new(token), recent: Mutex::new(Default::default()) })
    }

    /// Log an event and fan it out to all configured notifiers (non-blocking).
    pub fn event(self: &Arc<Self>, event: Event, msg: impl Into<String>) {
        let msg = msg.into();
        tracing::info!(target: "tcpm", "{msg}");
        self.remember(msg.clone());
        self.notify(event, msg);
    }

    /// Keep a line for the GUI's activity feed.
    pub fn remember(&self, msg: String) {
        let t = crate::models::now();
        let mut r = self.recent.lock();
        r.push_front((t, msg));
        r.truncate(1000);
    }

    pub fn recent(&self, n: usize) -> Vec<(f64, String)> {
        self.recent.lock().iter().take(n).cloned().collect()
    }

    /// Only push to notifiers (no log line).
    pub fn notify(self: &Arc<Self>, event: Event, msg: String) {
        if event == Event::Other {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            if let Err(e) = me.send_all(event, &msg).await {
                let e = match e.downcast::<reqwest::Error>() {
                    Ok(e) => e.without_url().to_string(), // the address can contain a token
                    Err(e) => e.to_string(),
                };
                tracing::debug!("notification error: {e}");
            }
        });
    }

    async fn send_all(&self, event: Event, msg: &str) -> anyhow::Result<()> {
        let c = &self.cfg;
        if let Some(t) = c.telegram.as_ref().filter(|t| wants(&t.events, event)) {
            self.http
                .post(format!("https://api.telegram.org/bot{}/sendMessage", t.token))
                .form(&[
                    ("chat_id", t.chat_id.to_string()),
                    ("text", msg.to_string()),
                    ("disable_web_page_preview", "true".into()),
                    ("disable_notification", t.disable_notification.to_string()),
                ])
                .send()
                .await?;
        }
        if let Some(d) = c.discord.as_ref().filter(|d| wants(&d.events, event)) {
            self.http
                .post(&d.webhook_api)
                .json(&json!({
                    "content": msg,
                    "username": "Twitch Channel Points Miner",
                    "avatar_url": "https://i.imgur.com/X9fEkhT.png",
                    // The text comes partly from other people: never let it ping anyone.
                    "allowed_mentions": {"parse": []},
                }))
                .send()
                .await?;
        }
        if let Some(w) = c.webhook.as_ref().filter(|w| wants(&w.events, event)) {
            let q = [("event_name", event.name()), ("message", msg)];
            let req = if w.method.eq_ignore_ascii_case("post") {
                self.http.post(&w.endpoint)
            } else {
                self.http.get(&w.endpoint)
            };
            req.query(&q).send().await?;
        }
        if let Some(g) = c.gotify.as_ref().filter(|g| wants(&g.events, event)) {
            self.http
                .post(&g.endpoint)
                .form(&[("message", msg.to_string()), ("priority", g.priority.to_string())])
                .send()
                .await?;
        }
        if let Some(p) = c.pushover.as_ref().filter(|p| wants(&p.events, event)) {
            self.http
                .post("https://api.pushover.net/1/messages.json")
                .form(&[
                    ("user", p.userkey.clone()),
                    ("token", p.token.clone()),
                    ("message", msg.to_string()),
                    ("title", "Twitch Channel Points Miner".into()),
                    ("priority", p.priority.to_string()),
                    ("sound", p.sound.clone()),
                ])
                .send()
                .await?;
        }
        if let Some(m) = c.matrix.as_ref().filter(|m| wants(&m.events, event)) {
            let token = self.matrix_token().await?;
            let txn = format!("{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default());
            let url = format!(
                "https://{}/_matrix/client/r0/rooms/{}/send/m.room.message/{}",
                m.homeserver,
                urlencode(&m.room_id),
                txn
            );
            self.http.put(url).bearer_auth(token).json(&json!({"msgtype": "m.text", "body": msg})).send().await?;
        }
        Ok(())
    }

    async fn matrix_token(&self) -> anyhow::Result<String> {
        if let Some(t) = self.matrix_token.lock().clone() {
            return Ok(t);
        }
        let m = self.cfg.matrix.as_ref().ok_or_else(|| anyhow::anyhow!("matrix not configured"))?;
        let (Some(u), Some(p)) = (&m.username, &m.password) else {
            anyhow::bail!("matrix needs access_token or username+password")
        };
        let resp: serde_json::Value = self
            .http
            .post(format!("https://{}/_matrix/client/r0/login", m.homeserver))
            .json(&json!({"type": "m.login.password", "user": u, "password": p}))
            .send()
            .await?
            .json()
            .await?;
        let t =
            resp["access_token"].as_str().ok_or_else(|| anyhow::anyhow!("matrix login failed: {resp}"))?.to_string();
        *self.matrix_token.lock() = Some(t.clone());
        Ok(t)
    }
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
