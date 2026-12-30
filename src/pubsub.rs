//! Twitch PubSub: a pool of WebSocket connections (max 50 topics each)
//! that keeps itself alive and dispatches events to the miner.

use crate::app::{random_alnum, App};
use crate::constants::PUBSUB_URL;
use crate::logic::{millify, OutcomeUpdate};
use crate::models::{jstr, now, CommunityGoal, EventPrediction};
use crate::notify::Event;
use chrono::{DateTime, TimeZone, Utc};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use rand::Rng;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message as WsMessage;

#[derive(Debug, Clone)]
pub struct Topic {
    pub name: &'static str,
    /// user id for user topics, channel id otherwise
    pub id: String,
    pub user_topic: bool,
}

impl Topic {
    pub fn user(name: &'static str, user_id: &str) -> Self {
        Topic { name, id: user_id.to_string(), user_topic: true }
    }
    pub fn channel(name: &'static str, channel_id: &str) -> Self {
        Topic { name, id: channel_id.to_string(), user_topic: false }
    }
    pub fn key(&self) -> String {
        format!("{}.{}", self.name, self.id)
    }
}

/// Start one connection task per 50 topics.
pub fn start(app: Arc<App>, topics: Vec<Topic>) -> Vec<tokio::task::JoinHandle<()>> {
    let dedup = Arc::new(Mutex::new((String::new(), String::new())));
    let mut handles = vec![];
    for (i, chunk) in topics.chunks(50).enumerate() {
        let app = app.clone();
        let chunk = chunk.to_vec();
        let dedup = dedup.clone();
        handles.push(tokio::spawn(async move { connection_loop(app, i, chunk, dedup).await }));
    }
    handles
}

async fn connection_loop(app: Arc<App>, index: usize, topics: Vec<Topic>, dedup: Arc<Mutex<(String, String)>>) {
    let mut first = true;
    while app.is_running() {
        if !first {
            tracing::info!("#{index} - Reconnecting to Twitch PubSub server in ~30 seconds");
            app.nap(30.0).await;
        }
        first = false;
        match run_connection(&app, index, &topics, &dedup).await {
            Ok(()) => tracing::info!("#{index} - WebSocket closed"),
            Err(e) => tracing::error!("#{index} - WebSocket error: {e:#}"),
        }
    }
}

