//! Shared application state and all Twitch GQL / HTTP interactions:
//! stream status, minute-watched events, bonuses, raids, moments,
//! predictions, drops and community goals.

use crate::analytics::Analytics;
use crate::config::Config;
use crate::constants::{ops, ops::Op, CLIENT_ID, CLIENT_VERSION, GQL_URL, URL, USER_AGENT_FIREFOX, USER_AGENT_TV};
use crate::logic::{self, millify, Priority, WatchCandidate};
use crate::models::{jstr, now, read_json, Campaign, CommunityGoal, Drop, EventPrediction, Game, Streamer};
use crate::notify::{Event, Notifier};
use base64::Engine;
use parking_lot::Mutex;
use rand::Rng;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub struct App {
    pub cfg: Config,
    pub http: reqwest::Client,
    pub token: String,
    pub user_id: String,
    pub username: String,
    pub device_id: String,
    pub client_session: String,
    client_version: Mutex<(String, f64)>,
    pub streamers: Mutex<Vec<Streamer>>,
    pub predictions: Mutex<HashMap<String, EventPrediction>>,
    pub notifier: Arc<Notifier>,
    pub analytics: Option<Analytics>,
    /// True while a Twitch session is active (Play). Every Twitch-facing loop checks this.
    pub running: AtomicBool,
    pub phase: Mutex<crate::session::Phase>,
    /// Handles of all session tasks, aborted on Stop.
    pub tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Serializes play/stop/restart requests.
    pub control: tokio::sync::Mutex<()>,
    /// Startup progress shown in the GUI; empty once fully loaded.
    pub loading: Mutex<String>,
    pub priority: Vec<Priority>,
    pub less: bool,
}

#[derive(Debug)]
pub enum StreamStatus {
    Online,
    Offline,
    Unknown,
}

pub fn random_hex(n: usize) -> String {
    let mut r = rand::thread_rng();
    (0..n).map(|_| format!("{:x}", r.gen_range(0..16u8))).collect()
}

pub fn random_alnum(n: usize) -> String {
    let mut r = rand::thread_rng();
    logic::nonce_from(|| r.gen_range(0..62usize), n)
}

fn op(o: Op, vars: Value) -> Value {
    json!({
        "operationName": o.0,
        "variables": vars,
        "extensions": {"persistedQuery": {"version": 1, "sha256Hash": o.1}}
    })
}

async fn sleep_s(s: f64) {
    if s > 0.0 {
        tokio::time::sleep(Duration::from_secs_f64(s)).await;
    }
}

