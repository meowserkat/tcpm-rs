//! Runtime state: streamers, streams, drops campaigns, community goals, predictions.

use crate::config::StreamerSettings;
use crate::constants::DROP_ID;
use crate::logic::{millify, Bet, DropProgress, Outcome, PredictionResult};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use tokio::task::JoinHandle;

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub fn parse_dt(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|d| d.with_timezone(&Utc))
}

pub fn jstr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Read a JSON object we are going to rewrite. `Ok(None)`: no file yet, or a damaged one that
/// was set aside as `.bad`. `Err`: the file can't be read or set aside, so don't overwrite it.
pub fn read_json(path: &std::path::Path) -> std::io::Result<Option<Value>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) if v.is_object() => Ok(Some(v)),
        _ => {
            let bad = path.with_extension("json.bad");
            std::fs::rename(path, &bad)?;
            tracing::error!("{} is damaged; kept as {}", path.display(), bad.display());
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn damaged_file_is_kept_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("tcpm-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("u.json");
        assert!(super::read_json(&p).unwrap().is_none());
        std::fs::write(&p, "{half").unwrap();
        assert!(super::read_json(&p).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(dir.join("u.json.bad")).unwrap(), "{half");
        assert!(!p.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

// ---------------------------------------------------------------- stream

#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    pub id: String,
    pub name: String,
    pub display_name: String,
}

impl Game {
    pub fn from_json(v: &Value) -> Option<Game> {
        if v.is_null() || !v.is_object() {
            return None;
        }
        Some(Game {
            id: jstr(&v["id"]),
            name: jstr(&v["name"]),
            display_name: v["displayName"].as_str().map(String::from).unwrap_or_else(|| jstr(&v["name"])),
        })
    }
}

#[derive(Debug, Default)]
pub struct Stream {
    pub broadcast_id: Option<String>,
    pub title: String,
    pub game: Option<Game>,
    pub tags: Vec<String>,
    pub drops_tags: bool,
    pub campaigns: Vec<Campaign>,
    pub campaigns_ids: Vec<String>,
    pub viewers_count: i64,
    pub spade_url: Option<String>,
    pub payload: Option<Value>,
    pub watch_streak_missing: bool,
    pub minute_watched: f64,
    last_update: f64,
    minute_watched_ts: f64,
}

impl Stream {
    pub fn new() -> Self {
        let mut s = Stream::default();
        s.init_watch_streak();
        s
    }

    pub fn update(&mut self, broadcast_id: String, title: String, game: Option<Game>, tags: &Value, viewers: i64) {
        self.broadcast_id = Some(broadcast_id);
        self.title = title.trim().to_string();
        self.game = game;
        let tags = tags.as_array().cloned().unwrap_or_default();
        self.drops_tags = self.game.is_some() && tags.iter().any(|t| t["id"].as_str() == Some(DROP_ID));
        self.tags = tags.iter().filter_map(|t| t["localizedName"].as_str().map(String::from)).collect();
        self.viewers_count = viewers;
        self.last_update = now();
    }

    pub fn update_required(&self) -> bool {
        self.last_update == 0.0 || self.update_elapsed() >= 120.0
    }

    pub fn update_elapsed(&self) -> f64 {
        if self.last_update == 0.0 {
            0.0
        } else {
            now() - self.last_update
        }
    }

    pub fn init_watch_streak(&mut self) {
        self.watch_streak_missing = true;
        self.minute_watched = 0.0;
        self.minute_watched_ts = 0.0;
    }

    pub fn update_minute_watched(&mut self) {
        let t = now();
        if self.minute_watched_ts != 0.0 {
            self.minute_watched += (t - self.minute_watched_ts) / 60.0;
        }
        self.minute_watched_ts = t;
    }

    pub fn game_display(&self) -> String {
        self.game.as_ref().map(|g| g.display_name.clone()).unwrap_or_else(|| "None".into())
    }
}

impl fmt::Display for Stream {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} [{}]", self.title, self.game_display())
    }
}

