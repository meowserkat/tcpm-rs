//! TOML configuration (replaces the Python `run.py`/`example.py` runner script).

use crate::logic::{BetSettings, ChatPresence, DelayMode, FilterCondition, Priority};
use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub username: String,
    #[serde(default)]
    pub claim_drops_startup: bool,
    #[serde(default)]
    pub enable_analytics: bool,
    #[serde(default)]
    pub disable_at_in_nickname: bool,
    #[serde(default = "default_priority")]
    pub priority: Vec<String>,
    /// Also mine every channel you follow.
    #[serde(default)]
    pub followers: bool,
    #[serde(default = "default_followers_order")]
    pub followers_order: String,
    #[serde(default)]
    pub blacklist: Vec<String>,
    /// Where cookies/, logs/ and analytics/ are stored.
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    #[serde(default)]
    pub logger: LoggerCfg,
    #[serde(default)]
    pub analytics: AnalyticsCfg,
    #[serde(default)]
    pub streamer_defaults: StreamerSettingsCfg,
    #[serde(default)]
    pub streamers: Vec<StreamerCfg>,
    #[serde(default)]
    pub notifications: NotificationsCfg,
}

fn default_priority() -> Vec<String> {
    vec!["STREAK".into(), "DROPS".into(), "ORDER".into()]
}
fn default_followers_order() -> String {
    "ASC".into()
}
fn default_data_dir() -> PathBuf {
    PathBuf::from(".")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoggerCfg {
    /// Shorter log lines (like the Python `less=True`).
    #[serde(default)]
    pub less: bool,
    /// Console level: error|warn|info|debug|trace
    #[serde(default = "default_level")]
    pub console_level: String,
    /// Write a log file to <data_dir>/logs/<username>.log
    #[serde(default = "yes")]
    pub save: bool,
    #[serde(default = "default_level")]
    pub file_level: String,
}

impl Default for LoggerCfg {
    fn default() -> Self {
        LoggerCfg { less: false, console_level: default_level(), save: true, file_level: default_level() }
    }
}
fn default_level() -> String {
    "info".into()
}
fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnalyticsCfg {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Extra host names the GUI answers to, e.g. the public name of a reverse proxy.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// `refresh` and `days_ago` do nothing; accepted so older configs still load.
    #[serde(default, rename = "refresh")]
    _refresh: u32,
    #[serde(default, rename = "days_ago")]
    _days_ago: u32,
}
impl Default for AnalyticsCfg {
    fn default() -> Self {
        AnalyticsCfg { host: default_host(), port: default_port(), allowed_hosts: vec![], _refresh: 0, _days_ago: 0 }
    }
}
fn default_host() -> String {
    "127.0.0.1".into()
}
fn default_port() -> u16 {
    5000
}

/// Every field optional so per-streamer entries can override only what they need.
#[derive(Debug, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct StreamerSettingsCfg {
    pub make_predictions: Option<bool>,
    pub follow_raid: Option<bool>,
    pub claim_drops: Option<bool>,
    pub claim_moments: Option<bool>,
    pub watch_streak: Option<bool>,
    pub community_goals: Option<bool>,
    pub chat: Option<String>,
    #[serde(default)]
    pub bet: BetCfg,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct BetCfg {
    pub strategy: Option<String>,
    pub percentage: Option<f64>,
    pub percentage_gap: Option<f64>,
    pub max_points: Option<i64>,
    pub minimum_points: Option<i64>,
    pub stealth_mode: Option<bool>,
    pub delay: Option<f64>,
    pub delay_mode: Option<String>,
    pub filter_condition: Option<FilterCfg>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct FilterCfg {
    pub by: String,
    #[serde(rename = "where")]
    pub where_: String,
    pub value: f64,
}

/// A streamer entry: either `"name"` or `{ username = "name", settings = {...} }`.
#[derive(Debug, Deserialize, Clone)]
#[serde(untagged)]
pub enum StreamerCfg {
    Name(String),
    Full {
        username: String,
        #[serde(default)]
        settings: StreamerSettingsCfg,
    },
}

impl StreamerCfg {
    pub fn username(&self) -> String {
        match self {
            StreamerCfg::Name(n) => n.trim().to_lowercase(),
            StreamerCfg::Full { username, .. } => username.trim().to_lowercase(),
        }
    }
    pub fn overrides(&self) -> StreamerSettingsCfg {
        match self {
            StreamerCfg::Name(_) => StreamerSettingsCfg::default(),
            StreamerCfg::Full { settings, .. } => settings.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamerSettings {
    pub make_predictions: bool,
    pub follow_raid: bool,
    pub claim_drops: bool,
    pub claim_moments: bool,
    pub watch_streak: bool,
    pub community_goals: bool,
    pub chat: ChatPresence,
    pub bet: BetSettings,
}

impl StreamerSettingsCfg {
    /// Merge `self` (override) over `base` (defaults) and resolve to concrete settings.
    pub fn resolve(&self, base: &StreamerSettingsCfg) -> Result<StreamerSettings> {
        let b = &self.bet;
        let d = &base.bet;
        let def = BetSettings::default();
        let pick_s = |a: &Option<String>, b: &Option<String>| a.clone().or_else(|| b.clone());
        let bet = BetSettings {
            strategy: match pick_s(&b.strategy, &d.strategy) {
                Some(s) => s.parse().map_err(|e: String| anyhow!(e))?,
                None => def.strategy,
            },
            percentage: b.percentage.or(d.percentage).unwrap_or(def.percentage),
            percentage_gap: b.percentage_gap.or(d.percentage_gap).unwrap_or(def.percentage_gap),
            max_points: b.max_points.or(d.max_points).unwrap_or(def.max_points),
            minimum_points: b.minimum_points.or(d.minimum_points).unwrap_or(def.minimum_points),
            stealth_mode: b.stealth_mode.or(d.stealth_mode).unwrap_or(def.stealth_mode),
            delay: b.delay.or(d.delay).unwrap_or(def.delay),
            delay_mode: match pick_s(&b.delay_mode, &d.delay_mode) {
                Some(s) => s.parse().map_err(|e: String| anyhow!(e))?,
                None => def.delay_mode,
            },
            filter_condition: match b.filter_condition.as_ref().or(d.filter_condition.as_ref()) {
                Some(f) => Some(FilterCondition {
                    by: f.by.parse().map_err(|e: String| anyhow!(e))?,
                    condition: f.where_.parse().map_err(|e: String| anyhow!(e))?,
                    value: f.value,
                }),
                None => None,
            },
        };
        if bet.delay_mode == DelayMode::Percentage && !(0.0..=1.0).contains(&bet.delay) {
            return Err(anyhow!("delay_mode PERCENTAGE needs a delay from 0 to 1 (0.5 = halfway), not {}", bet.delay));
        }
        Ok(StreamerSettings {
            make_predictions: self.make_predictions.or(base.make_predictions).unwrap_or(true),
            follow_raid: self.follow_raid.or(base.follow_raid).unwrap_or(true),
            claim_drops: self.claim_drops.or(base.claim_drops).unwrap_or(true),
            claim_moments: self.claim_moments.or(base.claim_moments).unwrap_or(true),
            watch_streak: self.watch_streak.or(base.watch_streak).unwrap_or(true),
            community_goals: self.community_goals.or(base.community_goals).unwrap_or(false),
            chat: match pick_s(&self.chat, &base.chat) {
                Some(s) => s.parse().map_err(|e: String| anyhow!(e))?,
                None => ChatPresence::Online,
            },
            bet,
        })
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct NotificationsCfg {
    pub telegram: Option<TelegramCfg>,
    pub discord: Option<DiscordCfg>,
    pub webhook: Option<WebhookCfg>,
    pub gotify: Option<GotifyCfg>,
    pub pushover: Option<PushoverCfg>,
    pub matrix: Option<MatrixCfg>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct TelegramCfg {
    pub chat_id: i64,
    pub token: String,
    pub events: Vec<String>,
    #[serde(default)]
    pub disable_notification: bool,
}
#[derive(Debug, Deserialize, Clone)]
pub struct DiscordCfg {
    pub webhook_api: String,
    pub events: Vec<String>,
}
#[derive(Debug, Deserialize, Clone)]
pub struct WebhookCfg {
    pub endpoint: String,
    #[serde(default = "default_method")]
    pub method: String,
    pub events: Vec<String>,
}
fn default_method() -> String {
    "GET".into()
}
#[derive(Debug, Deserialize, Clone)]
pub struct GotifyCfg {
    pub endpoint: String,
    #[serde(default = "default_gotify_priority")]
    pub priority: i64,
    pub events: Vec<String>,
}
fn default_gotify_priority() -> i64 {
    8
}
#[derive(Debug, Deserialize, Clone)]
pub struct PushoverCfg {
    pub userkey: String,
    pub token: String,
    #[serde(default)]
    pub priority: i64,
    #[serde(default = "default_sound")]
    pub sound: String,
    pub events: Vec<String>,
}
fn default_sound() -> String {
    "pushover".into()
}
#[derive(Debug, Deserialize, Clone)]
pub struct MatrixCfg {
    /// e.g. "matrix.org"
    pub homeserver: String,
    pub room_id: String,
    /// Either an access token, or username+password to log in at startup.
    pub access_token: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub events: Vec<String>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Config = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        // A relative data_dir (default ".") means "next to config.toml", not "wherever the
        // program was launched from" — so cookies/, state/, logs/ and analytics/ are always
        // the same files no matter which folder you start tcpm from.
        if cfg.data_dir.is_relative() {
            let base = std::fs::canonicalize(path)
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                // Windows canonical paths start with \\?\ — strip it so paths read normally.
                .map(|d| {
                    let t = d.to_string_lossy();
                    match t.strip_prefix(r"\\?\") {
                        Some(rest) => std::path::PathBuf::from(rest),
                        None => d,
                    }
                })
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            cfg.data_dir = base.join(&cfg.data_dir);
        }
        if cfg.username.trim().is_empty() || cfg.username == "your-twitch-username" {
            return Err(anyhow!("please set `username` in {}", path.display()));
        }
        // Validate everything up-front so typos fail fast.
        cfg.priorities()?;
        StreamerSettingsCfg::default().resolve(&cfg.streamer_defaults)?;
        for s in &cfg.streamers {
            s.overrides().resolve(&cfg.streamer_defaults).with_context(|| format!("streamer {}", s.username()))?;
        }
        Ok(cfg)
    }

    pub fn priorities(&self) -> Result<Vec<Priority>> {
        self.priority.iter().map(|p| p.parse::<Priority>().map_err(|e| anyhow!(e))).collect()
    }
}

pub const EXAMPLE_CONFIG: &str = r#"# Twitch Channel Points Miner (Rust) configuration
username = "your-twitch-username"

claim_drops_startup = true      # claim everything in your inventory at startup
enable_analytics = true         # store points history & serve a web dashboard
disable_at_in_nickname = false  # chat mention detection without the leading '@'
priority = ["STREAK", "DROPS", "ORDER"]   # ORDER STREAK DROPS SUBSCRIBED POINTS_ASCENDING POINTS_DESCENDING
followers = false               # also add followed channels when `streamers` is not empty
followers_order = "ASC"         # ASC | DESC
blacklist = []
data_dir = "."                  # cookies/, state/, logs/, analytics/ (relative = next to this file)

# Leave empty to load every channel you follow (then order/enable them in the web GUI).
# Or list channels explicitly; per-channel overrides are optional:
# streamers = [
#     "channelname1",
#     { username = "channelname2", settings = { make_predictions = false, chat = "NEVER" } },
# ]
streamers = []

[logger]
less = false
console_level = "info"
save = true
file_level = "debug"

# Web GUI (always on) + analytics dashboard (if enable_analytics) are served here.
# No password: keep host on 127.0.0.1 unless you put it behind a reverse proxy with auth.
[analytics]
host = "127.0.0.1"
port = 5000
# allowed_hosts = ["miner.example.com"]  # host names the GUI also answers to (reverse proxy)

[streamer_defaults]
make_predictions = false
follow_raid = true
claim_drops = true
claim_moments = true
watch_streak = true
community_goals = false
chat = "ONLINE"                 # ALWAYS | NEVER | ONLINE | OFFLINE

[streamer_defaults.bet]
strategy = "SMART"              # MOST_VOTED HIGH_ODDS PERCENTAGE SMART_MONEY SMART NUMBER_1..NUMBER_8
percentage = 5
percentage_gap = 20
max_points = 50000
minimum_points = 20000
stealth_mode = true
delay_mode = "FROM_END"         # FROM_START | FROM_END | PERCENTAGE
delay = 6
# filter_condition = { by = "total_users", where = "LTE", value = 800 }


# --- Optional notifications. Events: STREAMER_ONLINE STREAMER_OFFLINE GAIN_FOR_RAID GAIN_FOR_CLAIM
# GAIN_FOR_WATCH GAIN_FOR_WATCH_STREAK BET_WIN BET_LOSE BET_REFUND BET_FILTERS BET_GENERAL
# BET_FAILED BET_START BONUS_CLAIM MOMENT_CLAIM JOIN_RAID DROP_CLAIM DROP_STATUS CHAT_MENTION

# [notifications.telegram]
# chat_id = 123456789
# token = "123456789:shfuihreuifheuifhiu34578347"
# events = ["STREAMER_ONLINE", "STREAMER_OFFLINE", "BET_LOSE", "CHAT_MENTION"]
# disable_notification = true

# [notifications.discord]
# webhook_api = "https://discord.com/api/webhooks/0123456789/0a1B2c3D4e5F6g7H8i9J"
# events = ["STREAMER_ONLINE", "BET_LOSE", "CHAT_MENTION"]

# [notifications.webhook]
# endpoint = "https://example.com/webhook"
# method = "GET"
# events = ["STREAMER_ONLINE", "BET_LOSE"]

# [notifications.gotify]
# endpoint = "https://example.com/message?token=TOKEN"
# priority = 8
# events = ["STREAMER_ONLINE", "BET_LOSE"]

# [notifications.pushover]
# userkey = "YOUR-ACCOUNT-TOKEN"
# token = "YOUR-APPLICATION-TOKEN"
# priority = 0
# sound = "pushover"
# events = ["CHAT_MENTION", "DROP_CLAIM"]

# [notifications.matrix]
# homeserver = "matrix.org"
# room_id = "!roomID:matrix.org"
# username = "botuser"
# password = "..."
# events = ["STREAMER_ONLINE", "BET_LOSE"]
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentage_delay_must_be_a_fraction() {
        let cfg = |delay| StreamerSettingsCfg {
            bet: BetCfg { delay_mode: Some("PERCENTAGE".into()), delay: Some(delay), ..Default::default() },
            ..Default::default()
        };
        assert!(cfg(0.5).resolve(&Default::default()).is_ok());
        assert!(cfg(6.0).resolve(&Default::default()).is_err());
    }

    #[test]
    fn example_config_parses() {
        let mut cfg: Config = toml::from_str(EXAMPLE_CONFIG).unwrap();
        cfg.username = "me".into();
        assert!(cfg.streamers.is_empty());
        let s = StreamerSettingsCfg::default().resolve(&cfg.streamer_defaults).unwrap();
        assert_eq!(s.bet.percentage, 5.0);
        assert_eq!(s.bet.minimum_points, 20000);
        assert!(cfg.priorities().is_ok());
    }
}