fn regex(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cfg: Config,
        http: reqwest::Client,
        token: String,
        user_id: String,
        device_id: String,
        notifier: Arc<Notifier>,
        analytics: Option<Analytics>,
        priority: Vec<Priority>,
    ) -> Arc<App> {
        let less = cfg.logger.less;
        let username = cfg.username.to_lowercase();
        Arc::new(App {
            cfg,
            http,
            token,
            user_id,
            username,
            device_id,
            client_session: random_hex(32),
            client_version: Mutex::new((CLIENT_VERSION.to_string(), 0.0)),
            streamers: Mutex::new(vec![]),
            predictions: Mutex::new(HashMap::new()),
            notifier,
            analytics,
            running: AtomicBool::new(false),
            phase: Mutex::new(crate::session::Phase::Stopped),
            tasks: Mutex::new(vec![]),
            control: tokio::sync::Mutex::new(()),
            loading: Mutex::new("Starting…".into()),
            priority,
            less,
        })
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Sleep in small chunks so shutdown is responsive.
    pub async fn nap(&self, secs: f64) {
        let mut left = secs.max(0.0);
        while left > 0.0 && self.is_running() {
            let s = left.min(1.0);
            sleep_s(s).await;
            left -= s;
        }
    }

    pub fn label(&self, idx: usize) -> String {
        self.streamers.lock().get(idx).map(|s| s.label(self.less)).unwrap_or_default()
    }

    pub fn find_streamer(&self, channel_id: &str) -> Option<usize> {
        self.streamers.lock().iter().position(|s| s.channel_id == channel_id)
    }

    // ------------------------------------------------------------ GQL

    async fn client_version(&self) -> String {
        {
            let cv = self.client_version.lock();
            if now() - cv.1 < 900.0 {
                return cv.0.clone();
            }
        }
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = regex(&RE, r#"window\.__twilightBuildID\s*=\s*"([0-9a-fA-F-]{36})""#);
        let mut ver = self.client_version.lock().0.clone();
        if let Ok(r) = self.http.get(URL).send().await {
            if let Ok(text) = r.text().await {
                if let Some(c) = re.captures(&text) {
                    ver = c[1].to_string();
                }
            }
        }
        *self.client_version.lock() = (ver.clone(), now());
        ver
    }

    /// POST to gql.twitch.tv. Returns `Value::Null` on transport errors.
    pub async fn gql(&self, body: Value) -> Value {
        if !self.is_running() {
            tracing::debug!("GQL skipped: session stopped");
            return Value::Null;
        }
        let name = if body.is_array() { "batch".to_string() } else { jstr(&body["operationName"]) };
        let ver = self.client_version().await;
        let res = self
            .http
            .post(GQL_URL)
            .header("Authorization", format!("OAuth {}", self.token))
            .header("Client-Id", CLIENT_ID)
            .header("Client-Session-Id", &self.client_session)
            .header("Client-Version", ver)
            .header("User-Agent", USER_AGENT_TV)
            .header("X-Device-Id", &self.device_id)
            .json(&body)
            .send()
            .await;
        match res {
            Ok(r) => {
                let status = r.status();
                match r.json::<Value>().await {
                    Ok(v) => {
                        // These replies hold a playback token and signature, so their body is never logged.
                        let secret = name == "PlaybackAccessToken";
                        if !secret {
                            tracing::debug!("GQL {name} -> {status}: {v}");
                        }
                        let replies = v.as_array().map(|a| a.iter().collect()).unwrap_or_else(|| vec![&v]);
                        if !status.is_success()
                            || replies.iter().any(|r| !r["errors"].is_null() || !r["error"].is_null())
                        {
                            let shown = if secret { &v["errors"] } else { &v };
                            tracing::warn!("Twitch returned an error for {name} ({status}): {shown}");
                        }
                        v
                    }
                    Err(e) => {
                        tracing::warn!("GQL {name} returned invalid JSON ({status}): {e}");
                        Value::Null
                    }
                }
            }
            Err(e) => {
                tracing::error!("Error with GQL operation {name}: {e}");
                Value::Null
            }
        }
    }

    pub async fn get_channel_id(&self, login: &str) -> Option<String> {
        let r = self.gql(op(ops::GET_ID_FROM_LOGIN, json!({"login": login}))).await;
        r["data"]["user"]["id"].as_str().map(String::from)
    }

    /// Errors rather than returning part of the list.
    pub async fn get_followers(&self, order: &str) -> anyhow::Result<Vec<String>> {
        let mut out = vec![];
        let mut cursor = String::new();
        loop {
            let r = self
                .gql(op(ops::CHANNEL_FOLLOWS, json!({"limit": 100, "order": order.to_uppercase(), "cursor": cursor})))
                .await;
            let f = &r["data"]["user"]["follows"];
            let Some(edges) = f["edges"].as_array() else {
                anyhow::bail!("Twitch didn't return the list of followed channels");
            };
            for e in edges {
                if let Some(l) = e["node"]["login"].as_str() {
                    out.push(l.to_lowercase());
                }
                cursor = jstr(&e["cursor"]);
            }
            if !f["pageInfo"]["hasNextPage"].as_bool().unwrap_or(false) || edges.is_empty() {
                break;
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------ stream status

    async fn get_spade_url(&self, login: &str) -> Option<String> {
        static RE1: OnceLock<Regex> = OnceLock::new();
        static RE2: OnceLock<Regex> = OnceLock::new();
        let re_settings = regex(
            &RE1,
            r"(https://static\.twitchcdn\.net/config/settings.*?js|https://assets\.twitch\.tv/config/settings.*?\.js)",
        );
        let re_spade = regex(&RE2, r#""spade_url":"(.*?)""#);
        let page = self
            .http
            .get(format!("{URL}/{login}"))
            .header("User-Agent", USER_AGENT_FIREFOX)
            .send()
            .await
            .ok()?
            .text()
            .await
            .ok()?;
        let settings_url = re_settings.captures(&page)?[1].to_string();
        let js = self
            .http
            .get(settings_url)
            .header("User-Agent", USER_AGENT_FIREFOX)
            .send()
            .await
            .ok()?
            .text()
            .await
            .ok()?;
        let url = re_spade.captures(&js)?[1].to_string();
        Some(url)
    }

    async fn campaign_ids_for(&self, channel_id: &str) -> Vec<String> {
        let r = self.gql(op(ops::AVAILABLE_DROPS, json!({"channelID": channel_id}))).await;
        r["data"]["channel"]["viewerDropCampaigns"]
            .as_array()
            .map(|a| a.iter().map(|c| jstr(&c["id"])).collect())
            .unwrap_or_default()
    }

    /// Refresh stream metadata if stale. Returns the observed status.
    async fn update_stream(&self, idx: usize, force: bool) -> StreamStatus {
        let (login, channel_id, required, claim_drops) = {
            let s = self.streamers.lock();
            let st = &s[idx];
            (st.username.clone(), st.channel_id.clone(), st.stream.update_required(), st.settings.claim_drops)
        };
        if !required && !force {
            return StreamStatus::Online;
        }
        let r = self.gql(op(ops::STREAM_INFO, json!({"channel": login}))).await;
        let user = &r["data"]["user"];
        if r.is_null() || !user.is_object() {
            return StreamStatus::Unknown;
        }
        let stream = &user["stream"];
        if stream.is_null() {
            return StreamStatus::Offline;
        }
        let game = Game::from_json(&user["broadcastSettings"]["game"]);
        let campaign_ids =
            if claim_drops && game.is_some() { Some(self.campaign_ids_for(&channel_id).await) } else { None };

        let mut s = self.streamers.lock();
        let st = &mut s[idx];
        st.stream.update(
            jstr(&stream["id"]),
            jstr(&user["broadcastSettings"]["title"]),
            game.clone(),
            &stream["tags"],
            stream["viewersCount"].as_i64().unwrap_or(0),
        );
        let mut props = json!({
            "channel_id": st.channel_id,
            "broadcast_id": st.stream.broadcast_id,
            "player": "site",
            "user_id": self.user_id,
            "live": true,
            "channel": st.username,
        });
        if let (Some(g), Some(ids)) = (&game, campaign_ids) {
            props["game"] = json!(g.name);
            props["game_id"] = json!(g.id);
            st.stream.campaigns_ids = ids;
        }
        st.stream.payload = Some(json!([{"event": "minute-watched", "properties": props}]));
        StreamStatus::Online
    }

    pub async fn check_streamer_online(self: &Arc<Self>, idx: usize) {
        let (offline_at, is_online, login, has_spade) = {
            let s = self.streamers.lock();
            let st = &s[idx];
            (st.offline_at, st.is_online, st.username.clone(), st.stream.spade_url.is_some())
        };
        if now() < offline_at + 60.0 {
            return;
        }
        if !is_online {
            let status = self.update_stream(idx, true).await;
            if let StreamStatus::Online = status {
                if !has_spade {
                    let spade = self.get_spade_url(&login).await;
                    match spade {
                        Some(u) => {
                            self.streamers.lock()[idx].stream.spade_url = Some(u);
                        }
                        None => tracing::warn!("Couldn't extract spade_url for {login}"),
                    }
                }
                self.set_online(idx);
            } else if let StreamStatus::Offline = status {
                self.set_offline(idx, false);
            }
        } else if let StreamStatus::Offline = self.update_stream(idx, false).await {
            self.set_offline(idx, true);
        }
    }

    pub fn set_online(self: &Arc<Self>, idx: usize) {
        let label = {
            let mut s = self.streamers.lock();
            let st = &mut s[idx];
            if !st.is_online {
                st.online_at = now();
                st.is_online = true;
                st.stream.init_watch_streak();
            }
            self.toggle_chat(st);
            st.label(self.less)
        };
        self.notifier.event(Event::StreamerOnline, format!("🥳 {label} is Online!"));
    }

    pub fn set_offline(self: &Arc<Self>, idx: usize, announce: bool) {
        let (label, was) = {
            let mut s = self.streamers.lock();
            let st = &mut s[idx];
            let was = st.is_online;
            if st.is_online {
                st.offline_at = now();
                st.is_online = false;
            }
            if was && st.stream.broadcast_id.is_some() && st.last_broadcast_at.is_none() {
                st.last_broadcast_at = Some(chrono::Utc::now());
            }
            self.toggle_chat(st);
            (st.label(self.less), was)
        };
        if was || announce {
            self.notifier.event(Event::StreamerOffline, format!("😴 {label} is Offline!"));
        }
    }

    fn toggle_chat(self: &Arc<Self>, st: &mut Streamer) {
        let want = st.enabled && st.settings.chat.wants_chat(st.is_online);
        let active = st.chat.as_ref().map(|h| !h.is_finished()).unwrap_or(false);
        if want && !active {
            st.chat = Some(crate::chat::spawn(self.clone(), st.username.clone()));
        } else if !want && active {
            if let Some(h) = st.chat.take() {
                tracing::info!("💬 Leave IRC Chat: {}", st.username);
                h.abort();
            }
        }
    }

    // ------------------------------------------------------------ minute watched

    pub async fn minute_watcher(self: Arc<Self>) {
        while self.is_running() {
            let eligible: Vec<usize> = {
                let s = self.streamers.lock();
                s.iter()
                    .enumerate()
                    .filter(|(_, st)| {
                        st.enabled && st.is_online && (st.online_at == 0.0 || now() - st.online_at > 30.0)
                    })
                    .map(|(i, _)| i)
                    .collect()
            };
            for &i in &eligible {
                let stale = self.streamers.lock()[i].stream.update_elapsed() / 60.0 > 10.0;
                if stale {
                    self.check_streamer_online(i).await;
                }
            }
            let cands: Vec<WatchCandidate> = {
                let s = self.streamers.lock();
                eligible
                    .iter()
                    .filter(|&&i| s[i].is_online)
                    .map(|&i| WatchCandidate {
                        index: i,
                        points: s[i].channel_points,
                        streak_candidate: s[i].streak_candidate(),
                        drops_condition: s[i].drops_condition(),
                        multiplier: s[i].total_multiplier(),
                        pinned: s[i].pinned,
                    })
                    .collect()
            };
            let mut cands = cands;
            {
                let s = self.streamers.lock();
                cands.sort_by_key(|c| s[c.index].rank);
            }
            let watching = logic::select_streamers(&cands, &self.priority, 2);
            {
                let mut s = self.streamers.lock();
                for (i, st) in s.iter_mut().enumerate() {
                    let w = watching.contains(&i);
                    if !w {
                        st.last_watch_ok = 0.0;
                    }
                    st.watching = w;
                }
            }
            if watching.is_empty() {
                self.nap(20.0).await;
                continue;
            }
            for &idx in &watching {
                let next = now() + 20.0 / watching.len() as f64;
                if let Err(e) = self.send_minute_watched(idx).await {
                    tracing::warn!("Error while trying to send minute watched for {}: {e:#}", self.label(idx));
                }
                self.nap(next - now()).await;
            }
        }
    }

    async fn send_minute_watched(self: &Arc<Self>, idx: usize) -> anyhow::Result<()> {
        let (login, spade, payload) = {
            let s = self.streamers.lock();
            (s[idx].username.clone(), s[idx].stream.spade_url.clone(), s[idx].stream.payload.clone())
        };
        // Recover missing metadata (e.g. page scrape failed while going online).
        let spade = match spade {
            Some(u) => u,
            None => {
                let u =
                    self.get_spade_url(&login).await.ok_or_else(|| anyhow::anyhow!("couldn't extract spade_url"))?;
                self.streamers.lock()[idx].stream.spade_url = Some(u.clone());
                u
            }
        };
        let payload = match payload {
            Some(p) => p,
            None => {
                self.update_stream(idx, true).await;
                let p = self.streamers.lock()[idx].stream.payload.clone();
                p.ok_or_else(|| anyhow::anyhow!("no minute-watched payload yet"))?
            }
        };

        // 1) PlaybackAccessToken -> signature + value
        let r = self
            .gql(op(
                ops::PLAYBACK_ACCESS_TOKEN,
                json!({"login": login, "isLive": true, "isVod": false, "vodID": "", "playerType": "site", "platform": "web"}),
            ))
            .await;
        let tok = &r["data"]["streamPlaybackAccessToken"];
        let (Some(sig), Some(value)) = (tok["signature"].as_str(), tok["value"].as_str()) else {
            anyhow::bail!("missing playback access token");
        };

        // 2) master playlist -> lowest quality variant (last URL line)
        let ua = USER_AGENT_TV;
        let master = self
            .http
            .get(format!("https://usher.ttvnw.net/api/channel/hls/{login}.m3u8"))
            .query(&[("sig", sig), ("token", value)])
            .header("User-Agent", ua)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?
            .error_for_status()
            .map_err(reqwest::Error::without_url)?
            .text()
            .await
            .map_err(reqwest::Error::without_url)?;
        let variant = last_url(&master).ok_or_else(|| anyhow::anyhow!("no variant in master playlist"))?;

        // 3) media playlist -> latest segment; HEAD it to "watch"
        let media = self
            .http
            .get(variant)
            .header("User-Agent", ua)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?
            .error_for_status()
            .map_err(reqwest::Error::without_url)?
            .text()
            .await
            .map_err(reqwest::Error::without_url)?;
        let segment = last_url(&media).ok_or_else(|| anyhow::anyhow!("no segment in media playlist"))?;
        self.http
            .head(segment)
            .header("User-Agent", ua)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?
            .error_for_status()
            .map_err(reqwest::Error::without_url)?;

        // 4) spade "minute-watched" event
        let data = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&payload)?);
        let resp = self
            .http
            .post(spade)
            .form(&[("data", data)])
            .header("User-Agent", ua)
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        tracing::debug!("minute watched for {login}: {}", resp.status());
        if resp.status().as_u16() == 204 {
            let mut messages = vec![];
            {
                let mut s = self.streamers.lock();
                let st = &mut s[idx];
                st.stream.update_minute_watched();
                st.credit_watch();
                for c in &st.stream.campaigns {
                    for d in &c.drops {
                        if d.progress.has_preconditions_met != Some(false) && d.progress.is_printable {
                            messages.push(vec![
                                format!("{} is streaming {}", st.label(self.less), st.stream),
                                format!("Campaign: {c}"),
                                format!("Drop: {d}"),
                                d.progress.progress_bar(),
                            ]);
                        }
                    }
                }
            }
            self.save_state();
            for lines in messages {
                for l in &lines {
                    tracing::info!("{l}");
                }
                self.notifier.notify(Event::DropStatus, lines.join("\n"));
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ channel points

    pub async fn load_channel_points_context(self: &Arc<Self>, idx: usize) {
        let (login, goals_enabled) = {
            let s = self.streamers.lock();
            (s[idx].username.clone(), s[idx].settings.community_goals)
        };
        let r = self.gql(op(ops::CHANNEL_POINTS_CONTEXT, json!({"channelLogin": login}))).await;
        if r.is_null() {
            return;
        }
        let channel = &r["data"]["community"]["channel"];
        if !channel.is_object() {
            tracing::warn!("Invalid channel points context for {login}");
            return;
        }
        let cp = &channel["self"]["communityPoints"];
        let claim = cp["availableClaim"]["id"].as_str().map(String::from);
        {
            let mut s = self.streamers.lock();
            let st = &mut s[idx];
            if let Some(balance) = cp["balance"].as_i64() {
                st.set_balance(balance);
            }
            st.active_multipliers = cp["activeMultipliers"]
                .as_array()
                .map(|a| a.iter().filter_map(|m| m["factor"].as_f64()).collect())
                .unwrap_or_default();
            if goals_enabled {
                st.community_goals = channel["communityPointsSettings"]["goals"]
                    .as_array()
                    .map(|a| a.iter().map(|g| CommunityGoal::from_gql(g)).map(|g| (g.id.clone(), g)).collect())
                    .unwrap_or_default();
            }
        }
        if let Some(c) = claim {
            self.claim_bonus(idx, &c).await;
        }
        if goals_enabled {
            self.contribute_to_community_goals(idx).await;
        }
    }

    pub async fn claim_bonus(self: &Arc<Self>, idx: usize, claim_id: &str) {
        let channel_id = self.streamers.lock()[idx].channel_id.clone();
        if !self.less {
            self.notifier.event(Event::BonusClaim, format!("🎁 Claiming the bonus for {}!", self.label(idx)));
        }
        self.gql(op(ops::CLAIM_COMMUNITY_POINTS, json!({"input": {"channelID": channel_id, "claimID": claim_id}})))
            .await;
    }

    pub async fn claim_moment(self: &Arc<Self>, idx: usize, moment_id: &str) {
        if !self.less {
            self.notifier.event(Event::MomentClaim, format!("🎥 Claiming the moment for {}!", self.label(idx)));
        }
        self.gql(op(ops::CLAIM_MOMENT, json!({"input": {"momentID": moment_id}}))).await;
    }

    pub async fn join_raid(self: &Arc<Self>, idx: usize, raid_id: String, target: String) {
        {
            let mut s = self.streamers.lock();
            if s[idx].raid_id.as_deref() == Some(raid_id.as_str()) {
                return;
            }
            s[idx].raid_id = Some(raid_id.clone());
        }
        self.gql(op(ops::JOIN_RAID, json!({"input": {"raidID": raid_id}}))).await;
        self.notifier.event(Event::JoinRaid, format!("🎭 Joining raid from {} to {target}!", self.label(idx)));
    }

    pub async fn contribute_to_community_goals(self: &Arc<Self>, idx: usize) {
        let (login, channel_id, any_active) = {
            let s = self.streamers.lock();
            let st = &s[idx];
            (
                st.username.clone(),
                st.channel_id.clone(),
                st.enabled && st.community_goals.values().any(|g| g.status == "STARTED" && g.is_in_stock),
            )
        };
        if !any_active {
            return;
        }
        let r = self.gql(op(ops::USER_POINTS_CONTRIBUTION, json!({"channelLogin": login}))).await;
        let Some(list) = r["data"]["user"]["channel"]["self"]["communityPoints"]["goalContributions"].as_array() else {
            return;
        };
        for c in list {
            let goal_id = jstr(&c["goal"]["id"]);
            let contributed = c["userPointsContributedThisStream"].as_i64().unwrap_or(0);
            let plan = {
                let s = self.streamers.lock();
                let st = &s[idx];
                st.community_goals.get(&goal_id).map(|g| {
                    let amount = g
                        .amount_left()
                        .min(g.per_stream_user_maximum_contribution - contributed)
                        .min(st.channel_points);
                    (g.title.clone(), amount)
                })
            };
            let Some((title, amount)) = plan else {
                tracing::error!("Unable to find context data for community goal {goal_id}");
                continue;
            };
            if amount <= 0 {
                continue;
            }
            let r = self
                .gql(op(
                    ops::CONTRIBUTE_COMMUNITY_GOAL,
                    json!({"input": {"amount": amount, "channelID": channel_id, "goalID": goal_id, "transactionID": random_hex(32)}}),
                ))
                .await;
            if let Err(err) = gql_result(&r, "contributeCommunityPointsCommunityGoal") {
                tracing::error!("Unable to contribute channel points to community goal '{title}', reason '{err}'");
            } else {
                tracing::info!("Contributed {amount} channel points to community goal '{title}'");
                self.streamers.lock()[idx].channel_points -= amount;
            }
        }
    }

    // ------------------------------------------------------------ predictions

    pub async fn make_prediction(self: Arc<Self>, event_id: String) {
        if !self.is_running() {
            return;
        }
        let balance_idx = self.predictions.lock().get(&event_id).map(|e| e.streamer_idx);
        let Some(idx) = balance_idx else { return };
        let (balance, enabled) = {
            let s = self.streamers.lock();
            (s[idx].channel_points, s[idx].enabled)
        };
        if !enabled {
            return; // unchecked while we were waiting to bet
        }
        let reduce = rand::thread_rng().gen_range(1.0..5.0);

        enum Plan {
            Place { outcome_id: String, amount: i64, desc: String },
            Nothing,
        }
        let plan = {
            let mut p = self.predictions.lock();
            let Some(ev) = p.get_mut(&event_id) else { return };
            self.notifier.event(Event::BetGeneral, format!("🍀 Going to complete bet for {ev}"));
            if ev.status != "ACTIVE" {
                self.notifier.event(
                    Event::BetFailed,
                    format!("😥 Oh no! The event is not active anymore! Current status: {}", ev.status),
                );
                Plan::Nothing
            } else {
                let d = ev.bet.calculate(balance, reduce);
                ev.bet_placed = true;
                let (skip, value) = ev.bet.skip();
                match d {
                    _ if skip => {
                        self.notifier.event(Event::BetFilters, format!("📌 Skip betting for the event {ev}"));
                        self.notifier.event(
                            Event::BetFilters,
                            format!(
                                "📌 Skip settings {:?}, current value is: {value}",
                                ev.bet.settings.filter_condition
                            ),
                        );
                        Plan::Nothing
                    }
                    Some(d) if d.amount >= 10 => Plan::Place {
                        desc: format!("{}", ev.bet.outcomes[d.choice]),
                        outcome_id: d.id,
                        amount: d.amount,
                    },
                    Some(d) => {
                        self.notifier.event(
                            Event::BetGeneral,
                            format!(
                                "🍀 Bet won't be placed as the amount {} is less than the minimum required 10",
                                millify(d.amount)
                            ),
                        );
                        Plan::Nothing
                    }
                    None => Plan::Nothing,
                }
            }
        };
        if let Plan::Place { outcome_id, amount, desc } = plan {
            self.notifier.event(Event::BetGeneral, format!("🍀 Place {} channel points on: {desc}", millify(amount)));
            let r = self
                .gql(op(
                    ops::MAKE_PREDICTION,
                    json!({"input": {"eventID": event_id, "outcomeID": outcome_id, "points": amount, "transactionID": random_hex(32)}}),
                ))
                .await;
            if let Err(err) = gql_result(&r, "makePrediction") {
                self.notifier.event(Event::BetFailed, format!("🍀 Failed to place bet, error: {err}"));
            }
        }
    }

    // ------------------------------------------------------------ drops

    async fn inventory(&self) -> Value {
        let r = self.gql(op(ops::INVENTORY, json!({"fetchRewardCampaigns": true}))).await;
        r["data"]["currentUser"]["inventory"].clone()
    }

    async fn claim_drop(&self, drop: &Drop) -> bool {
        self.notifier.event(Event::DropClaim, format!("📦 Claim {drop}"));
        let Some(instance) = &drop.progress.drop_instance_id else { return false };
        let r = self.gql(op(ops::CLAIM_DROP, json!({"input": {"dropInstanceID": instance}}))).await;
        matches!(
            r["data"]["claimDropRewards"]["status"].as_str(),
            Some("ELIGIBLE_FOR_ALL") | Some("DROP_INSTANCE_ALREADY_CLAIMED")
        )
    }

    pub async fn claim_all_drops_from_inventory(&self) {
        let inv = self.inventory().await;
        let Some(camps) = inv["dropCampaignsInProgress"].as_array() else { return };
        for c in camps {
            for dv in c["timeBasedDrops"].as_array().cloned().unwrap_or_default() {
                let mut d = Drop::from_json(&dv);
                d.update(&dv["self"]);
                if d.progress.is_claimable {
                    self.claim_drop(&d).await;
                    let pause = rand::thread_rng().gen_range(5.0..10.0);
                    sleep_s(pause).await;
                }
            }
        }
    }

    async fn active_campaigns(&self) -> Vec<Campaign> {
        let r = self.gql(op(ops::DROPS_DASHBOARD, json!({"fetchRewardCampaigns": true}))).await;
        let ids: Vec<String> = r["data"]["currentUser"]["dropCampaigns"]
            .as_array()
            .map(|a| a.iter().filter(|c| c["status"].as_str() == Some("ACTIVE")).map(|c| jstr(&c["id"])).collect())
            .unwrap_or_default();
        let mut out = vec![];
        for chunk in ids.chunks(20) {
            let body: Vec<Value> = chunk
                .iter()
                .map(|id| op(ops::DROP_CAMPAIGN_DETAILS, json!({"dropID": id, "channelLogin": self.user_id})))
                .collect();
            let r = self.gql(Value::Array(body)).await;
            let Some(arr) = r.as_array() else {
                tracing::debug!("Unexpected campaigns response format, skipping chunk");
                continue;
            };
            for item in arr {
                let dc = &item["data"]["user"]["dropCampaign"];
                if dc.is_object() {
                    let mut c = Campaign::from_json(dc);
                    if c.dt_match() {
                        c.clear_drops();
                        if !c.drops.is_empty() {
                            out.push(c);
                        }
                    }
                }
            }
        }
        out
    }

    pub async fn sync_campaigns(self: Arc<Self>) {
        let mut last_update = 0.0;
        let mut campaigns: Vec<Campaign> = vec![];
        while self.is_running() {
            if last_update == 0.0 || now() - last_update > 15.0 * 60.0 {
                last_update = now();
                self.claim_all_drops_from_inventory().await;
                campaigns = self.active_campaigns().await;
                tracing::debug!("Loaded {} active drop campaigns", campaigns.len());
            }

            // Sync progress from inventory and claim what's ready.
            let inv = self.inventory().await;
            if let Some(progress) = inv["dropCampaignsInProgress"].as_array() {
                for c in campaigns.iter_mut() {
                    c.clear_drops();
                    if let Some(p) = progress.iter().find(|p| jstr(&p["id"]) == c.id) {
                        c.in_inventory = true;
                        for dv in p["timeBasedDrops"].as_array().cloned().unwrap_or_default() {
                            if let Some(d) = c.drops.iter_mut().find(|d| d.id == jstr(&dv["id"])) {
                                d.update(&dv["self"]);
                                if d.progress.is_claimable {
                                    let snapshot = d.clone();
                                    d.progress.is_claimed = self.claim_drop(&snapshot).await;
                                }
                            }
                        }
                        c.clear_drops();
                    }
                }
            }

            // Attach matching campaigns to streamers.
            {
                let mut s = self.streamers.lock();
                for st in s.iter_mut() {
                    if st.drops_condition() {
                        st.stream.campaigns = campaigns
                            .iter()
                            .filter(|c| {
                                !c.drops.is_empty()
                                    && c.same_game(&st.stream.game)
                                    && st.stream.campaigns_ids.contains(&c.id)
                            })
                            .cloned()
                            .collect();
                    }
                }
            }
            self.nap(60.0).await;
        }
    }

    // ------------------------------------------------------------ GUI controls / persisted stats

    /// Channels saved as removed that are no longer in the follow list (e.g. because the
    /// Twitch unfollow worked). Returned as (login, channel_id) so they can be re-added
    /// to the list as removed entries without any Twitch lookups.
    pub fn saved_removed_channels(&self) -> Vec<(String, String)> {
        let Ok(text) = std::fs::read_to_string(self.state_path()) else { return vec![] };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { return vec![] };
        let Some(map) = v.as_object() else { return vec![] };
        let have: std::collections::HashSet<String> =
            self.streamers.lock().iter().map(|s| s.username.clone()).collect();
        map.iter()
            .filter(|(k, e)| !have.contains(*k) && e["hidden"].as_bool() == Some(true))
            .filter_map(|(k, e)| {
                e["channel_id"].as_str().filter(|id| !id.is_empty()).map(|id| (k.clone(), id.to_string()))
            })
            .collect()
    }

    pub fn state_file(&self) -> std::path::PathBuf {
        self.state_path()
    }

    fn state_path(&self) -> std::path::PathBuf {
        self.cfg.data_dir.join("state").join(format!("{}.json", self.username))
    }

    /// Restore enabled/pinned flags and lifetime stats saved by a previous run.
    pub fn load_state(&self) {
        let v = match read_json(&self.state_path()) {
            Ok(v) => v.unwrap_or(Value::Null),
            // Channels stay "not loaded", so `save_state` leaves their saved data alone.
            Err(e) => return tracing::error!("Can't read {}: {e}", self.state_path().display()),
        };
        let mut s = self.streamers.lock();
        for st in s.iter_mut().filter(|st| !st.state_loaded) {
            st.state_loaded = true;
            let e = &v[&st.username];
            if !e.is_object() {
                continue;
            }
            if let Some(r) = e["rank"].as_u64() {
                st.rank = r as usize;
            }
            st.enabled = e["enabled"].as_bool().unwrap_or(true);
            st.hidden = e["hidden"].as_bool().unwrap_or(false);
            if st.hidden {
                st.enabled = false;
            }
            st.pinned = e["pinned"].as_bool().unwrap_or(false);
            st.total_watch_secs = e["total_watch_secs"].as_f64().unwrap_or(0.0);
            if let Some(m) = e["lifetime_earned"].as_object() {
                st.lifetime_earned = m.iter().map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0))).collect();
            }
        }
    }

    /// Give every channel a unique rank: saved ranks first, new channels after them
    /// in config/follow order. Call once after `load_state`.
    pub fn normalize_ranks(&self) {
        let mut s = self.streamers.lock();
        let mut order: Vec<(usize, usize)> = s.iter().enumerate().map(|(i, st)| (st.rank, i)).collect();
        order.sort();
        for (r, (_, i)) in order.into_iter().enumerate() {
            s[i].rank = r;
        }
    }

    /// Set the order from the GUI (names first-to-last). Unlisted channels keep relative order after them.
    pub fn set_order(&self, names: &[String]) {
        {
            let mut s = self.streamers.lock();
            let mut rest: Vec<(usize, usize)> = s
                .iter()
                .enumerate()
                .filter(|(_, st)| !names.contains(&st.username))
                .map(|(i, st)| (st.rank, i))
                .collect();
            rest.sort();
            let mut r = 0;
            for n in names {
                if let Some(st) = s.iter_mut().find(|st| &st.username == n) {
                    st.rank = r;
                    r += 1;
                }
            }
            for (_, i) in rest {
                s[i].rank = r;
                r += 1;
            }
        }
        tracing::info!("🔀 Channel order updated");
        self.save_state();
    }

    pub fn save_state(&self) {
        static SAVE: Mutex<()> = parking_lot::const_mutex(());
        let _g = SAVE.lock();
        // Merge into the existing file so channels not loaded this run (e.g. unfollowed) keep their data.
        let Ok(old) = read_json(&self.state_path()) else { return };
        let mut doc = old.and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let current: serde_json::Map<String, Value> = self
            .streamers
            .lock()
            .iter()
            // Until saved data is applied, an entry only holds defaults.
            .filter(|st| st.state_loaded)
            .map(|st| {
                (
                    st.username.clone(),
                    json!({
                        "enabled": st.enabled,
                        "pinned": st.pinned,
                        "hidden": st.hidden,
                        "rank": st.rank,
                        "channel_id": st.channel_id,
                        "total_watch_secs": st.total_watch_secs.round(),
                        "lifetime_earned": st.lifetime_earned,
                    }),
                )
            })
            .collect();
        doc.extend(current);
        let path = self.state_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(&Value::Object(doc)).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    /// Apply a change from the web GUI. Returns false if the streamer is unknown.
    pub fn set_controls(self: &Arc<Self>, name: &str, enabled: Option<bool>, pinned: Option<bool>) -> bool {
        {
            let mut s = self.streamers.lock();
            let Some(st) = s.iter_mut().find(|st| st.username == name) else { return false };
            if let Some(e) = enabled {
                st.enabled = e;
                if !e {
                    st.watching = false;
                    st.pinned = false;
                }
                tracing::info!("🖱 {} {}", st.username, if e { "enabled" } else { "disabled" });
            }
            if let Some(p) = pinned {
                st.pinned = p && st.enabled;
                tracing::info!("📌 {} {}", st.username, if st.pinned { "pinned" } else { "unpinned" });
            }
            self.toggle_chat(st);
        }
        self.save_state();
        true
    }

    /// Unfollow on Twitch (best effort) and remove the channel from the miner.
    /// Returns (known_channel, twitch_result).
    pub async fn unfollow(self: &Arc<Self>, name: &str) -> (bool, Result<(), String>) {
        if !self.is_running() {
            let known = self.streamers.lock().iter().any(|s| s.username == name);
            return (known, Err("the miner is stopped; press ▶ Play first".into()));
        }
        let Some(channel_id) = self.streamers.lock().iter().find(|s| s.username == name).map(|s| s.channel_id.clone())
        else {
            return (false, Err("unknown channel".into()));
        };
        let r = self.gql(op(ops::UNFOLLOW_USER, json!({"input": {"targetID": channel_id}}))).await;
        let twitch = gql_result(&r, "unfollowUser");
        {
            let mut s = self.streamers.lock();
            if let Some(st) = s.iter_mut().find(|s| s.username == name) {
                st.hidden = true;
                st.enabled = false;
                st.pinned = false;
                st.watching = false;
                self.toggle_chat(st);
            }
        }
        self.save_state();
        match &twitch {
            Ok(()) => self.notifier.event(Event::Other, format!("👋 Unfollowed {name} and removed it from the list")),
            Err(e) => self
                .notifier
                .event(Event::Other, format!("👋 Removed {name} from the list (Twitch unfollow failed: {e})")),
        }
        (true, twitch)
    }

    /// Bring a removed channel back (and re-follow it on Twitch, best effort).
    pub async fn restore(self: &Arc<Self>, name: &str) -> (bool, Result<(), String>) {
        if !self.is_running() {
            let known = self.streamers.lock().iter().any(|s| s.username == name);
            return (known, Err("the miner is stopped; press ▶ Play first".into()));
        }
        let Some(channel_id) = self.streamers.lock().iter().find(|s| s.username == name).map(|s| s.channel_id.clone())
        else {
            return (false, Err("unknown channel".into()));
        };
        let r = self
            .gql(op(ops::FOLLOW_USER, json!({"input": {"targetID": channel_id, "disableNotifications": true}})))
            .await;
        let twitch = gql_result(&r, "followUser");
        {
            let mut s = self.streamers.lock();
            if let Some(st) = s.iter_mut().find(|s| s.username == name) {
                st.hidden = false;
                st.enabled = true;
                self.toggle_chat(st);
            }
        }
        self.save_state();
        self.notifier.event(Event::Other, format!("↩ Restored {name}"));
        (true, twitch)
    }

    /// Look up channel ids for many logins at once (100 per request) with a plain GQL query.
    /// Returns None if Twitch didn't answer, so callers can fall back to one-by-one lookups.
    pub async fn get_channel_ids(&self, logins: &[String]) -> Option<HashMap<String, String>> {
        let mut out = HashMap::new();
        for chunk in logins.chunks(100) {
            if !self.is_running() {
                return None;
            }
            let list = chunk
                .iter()
                .filter(|l| l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                .map(|l| format!("\"{l}\""))
                .collect::<Vec<_>>()
                .join(",");
            let query = format!("query {{ users(logins: [{list}]) {{ id login }} }}");
            let v: Value = self
                .http
                .post(GQL_URL)
                .header("Client-Id", crate::constants::WEB_CLIENT_ID)
                .json(&json!({ "query": query }))
                .send()
                .await
                .ok()?
                .json()
                .await
                .ok()?;
            let users = v["data"]["users"].as_array()?;
            for u in users {
                if let (Some(id), Some(login)) = (u["id"].as_str(), u["login"].as_str()) {
                    out.insert(login.to_lowercase(), id.to_string());
                }
            }
        }
        Some(out)
    }

    /// Fetch each channel's most recent broadcast (start time, title, game) from Twitch,
    /// 100 channels per request, using a plain GQL query on the public web client.
    pub async fn refresh_last_broadcasts(&self) {
        let logins: Vec<String> = self.streamers.lock().iter().map(|s| s.username.clone()).collect();
        for chunk in logins.chunks(100) {
            let list = chunk
                .iter()
                .filter(|l| l.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                .map(|l| format!("\"{l}\""))
                .collect::<Vec<_>>()
                .join(",");
            let query = format!(
                "query {{ users(logins: [{list}]) {{ login lastBroadcast {{ startedAt title game {{ displayName }} }} }} }}"
            );
            let resp = self
                .http
                .post(GQL_URL)
                .header("Client-Id", crate::constants::WEB_CLIENT_ID)
                .json(&json!({ "query": query }))
                .send()
                .await;
            let v: Value = match resp {
                Ok(r) => r.json().await.unwrap_or(Value::Null),
                Err(e) => {
                    tracing::debug!("last-broadcast lookup failed: {e}");
                    continue;
                }
            };
            let Some(users) = v["data"]["users"].as_array() else {
                tracing::debug!("unexpected last-broadcast response: {v}");
                continue;
            };
            let mut s = self.streamers.lock();
            for u in users {
                let login = jstr(&u["login"]).to_lowercase();
                let lb = &u["lastBroadcast"];
                if let Some(st) = s.iter_mut().find(|x| x.username == login) {
                    if let Some(t) = crate::models::parse_dt(&lb["startedAt"]) {
                        st.last_broadcast_at = Some(t);
                        st.last_broadcast_title = jstr(&lb["title"]);
                        st.last_broadcast_game = jstr(&lb["game"]["displayName"]);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ analytics hooks

    pub fn record_series(&self, idx: usize, event: &str) {
        if let Some(a) = &self.analytics {
            let (name, pts) = {
                let s = self.streamers.lock();
                (s[idx].username.clone(), s[idx].channel_points)
            };
            a.series(&name, pts, event);
        }
    }

    pub fn record_annotation(&self, idx: usize, kind: &str, text: &str) {
        if let Some(a) = &self.analytics {
            let name = self.streamers.lock()[idx].username.clone();
            a.annotation(&name, kind, text);
        }
    }
}

/// Interpret a follow/unfollow mutation response.
fn gql_result(r: &Value, field: &str) -> Result<(), String> {
    if r.is_null() {
        return Err("no response from Twitch".into());
    }
    if let Some(errs) = r["errors"].as_array().filter(|e| !e.is_empty()) {
        return Err(errs.iter().map(|e| jstr(&e["message"])).collect::<Vec<_>>().join(", "));
    }
    let res = &r["data"][field];
    if res.is_null() {
        return Err("Twitch did not accept the request".into());
    }
    let err = &res["error"];
    if !err.is_null() {
        return Err(jstr(&err["code"]));
    }
    Ok(())
}

/// Last line of an m3u8 playlist that is an absolute URL.
fn last_url(playlist: &str) -> Option<String> {
    playlist.lines().map(str::trim).filter(|l| l.starts_with("http")).last().map(String::from)
}

#[cfg(test)]
mod tests {
    #[test]
    fn silence_and_errors_are_not_success() {
        use serde_json::{json, Value};
        let check = |v: Value| super::gql_result(&v, "makePrediction").is_ok();
        assert!(!check(Value::Null));
        assert!(!check(json!({"errors": [{"message": "PersistedQueryNotFound"}]})));
        assert!(!check(json!({"data": {"makePrediction": {"error": {"code": "NOT_ENOUGH_POINTS"}}}})));
        assert!(check(json!({"data": {"makePrediction": {"error": null}}})));
    }

    #[test]
    fn last_url_picks_last_http_line() {
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:...\nhttps://a/720.m3u8\n#EXT-X-STREAM-INF:...\nhttps://a/160.m3u8\n";
        assert_eq!(super::last_url(m).as_deref(), Some("https://a/160.m3u8"));
        assert_eq!(super::last_url("#EXTM3U\n"), None);
    }
}