// ---------------------------------------------------------------- drops

#[derive(Debug, Clone)]
pub struct Drop {
    pub id: String,
    pub name: String,
    pub benefit: String,
    pub start_at: Option<DateTime<Utc>>,
    pub end_at: Option<DateTime<Utc>>,
    pub progress: DropProgress,
}

impl Drop {
    pub fn from_json(v: &Value) -> Drop {
        let mut benefits: Vec<String> = v["benefitEdges"]
            .as_array()
            .map(|a| a.iter().filter_map(|b| b["benefit"]["name"].as_str().map(String::from)).collect())
            .unwrap_or_default();
        benefits.sort();
        benefits.dedup();
        Drop {
            id: jstr(&v["id"]),
            name: jstr(&v["name"]),
            benefit: benefits.join(", "),
            start_at: parse_dt(&v["startAt"]),
            end_at: parse_dt(&v["endAt"]),
            progress: DropProgress {
                minutes_required: v["requiredMinutesWatched"].as_i64().unwrap_or(0),
                ..Default::default()
            },
        }
    }

    pub fn dt_match(&self) -> bool {
        let n = Utc::now();
        matches!((self.start_at, self.end_at), (Some(s), Some(e)) if s < n && n < e)
    }

    /// Apply a `self` progress block from the inventory.
    pub fn update(&mut self, p: &Value) {
        self.progress.update(
            p["currentMinutesWatched"].as_i64().unwrap_or(0),
            p["hasPreconditionsMet"].as_bool().unwrap_or(false),
            p["dropInstanceID"].as_str().map(String::from),
            p["isClaimed"].as_bool().unwrap_or(false),
        );
    }
}

impl fmt::Display for Drop {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{} ({}) {}/{} ({}%)",
            self.name,
            self.benefit,
            self.progress.current_minutes_watched,
            self.progress.minutes_required,
            self.progress.percentage_progress
        )
    }
}

#[derive(Debug, Clone)]
pub struct Campaign {
    pub id: String,
    pub name: String,
    pub game: Option<Game>,
    #[allow(dead_code)]
    pub status: String,
    pub in_inventory: bool,
    pub start_at: Option<DateTime<Utc>>,
    pub end_at: Option<DateTime<Utc>>,
    #[allow(dead_code)]
    pub channels: Vec<String>,
    pub drops: Vec<Drop>,
}

impl Campaign {
    pub fn from_json(v: &Value) -> Campaign {
        Campaign {
            id: jstr(&v["id"]),
            name: jstr(&v["name"]),
            game: Game::from_json(&v["game"]),
            status: jstr(&v["status"]),
            in_inventory: false,
            start_at: parse_dt(&v["startAt"]),
            end_at: parse_dt(&v["endAt"]),
            channels: v["allow"]["channels"]
                .as_array()
                .map(|a| a.iter().map(|c| jstr(&c["id"])).collect())
                .unwrap_or_default(),
            drops: v["timeBasedDrops"].as_array().map(|a| a.iter().map(Drop::from_json).collect()).unwrap_or_default(),
        }
    }

    pub fn dt_match(&self) -> bool {
        let n = Utc::now();
        matches!((self.start_at, self.end_at), (Some(s), Some(e)) if s < n && n < e)
    }

    /// Drop everything already claimed or outside its time window.
    pub fn clear_drops(&mut self) {
        self.drops.retain(|d| d.dt_match() && !d.progress.is_claimed);
    }

    pub fn same_game(&self, g: &Option<Game>) -> bool {
        match (&self.game, g) {
            (Some(a), Some(b)) => (!a.id.is_empty() && a.id == b.id) || a.name == b.name,
            _ => false,
        }
    }
}

impl fmt::Display for Campaign {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{}, Game: {} - Drops: {} pcs. - In inventory: {}",
            self.name,
            self.game.as_ref().map(|g| g.display_name.as_str()).unwrap_or("?"),
            self.drops.len(),
            self.in_inventory
        )
    }
}

// ---------------------------------------------------------------- community goals