async fn run_connection(
    app: &Arc<App>,
    index: usize,
    topics: &[Topic],
    dedup: &Arc<Mutex<(String, String)>>,
) -> anyhow::Result<()> {
    let (ws, _) = tokio_tungstenite::connect_async(PUBSUB_URL).await?;
    let (mut tx, mut rx) = ws.split();
    tracing::debug!("#{index} - connected to PubSub");

    tx.send(WsMessage::Text(json!({"type": "PING"}).to_string())).await?;
    for t in topics {
        let mut data = json!({"topics": [t.key()]});
        if t.user_topic {
            data["auth_token"] = json!(app.token);
        }
        let msg = json!({"type": "LISTEN", "nonce": random_alnum(30), "data": data});
        tracing::debug!("#{index} - LISTEN {}", t.key()); // never log `msg`: it holds the token
        tx.send(WsMessage::Text(msg.to_string())).await?;
    }

    let mut last_pong = now();
    let jitter = || Duration::from_secs_f64(rand::thread_rng().gen_range(25.0..30.0));
    let mut ping_at = tokio::time::Instant::now() + jitter();

    loop {
        if !app.is_running() {
            let _ = tx.close().await;
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep_until(ping_at) => {
                if now() - last_pong > 5.0 * 60.0 {
                    anyhow::bail!("the last PONG was received more than 5 minutes ago");
                }
                tx.send(WsMessage::Text(json!({"type": "PING"}).to_string())).await?;
                ping_at = tokio::time::Instant::now() + jitter();
            }
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            msg = rx.next() => {
                let Some(msg) = msg else { return Ok(()) };
                match msg? {
                    WsMessage::Text(text) => {
                        tracing::debug!("#{index} - Received: {}", text.trim());
                        let v: Value = match serde_json::from_str(&text) { Ok(v) => v, Err(_) => continue };
                        match v["type"].as_str() {
                            Some("PONG") => last_pong = now(),
                            Some("RECONNECT") => {
                                tracing::info!("#{index} - Reconnection required");
                                return Ok(());
                            }
                            Some("RESPONSE") => {
                                let err = jstr(&v["error"]);
                                if !err.is_empty() {
                                    tracing::error!("Error while trying to listen for a topic: {err}");
                                    if err.contains("ERR_BADAUTH") {
                                        tracing::error!(
                                            "Received ERR_BADAUTH: your saved session is probably outdated. Delete {} and try again.",
                                            crate::auth::cookies_path(&app.cfg.data_dir, &app.username).display()
                                        );
                                    }
                                }
                            }
                            Some("MESSAGE") => handle_message(app, &v["data"], dedup),
                            _ => {}
                        }
                    }
                    WsMessage::Ping(p) => tx.send(WsMessage::Pong(p)).await?,
                    WsMessage::Close(_) => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

struct Msg {
    topic: String,
    topic_id: String,
    kind: String,
    message: Value,
    data: Value,
    timestamp: DateTime<Utc>,
    channel_id: String,
}

fn parse_message(d: &Value) -> Option<Msg> {
    let full_topic = d["topic"].as_str()?;
    let (topic, topic_id) = full_topic.split_once('.')?;
    let message: Value = serde_json::from_str(d["message"].as_str()?).ok()?;
    let kind = jstr(&message["type"]);
    let data = message["data"].clone();

    let server_time = |v: &Value| -> Option<DateTime<Utc>> {
        let t = v["server_time"].as_f64()?;
        Utc.timestamp_millis_opt((t * 1000.0) as i64).single()
    };
    let timestamp = if data.is_object() {
        data["timestamp"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc)))
            .or_else(|| server_time(&data))
    } else {
        server_time(&message)
    }
    .unwrap_or_else(Utc::now);

    let channel_id = if !data.is_object() {
        topic_id.to_string()
    } else if data["prediction"].is_object() {
        jstr(&data["prediction"]["channel_id"])
    } else if data["claim"].is_object() {
        jstr(&data["claim"]["channel_id"])
    } else if !data["channel_id"].is_null() {
        jstr(&data["channel_id"])
    } else if data["balance"].is_object() {
        jstr(&data["balance"]["channel_id"])
    } else {
        topic_id.to_string()
    };

    Some(Msg { topic: topic.to_string(), topic_id: topic_id.to_string(), kind, message, data, timestamp, channel_id })
}

fn handle_message(app: &Arc<App>, d: &Value, dedup: &Arc<Mutex<(String, String)>>) {
    let Some(m) = parse_message(d) else { return };
    // Duplicate suppression (messages can arrive on more than one connection).
    {
        let ident = format!("{}.{}.{}", m.kind, m.topic, m.channel_id);
        let ts = m.timestamp.to_rfc3339();
        let mut last = dedup.lock();
        if last.0 == ts && last.1 == ident {
            return;
        }
        *last = (ts, ident);
    }
    let Some(idx) = app.find_streamer(&m.channel_id) else { return };
    let enabled = app.streamers.lock()[idx].enabled;
    let app = app.clone();
    match m.topic.as_str() {
        "community-points-user-v1" => on_points(&app, idx, &m),
        "video-playback-by-id" => match m.kind.as_str() {
            "stream-up" => app.streamers.lock()[idx].stream_up = now(),
            "stream-down" => {
                if app.streamers.lock()[idx].is_online {
                    app.set_offline(idx, false);
                }
            }
            "viewcount" => {
                if app.streamers.lock()[idx].stream_up_elapsed() {
                    tokio::spawn(async move { app.check_streamer_online(idx).await });
                }
            }
            _ => {}
        },
        "raid" if enabled && m.kind == "raid_update_v2" => {
            let raid = &m.message["raid"];
            let (id, target) = (jstr(&raid["id"]), jstr(&raid["target_login"]));
            tokio::spawn(async move { app.join_raid(idx, id, target).await });
        }
        "community-moments-channel-v1" if enabled && m.kind == "active" => {
            let moment = jstr(&m.data["moment_id"]);
            tokio::spawn(async move { app.claim_moment(idx, &moment).await });
        }
        "predictions-channel-v1" => on_prediction_channel(&app, idx, &m),
        "predictions-user-v1" => on_prediction_user(&app, idx, &m),
        "community-points-channel-v1" => {
            let goal = &m.data["community_goal"];
            {
                let mut s = app.streamers.lock();
                match m.kind.as_str() {
                    "community-goal-created" | "community-goal-updated" => {
                        let g = CommunityGoal::from_pubsub(goal);
                        s[idx].community_goals.insert(g.id.clone(), g);
                    }
                    "community-goal-deleted" => {
                        s[idx].community_goals.remove(&jstr(&goal["id"]));
                    }
                    _ => {}
                }
            }
            if m.kind == "community-goal-created" || m.kind == "community-goal-updated" {
                tokio::spawn(async move { app.contribute_to_community_goals(idx).await });
            }
        }
        _ => tracing::trace!("unhandled topic {} ({})", m.topic, m.topic_id),
    }
}

fn on_points(app: &Arc<App>, idx: usize, m: &Msg) {
    match m.kind.as_str() {
        "points-earned" | "points-spent" => {
            if let Some(b) = m.data["balance"]["balance"].as_i64() {
                app.streamers.lock()[idx].set_balance(b);
            }
            let reason = jstr(&m.data["point_gain"]["reason_code"]);
            app.record_series(idx, if m.kind == "points-earned" { &reason } else { "Spent" });
            if m.kind == "points-earned" {
                let earned = m.data["point_gain"]["total_points"].as_i64().unwrap_or(0);
                app.streamers.lock()[idx].update_history(&reason, earned, 1);
                app.notifier
                    .event(Event::gain_for(&reason), format!("🚀 +{earned} → {} - Reason: {reason}.", app.label(idx)));
                app.record_annotation(idx, &reason, &format!("+{earned} - {reason}"));
            }
        }
        "claim-available" => {
            let id = jstr(&m.data["claim"]["id"]);
            let app = app.clone();
            tokio::spawn(async move { app.claim_bonus(idx, &id).await });
        }
        _ => {}
    }
}

fn outcome_updates(v: &Value) -> Vec<OutcomeUpdate> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|o| OutcomeUpdate {
                    total_users: o["total_users"].as_i64().unwrap_or(0),
                    total_points: o["total_points"].as_i64().unwrap_or(0),
                    top_predictors: o["top_predictors"]
                        .as_array()
                        .map(|t| t.iter().filter_map(|p| p["points"].as_i64()).collect())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn on_prediction_channel(app: &Arc<App>, idx: usize, m: &Msg) {
    let ev = &m.data["event"];
    let event_id = jstr(&ev["id"]);
    let status = jstr(&ev["status"]);

    if m.kind == "event-created" && !app.predictions.lock().contains_key(&event_id) {
        if status != "ACTIVE" {
            return;
        }
        let (online, points, settings, name) = {
            let s = app.streamers.lock();
            if !s[idx].enabled {
                return;
            }
            (s[idx].is_online, s[idx].channel_points, s[idx].settings.bet.clone(), s[idx].username.clone())
        };
        let window = settings.prediction_window(ev["prediction_window_seconds"].as_f64().unwrap_or(0.0));
        let created_at = ev["created_at"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Utc))
            .unwrap_or(m.timestamp);
        let mut bet = crate::logic::Bet::new(EventPrediction::outcomes_from_json(&ev["outcomes"]), settings.clone());
        bet.update_outcomes(&outcome_updates(&ev["outcomes"]));
        let event = EventPrediction {
            streamer_idx: idx,
            streamer_name: name.clone(),
            event_id: event_id.clone(),
            title: jstr(&ev["title"]).trim().to_string(),
            created_at,
            window_seconds: window,
            status,
            result: None,
            bet_confirmed: false,
            bet_placed: false,
            bet,
        };
        let start_after = event.closing_bet_after(m.timestamp);
        if !(online && start_after > 0.0) {
            return;
        }
        if points <= settings.minimum_points {
            app.notifier.event(
                Event::BetFilters,
                format!(
                    "📌 {name} have only {} channel points and the minimum for bet is: {}",
                    millify(points),
                    millify(settings.minimum_points)
                ),
            );
            return;
        }
        let label = event.to_string();
        app.predictions.lock().insert(event_id.clone(), event);
        app.notifier.event(Event::BetStart, format!("⏰ Place the bet after: {start_after}s for: {label}"));
        let app = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs_f64(start_after)).await;
            app.make_prediction(event_id).await;
        });
    } else if m.kind == "event-updated" {
        let mut p = app.predictions.lock();
        if let Some(e) = p.get_mut(&event_id) {
            e.status = status;
            if !e.bet_placed && e.bet.decision.is_none() {
                e.bet.update_outcomes(&outcome_updates(&ev["outcomes"]));
            }
        }
    }
}