#[derive(Debug, Clone)]
pub struct CommunityGoal {
    pub id: String,
    pub title: String,
    pub is_in_stock: bool,
    pub points_contributed: i64,
    pub amount_needed: i64,
    pub per_stream_user_maximum_contribution: i64,
    pub status: String,
}

impl CommunityGoal {
    pub fn from_gql(v: &Value) -> Self {
        CommunityGoal {
            id: jstr(&v["id"]),
            title: jstr(&v["title"]),
            is_in_stock: v["isInStock"].as_bool().unwrap_or(false),
            points_contributed: v["pointsContributed"].as_i64().unwrap_or(0),
            amount_needed: v["amountNeeded"].as_i64().unwrap_or(0),
            per_stream_user_maximum_contribution: v["perStreamUserMaximumContribution"].as_i64().unwrap_or(0),
            status: jstr(&v["status"]),
        }
    }
    pub fn from_pubsub(v: &Value) -> Self {
        CommunityGoal {
            id: jstr(&v["id"]),
            title: jstr(&v["title"]),
            is_in_stock: v["is_in_stock"].as_bool().unwrap_or(false),
            points_contributed: v["points_contributed"].as_i64().unwrap_or(0),
            amount_needed: v["goal_amount"].as_i64().unwrap_or(0),
            per_stream_user_maximum_contribution: v["per_stream_maximum_user_contribution"].as_i64().unwrap_or(0),
            status: jstr(&v["status"]),
        }
    }
    pub fn amount_left(&self) -> i64 {
        self.amount_needed - self.points_contributed
    }
}

// ---------------------------------------------------------------- streamer

#[derive(Debug, Default, Clone, Copy)]
pub struct HistoryEntry {
    pub counter: i64,
    pub amount: i64,
}

pub struct Streamer {
    pub username: String,
    pub channel_id: String,
    pub settings: StreamerSettings,
    pub is_online: bool,
    pub stream_up: f64,
    pub online_at: f64,
    pub offline_at: f64,
    pub channel_points: i64,
    pub starting_points: i64,
    /// A real balance has arrived, so `starting_points` is set.
    has_balance: bool,
    pub community_goals: HashMap<String, CommunityGoal>,
    #[allow(dead_code)]
    pub viewer_is_mod: bool,
    pub active_multipliers: Vec<f64>,
    pub stream: Stream,
    pub raid_id: Option<String>,
    pub history: BTreeMap<String, HistoryEntry>,
    pub chat: Option<JoinHandle<()>>,
    // --- web GUI controls & stats
    /// Unchecked in the GUI: never watched, no chat, no predictions.
    pub enabled: bool,
    /// Removed (unfollowed) from the GUI: hidden, never watched.
    pub hidden: bool,
    /// Saved state (order/flags/lifetime stats) has been applied to this entry.
    pub state_loaded: bool,
    /// User-chosen order (0 = highest). Used for the ORDER priority and pin tie-breaks.
    pub rank: usize,
    /// Pinned in the GUI: takes one of the 2 credited watch slots first.
    pub pinned: bool,
    /// Currently one of the (max 2) channels receiving watch credit.
    pub watching: bool,
    pub session_watch_secs: f64,
    /// Lifetime credited watch time (persisted).
    pub total_watch_secs: f64,
    /// Lifetime points earned by reason (persisted).
    pub lifetime_earned: BTreeMap<String, i64>,
    pub last_watch_ok: f64,
    /// Start time of the channel's most recent broadcast (from Twitch).
    pub last_broadcast_at: Option<DateTime<Utc>>,
    pub last_broadcast_title: String,
    pub last_broadcast_game: String,
}

impl Streamer {
    pub fn new(username: String, channel_id: String, settings: StreamerSettings) -> Self {
        Streamer {
            username,
            channel_id,
            settings,
            is_online: false,
            stream_up: 0.0,
            online_at: 0.0,
            offline_at: 0.0,
            channel_points: 0,
            starting_points: 0,
            has_balance: false,
            community_goals: HashMap::new(),
            viewer_is_mod: false,
            active_multipliers: vec![],
            stream: Stream::new(),
            raid_id: None,
            history: BTreeMap::new(),
            chat: None,
            enabled: true,
            hidden: false,
            state_loaded: false,
            rank: usize::MAX,
            pinned: false,
            watching: false,
            session_watch_secs: 0.0,
            total_watch_secs: 0.0,
            lifetime_earned: BTreeMap::new(),
            last_watch_ok: 0.0,
            last_broadcast_at: None,
            last_broadcast_title: String::new(),
            last_broadcast_game: String::new(),
        }
    }

    pub fn set_balance(&mut self, points: i64) {
        if !self.has_balance {
            self.has_balance = true;
            self.starting_points = points;
        }
        self.channel_points = points;
    }

    /// Credit watch time after a successful minute-watched ping.
    pub fn credit_watch(&mut self) {
        let t = now();
        if self.last_watch_ok > 0.0 {
            let d = (t - self.last_watch_ok).min(60.0);
            self.session_watch_secs += d;
            self.total_watch_secs += d;
        }
        self.last_watch_ok = t;
    }

    pub fn update_history(&mut self, reason: &str, earned: i64, counter: i64) {
        *self.lifetime_earned.entry(reason.to_string()).or_default() += earned;
        let e = self.history.entry(reason.to_string()).or_default();
        e.counter += counter;
        e.amount += earned;
        if reason == "WATCH_STREAK" {
            self.stream.watch_streak_missing = false;
        }
    }

    pub fn print_history(&self) -> Vec<String> {
        self.history
            .iter()
            .filter(|(_, v)| v.counter != 0)
            .map(|(k, v)| format!("{k} ({} times, {} gained)", v.counter, millify(v.amount)))
            .collect()
    }

    pub fn stream_up_elapsed(&self) -> bool {
        self.stream_up == 0.0 || now() - self.stream_up > 120.0
    }

    pub fn drops_condition(&self) -> bool {
        self.settings.claim_drops && self.is_online && !self.stream.campaigns_ids.is_empty()
    }

    pub fn total_multiplier(&self) -> f64 {
        self.active_multipliers.iter().sum()
    }

    pub fn streak_candidate(&self) -> bool {
        self.settings.watch_streak
            && self.stream.watch_streak_missing
            && (self.offline_at == 0.0 || (now() - self.offline_at) / 60.0 > 30.0)
            && self.stream.minute_watched < 7.0
    }

    pub fn label(&self, less: bool) -> String {
        if less {
            format!("{} ({} points)", self.username, millify(self.channel_points))
        } else {
            format!(
                "Streamer(username={}, channel_id={}, channel_points={})",
                self.username,
                self.channel_id,
                millify(self.channel_points)
            )
        }
    }
}

// ---------------------------------------------------------------- predictions

pub struct EventPrediction {
    pub streamer_idx: usize,
    pub streamer_name: String,
    #[allow(dead_code)]
    pub event_id: String,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub window_seconds: f64,
    pub status: String,
    pub result: Option<PredictionResult>,
    pub bet_confirmed: bool,
    pub bet_placed: bool,
    pub bet: Bet,
}

impl EventPrediction {
    pub fn outcomes_from_json(v: &Value) -> Vec<Outcome> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .map(|o| Outcome {
                        id: jstr(&o["id"]),
                        title: jstr(&o["title"]).trim().to_string(),
                        color: jstr(&o["color"]),
                        total_users: o["total_users"].as_i64().unwrap_or(0),
                        total_points: o["total_points"].as_i64().unwrap_or(0),
                        ..Default::default()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn closing_bet_after(&self, at: DateTime<Utc>) -> f64 {
        let elapsed = (at - self.created_at).num_milliseconds() as f64 / 1000.0;
        crate::logic::round2(self.window_seconds - elapsed)
    }
}

impl fmt::Display for EventPrediction {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "EventPrediction: {} - {}", self.streamer_name, self.title)
    }
}