fn on_prediction_user(app: &Arc<App>, idx: usize, m: &Msg) {
    let pred = &m.data["prediction"];
    let event_id = jstr(&pred["event_id"]);
    match m.kind.as_str() {
        "prediction-made" => {
            let title = {
                let mut p = app.predictions.lock();
                let Some(e) = p.get_mut(&event_id) else { return };
                e.bet_confirmed = true;
                let choice = e.bet.decision.as_ref().map(|d| d.choice + 1).unwrap_or(0);
                format!("Decision: {choice} - {}", e.title)
            };
            app.record_annotation(idx, "PREDICTION_MADE", &title);
        }
        "prediction-result" => {
            let info = {
                let mut p = app.predictions.lock();
                let Some(e) = p.get_mut(&event_id) else { return };
                if !e.bet_confirmed {
                    return;
                }
                let r = &pred["result"];
                let placed = e.bet.decision.as_ref().map(|d| d.amount).unwrap_or(0);
                let res = crate::logic::parse_prediction_result(&jstr(&r["type"]), r["points_won"].as_i64(), placed);
                e.result = Some(res.clone());
                let decision = e
                    .bet
                    .decision
                    .as_ref()
                    .and_then(|d| {
                        e.bet.outcomes.get(d.choice).map(|o| (d.choice + 1, o.title.clone(), o.color.clone()))
                    })
                    .unwrap_or((0, String::new(), String::new()));
                (e.to_string(), e.title.clone(), decision, res)
            };
            let (label, title, (choice, otitle, color), res) = info;
            app.notifier.event(
                Event::bet_result(&res.kind),
                format!("📊 {label} - Decision: {choice}: {otitle} ({color}) - Result: {}", res.text),
            );
            {
                let mut s = app.streamers.lock();
                s[idx].update_history("PREDICTION", res.gained, 1);
                // Undo the duplicate record from community-points-user-v1.
                match res.kind.as_str() {
                    "REFUND" => s[idx].update_history("REFUND", -res.placed, -1),
                    "WIN" => s[idx].update_history("PREDICTION", -res.won, -1),
                    _ => {}
                }
            }
            app.record_annotation(idx, &res.kind, &title);
        }
        _ => {}
    }
}
