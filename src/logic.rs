//! Pure, dependency-free logic: betting strategies, watch priority,
//! drop progress tracking and number formatting.
//! Everything here is deterministic (randomness is injected) so it is unit-testable.

use std::fmt;
use std::str::FromStr;

// ---------------------------------------------------------------- helpers

/// Python `millify(n, precision=2)` equivalent: 1234 -> "1.23k", 1000 -> "1k".
pub fn millify(n: i64) -> String {
    let neg = n < 0;
    let mut v = (n as f64).abs();
    let suffixes = ["", "k", "M", "B", "T"];
    let mut i = 0;
    while v >= 1000.0 && i < suffixes.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    let mut s = format!("{:.2}", v);
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    format!("{}{}{}", if neg { "-" } else { "" }, s, suffixes[i])
}

pub fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

pub fn percentage(a: i64, b: i64) -> i64 {
    if a == 0 || b == 0 {
        0
    } else {
        ((a as f64 / b as f64) * 100.0) as i64
    }
}

/// Random alphanumeric string from a caller-supplied RNG closure (returns 0..62).
pub fn nonce_from(mut rnd: impl FnMut() -> usize, len: usize) -> String {
    const CHARS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    (0..len).map(|_| CHARS[rnd() % CHARS.len()] as char).collect()
}

fn parse_err(kind: &str, s: &str) -> String {
    format!("invalid {kind}: '{s}'")
}

// ---------------------------------------------------------------- enums

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strategy {
    MostVoted,
    HighOdds,
    Percentage,
    SmartMoney,
    Smart,
    Number(usize), // NUMBER_1..NUMBER_8 -> index 0..7
}

impl FromStr for Strategy {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let u = s.trim().to_ascii_uppercase();
        Ok(match u.as_str() {
            "MOST_VOTED" => Strategy::MostVoted,
            "HIGH_ODDS" => Strategy::HighOdds,
            "PERCENTAGE" => Strategy::Percentage,
            "SMART_MONEY" => Strategy::SmartMoney,
            "SMART" => Strategy::Smart,
            _ => {
                if let Some(n) = u.strip_prefix("NUMBER_") {
                    match n.parse::<usize>() {
                        Ok(n) if (1..=8).contains(&n) => Strategy::Number(n - 1),
                        _ => return Err(parse_err("strategy", s)),
                    }
                } else {
                    return Err(parse_err("strategy", s));
                }
            }
        })
    }
}

impl fmt::Display for Strategy {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Strategy::MostVoted => write!(f, "MOST_VOTED"),
            Strategy::HighOdds => write!(f, "HIGH_ODDS"),
            Strategy::Percentage => write!(f, "PERCENTAGE"),
            Strategy::SmartMoney => write!(f, "SMART_MONEY"),
            Strategy::Smart => write!(f, "SMART"),
            Strategy::Number(i) => write!(f, "NUMBER_{}", i + 1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    Gt,
    Lt,
    Gte,
    Lte,
}

impl FromStr for Condition {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_uppercase().as_str() {
            "GT" => Ok(Condition::Gt),
            "LT" => Ok(Condition::Lt),
            "GTE" => Ok(Condition::Gte),
            "LTE" => Ok(Condition::Lte),
            _ => Err(parse_err("condition", s)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutcomeKey {
    PercentageUsers,
    OddsPercentage,
    Odds,
    TopPoints,
    TotalUsers,
    TotalPoints,
    DecisionUsers,
    DecisionPoints,
}

impl FromStr for OutcomeKey {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "percentage_users" => OutcomeKey::PercentageUsers,
            "odds_percentage" => OutcomeKey::OddsPercentage,
            "odds" => OutcomeKey::Odds,
            "top_points" => OutcomeKey::TopPoints,
            "total_users" => OutcomeKey::TotalUsers,
            "total_points" => OutcomeKey::TotalPoints,
            "decision_users" => OutcomeKey::DecisionUsers,
            "decision_points" => OutcomeKey::DecisionPoints,
            _ => return Err(parse_err("outcome key", s)),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayMode {
    FromStart,
    FromEnd,
    Percentage,
}

impl FromStr for DelayMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_uppercase().as_str() {
            "FROM_START" => Ok(DelayMode::FromStart),
            "FROM_END" => Ok(DelayMode::FromEnd),
            "PERCENTAGE" => Ok(DelayMode::Percentage),
            _ => Err(parse_err("delay mode", s)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Order,
    Streak,
    Drops,
    Subscribed,
    PointsAscending,
    PointsDescending,
}

impl FromStr for Priority {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s.trim().to_ascii_uppercase().as_str() {
            "ORDER" => Priority::Order,
            "STREAK" => Priority::Streak,
            "DROPS" => Priority::Drops,
            "SUBSCRIBED" => Priority::Subscribed,
            "POINTS_ASCENDING" => Priority::PointsAscending,
            "POINTS_DESCENDING" => Priority::PointsDescending,
            _ => return Err(parse_err("priority", s)),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatPresence {
    Always,
    Never,
    Online,
    Offline,
}

impl FromStr for ChatPresence {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_uppercase().as_str() {
            "ALWAYS" => Ok(ChatPresence::Always),
            "NEVER" => Ok(ChatPresence::Never),
            "ONLINE" => Ok(ChatPresence::Online),
            "OFFLINE" => Ok(ChatPresence::Offline),
            _ => Err(parse_err("chat presence", s)),
        }
    }
}

impl ChatPresence {
    /// Should we be in chat given the streamer's online state?
    pub fn wants_chat(self, is_online: bool) -> bool {
        match self {
            ChatPresence::Always => true,
            ChatPresence::Never => false,
            ChatPresence::Online => is_online,
            ChatPresence::Offline => !is_online,
        }
    }
}

// ---------------------------------------------------------------- bet settings

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterCondition {
    pub by: OutcomeKey,
    pub condition: Condition,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BetSettings {
    pub strategy: Strategy,
    pub percentage: f64,
    pub percentage_gap: f64,
    pub max_points: i64,
    pub minimum_points: i64,
    pub stealth_mode: bool,
    pub filter_condition: Option<FilterCondition>,
    pub delay: f64,
    pub delay_mode: DelayMode,
}

impl Default for BetSettings {
    fn default() -> Self {
        BetSettings {
            strategy: Strategy::Smart,
            percentage: 5.0,
            percentage_gap: 20.0,
            max_points: 50_000,
            minimum_points: 0,
            stealth_mode: false,
            filter_condition: None,
            delay: 6.0,
            delay_mode: DelayMode::FromEnd,
        }
    }
}

impl BetSettings {
    /// How many seconds after event creation the bet should be placed.
    pub fn prediction_window(&self, window_seconds: f64) -> f64 {
        match self.delay_mode {
            DelayMode::FromStart => self.delay.min(window_seconds),
            DelayMode::FromEnd => (window_seconds - self.delay).max(0.0),
            DelayMode::Percentage => window_seconds * self.delay,
        }
    }
}

// ---------------------------------------------------------------- bet

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub id: String,
    pub title: String,
    pub color: String,
    pub total_users: i64,
    pub total_points: i64,
    pub top_points: i64,
    pub percentage_users: f64,
    pub odds: f64,
    pub odds_percentage: f64,
}

impl Outcome {
    fn get(&self, key: OutcomeKey) -> f64 {
        match key {
            OutcomeKey::PercentageUsers => self.percentage_users,
            OutcomeKey::OddsPercentage => self.odds_percentage,
            OutcomeKey::Odds => self.odds,
            OutcomeKey::TopPoints => self.top_points as f64,
            OutcomeKey::TotalUsers | OutcomeKey::DecisionUsers => self.total_users as f64,
            OutcomeKey::TotalPoints | OutcomeKey::DecisionPoints => self.total_points as f64,
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{} ({}), Points: {}, Users: {} ({}%), Odds: {} ({}%)",
            self.title,
            self.color,
            millify(self.total_points),
            millify(self.total_users),
            self.percentage_users,
            self.odds,
            self.odds_percentage
        )
    }
}

/// Live outcome numbers as received from PubSub.
#[derive(Debug, Clone, Default)]
pub struct OutcomeUpdate {
    pub total_users: i64,
    pub total_points: i64,
    /// Points of each top predictor.
    pub top_predictors: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub choice: usize,
    pub amount: i64,
    pub id: String,
}

#[derive(Debug, Clone)]
pub struct Bet {
    pub outcomes: Vec<Outcome>,
    pub decision: Option<Decision>,
    pub total_users: i64,
    pub total_points: i64,
    pub settings: BetSettings,
}

impl Bet {
    pub fn new(outcomes: Vec<Outcome>, settings: BetSettings) -> Self {
        Bet { outcomes, decision: None, total_users: 0, total_points: 0, settings }
    }

    pub fn update_outcomes(&mut self, updates: &[OutcomeUpdate]) {
        for (o, u) in self.outcomes.iter_mut().zip(updates) {
            o.total_users = u.total_users;
            o.total_points = u.total_points;
            if let Some(max) = u.top_predictors.iter().max() {
                o.top_points = *max;
            }
        }
        self.total_users = self.outcomes.iter().map(|o| o.total_users).sum();
        self.total_points = self.outcomes.iter().map(|o| o.total_points).sum();
        if self.total_users > 0 && self.total_points > 0 {
            let (tu, tp) = (self.total_users as f64, self.total_points as f64);
            for o in self.outcomes.iter_mut() {
                o.percentage_users = round2(100.0 * o.total_users as f64 / tu);
                o.odds = if o.total_points == 0 { 0.0 } else { round2(tp / o.total_points as f64) };
                o.odds_percentage = if o.odds == 0.0 { 0.0 } else { round2(100.0 / o.odds) };
            }
        }
    }

    fn argmax(&self, key: OutcomeKey) -> usize {
        let mut largest = 0;
        for (i, o) in self.outcomes.iter().enumerate() {
            if o.get(key) > self.outcomes[largest].get(key) {
                largest = i;
            }
        }
        largest
    }

    /// Returns (skip, compared_value). Must be called after `calculate`.
    pub fn skip(&self) -> (bool, f64) {
        let Some(fc) = self.settings.filter_condition else { return (false, 0.0) };
        let compared = match fc.by {
            OutcomeKey::TotalUsers | OutcomeKey::TotalPoints => self.outcomes.iter().map(|o| o.get(fc.by)).sum::<f64>(),
            _ => {
                let idx = self.decision.as_ref().map(|d| d.choice).unwrap_or(0);
                self.outcomes.get(idx).map(|o| o.get(fc.by)).unwrap_or(0.0)
            }
        };
        let pass = match fc.condition {
            Condition::Gt => compared > fc.value,
            Condition::Lt => compared < fc.value,
            Condition::Gte => compared >= fc.value,
            Condition::Lte => compared <= fc.value,
        };
        (!pass, compared)
    }

    /// `stealth_reduce` is a random number in [1,5) supplied by the caller.
    pub fn calculate(&mut self, balance: i64, stealth_reduce: f64) -> Option<Decision> {
        if self.outcomes.is_empty() {
            self.decision = None;
            return None;
        }
        let choice = match self.settings.strategy {
            Strategy::MostVoted => self.argmax(OutcomeKey::TotalUsers),
            Strategy::HighOdds => self.argmax(OutcomeKey::Odds),
            Strategy::Percentage => self.argmax(OutcomeKey::OddsPercentage),
            Strategy::SmartMoney => self.argmax(OutcomeKey::TopPoints),
            Strategy::Number(n) => {
                if self.outcomes.len() > n {
                    n
                } else {
                    0
                }
            }
            Strategy::Smart => {
                let a = self.outcomes.first().map(|o| o.percentage_users).unwrap_or(0.0);
                let b = self.outcomes.get(1).map(|o| o.percentage_users).unwrap_or(0.0);
                if (a - b).abs() < self.settings.percentage_gap {
                    self.argmax(OutcomeKey::Odds)
                } else {
                    self.argmax(OutcomeKey::TotalUsers)
                }
            }
        };
        let o = &self.outcomes[choice];
        let mut amount =
            ((balance as f64 * (self.settings.percentage / 100.0)) as i64).min(self.settings.max_points) as f64;
        if self.settings.stealth_mode && amount >= o.top_points as f64 {
            amount = o.top_points as f64 - stealth_reduce;
        }
        let d = Decision { choice, amount: amount.max(0.0) as i64, id: o.id.clone() };
        self.decision = Some(d.clone());
        Some(d)
    }
}

impl fmt::Display for Bet {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Bet(total_users={}, total_points={})", millify(self.total_users), millify(self.total_points))?;
        for (i, o) in self.outcomes.iter().enumerate() {
            write!(f, "\n\t\tOutcome {}({})", i + 1, o)?;
        }
        Ok(())
    }
}

/// Result of a resolved prediction from the user's perspective.
#[derive(Debug, Clone, PartialEq)]
pub struct PredictionResult {
    pub kind: String, // WIN / LOSE / REFUND
    pub placed: i64,
    pub won: i64,
    pub gained: i64,
    pub text: String,
}

pub fn parse_prediction_result(kind: &str, points_won: Option<i64>, placed_amount: i64) -> PredictionResult {
    let refund = kind == "REFUND";
    let placed = placed_amount;
    let won = points_won.unwrap_or(0);
    let gained = if refund { 0 } else { won - placed };
    let action = match kind {
        "LOSE" => "Lost",
        "REFUND" => "Refunded",
        _ => "Gained",
    };
    let prefix = if gained >= 0 { "+" } else { "" };
    PredictionResult {
        kind: kind.to_string(),
        placed,
        won,
        gained,
        text: format!("{kind}, {action}: {prefix}{}", millify(gained)),
    }
}

// ---------------------------------------------------------------- priority

/// A snapshot of the per-streamer facts the watch scheduler needs.
#[derive(Debug, Clone, Default)]
pub struct WatchCandidate {
    pub index: usize,
    pub points: i64,
    /// watch_streak enabled, streak missing, >30 min since last offline, < 7 min watched
    pub streak_candidate: bool,
    pub drops_condition: bool,
    pub multiplier: f64,
    /// Pinned by the user in the web GUI: always gets watch credit first.
    pub pinned: bool,
}

/// Twitch only credits two concurrently-watched channels; pick them.
pub fn select_streamers(cands: &[WatchCandidate], priority: &[Priority], max: usize) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    let push = |out: &mut Vec<usize>, i: usize| {
        if out.len() < max && !out.contains(&i) {
            out.push(i);
        }
    };
    // Pinned channels (in list order) always come first.
    for c in cands.iter().filter(|c| c.pinned) {
        push(&mut out, c.index);
    }
    for p in priority {
        if out.len() >= max {
            break;
        }
        match p {
            Priority::Order => {
                for c in cands {
                    push(&mut out, c.index);
                }
            }
            Priority::PointsAscending | Priority::PointsDescending => {
                let mut v: Vec<&WatchCandidate> = cands.iter().collect();
                v.sort_by_key(|c| c.points);
                if *p == Priority::PointsDescending {
                    v.reverse();
                }
                for c in v {
                    push(&mut out, c.index);
                }
            }
            Priority::Streak => {
                for c in cands.iter().filter(|c| c.streak_candidate) {
                    push(&mut out, c.index);
                }
            }
            Priority::Drops => {
                for c in cands.iter().filter(|c| c.drops_condition) {
                    push(&mut out, c.index);
                }
            }
            Priority::Subscribed => {
                let mut v: Vec<&WatchCandidate> = cands.iter().filter(|c| c.multiplier > 0.0).collect();
                v.sort_by(|a, b| b.multiplier.partial_cmp(&a.multiplier).unwrap_or(std::cmp::Ordering::Equal));
                for c in v {
                    push(&mut out, c.index);
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- drops

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DropProgress {
    pub minutes_required: i64,
    pub current_minutes_watched: i64,
    pub percentage_progress: i64,
    pub has_preconditions_met: Option<bool>,
    pub drop_instance_id: Option<String>,
    pub is_claimed: bool,
    pub is_claimable: bool,
    pub is_printable: bool,
}

impl DropProgress {
    pub fn update(&mut self, minutes: i64, preconditions: bool, instance_id: Option<String>, claimed: bool) {
        self.has_preconditions_met = Some(preconditions);
        let pct = percentage(minutes, self.minutes_required);
        let quarter = pct % 25 == 0;
        self.is_printable = minutes > self.current_minutes_watched
            && ((pct > self.percentage_progress && quarter && self.current_minutes_watched != 0)
                || (minutes == 1 && self.current_minutes_watched == 0));
        self.current_minutes_watched = minutes;
        self.drop_instance_id = instance_id;
        self.is_claimed = claimed;
        self.is_claimable = !claimed && self.drop_instance_id.is_some();
        self.percentage_progress = pct;
    }

    pub fn progress_bar(&self) -> String {
        let p = self.percentage_progress.clamp(0, 100);
        let progress = (p / 2) as usize;
        let remaining = 50usize.saturating_sub(progress);
        format!(
            "|{}{}|\t{}% [{}/{}]",
            "█".repeat(progress),
            " ".repeat(remaining),
            self.percentage_progress,
            self.current_minutes_watched,
            self.minutes_required
        )
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(id: &str) -> Outcome {
        Outcome { id: id.into(), title: id.into(), color: "BLUE".into(), ..Default::default() }
    }

    fn bet(strategy: Strategy) -> Bet {
        let mut b = Bet::new(vec![outcome("a"), outcome("b")], BetSettings { strategy, ..Default::default() });
        b.update_outcomes(&[
            OutcomeUpdate { total_users: 80, total_points: 1000, top_predictors: vec![50, 300] },
            OutcomeUpdate { total_users: 20, total_points: 3000, top_predictors: vec![2000] },
        ]);
        b
    }

    #[test]
    fn millify_matches_python() {
        assert_eq!(millify(999), "999");
        assert_eq!(millify(1000), "1k");
        assert_eq!(millify(1234), "1.23k");
        assert_eq!(millify(2_500_000), "2.5M");
        assert_eq!(millify(-1500), "-1.5k");
    }

    #[test]
    fn outcome_math() {
        let b = bet(Strategy::Smart);
        assert_eq!(b.total_users, 100);
        assert_eq!(b.outcomes[0].percentage_users, 80.0);
        assert_eq!(b.outcomes[0].odds, 4.0);
        assert_eq!(b.outcomes[1].odds, 1.33);
        assert_eq!(b.outcomes[0].odds_percentage, 25.0);
        assert_eq!(b.outcomes[0].top_points, 300);
    }

    #[test]
    fn strategies() {
        assert_eq!(bet(Strategy::MostVoted).calculate(1000, 1.0).unwrap().choice, 0);
        assert_eq!(bet(Strategy::HighOdds).calculate(1000, 1.0).unwrap().choice, 0);
        assert_eq!(bet(Strategy::Percentage).calculate(1000, 1.0).unwrap().choice, 1);
        assert_eq!(bet(Strategy::SmartMoney).calculate(1000, 1.0).unwrap().choice, 1);
        assert_eq!(bet(Strategy::Number(1)).calculate(1000, 1.0).unwrap().choice, 1);
        assert_eq!(bet(Strategy::Number(5)).calculate(1000, 1.0).unwrap().choice, 0);
        // gap 60 >= 20 -> most voted
        assert_eq!(bet(Strategy::Smart).calculate(1000, 1.0).unwrap().choice, 0);
    }

    #[test]
    fn amount_and_stealth() {
        let mut b = bet(Strategy::MostVoted);
        assert_eq!(b.calculate(10_000, 1.0).unwrap().amount, 500);
        b.settings.max_points = 100;
        assert_eq!(b.calculate(10_000, 1.0).unwrap().amount, 100);
        b.settings.max_points = 50_000;
        b.settings.stealth_mode = true;
        // 500 >= top_points 300 -> 300 - 2.5
        assert_eq!(b.calculate(10_000, 2.5).unwrap().amount, 297);
    }

    #[test]
    fn filter_skip() {
        let mut b = bet(Strategy::MostVoted);
        b.settings.filter_condition =
            Some(FilterCondition { by: OutcomeKey::TotalUsers, condition: Condition::Gt, value: 200.0 });
        b.calculate(1000, 1.0);
        assert_eq!(b.skip(), (true, 100.0));
        b.settings.filter_condition =
            Some(FilterCondition { by: OutcomeKey::DecisionUsers, condition: Condition::Gte, value: 80.0 });
        assert_eq!(b.skip(), (false, 80.0));
    }

    #[test]
    fn delay_modes() {
        let mut s = BetSettings::default();
        assert_eq!(s.prediction_window(120.0), 114.0);
        s.delay_mode = DelayMode::FromStart;
        assert_eq!(s.prediction_window(120.0), 6.0);
        s.delay_mode = DelayMode::Percentage;
        s.delay = 0.5;
        assert_eq!(s.prediction_window(120.0), 60.0);
    }

    #[test]
    fn prediction_results() {
        let r = parse_prediction_result("WIN", Some(1500), 500);
        assert_eq!((r.gained, r.text.as_str()), (1000, "WIN, Gained: +1k"));
        let r = parse_prediction_result("LOSE", None, 500);
        assert_eq!(r.gained, -500);
        let r = parse_prediction_result("REFUND", Some(500), 500);
        assert_eq!((r.placed, r.gained), (500, 0)); // the stake is needed to undo its record
    }

    #[test]
    fn priority_selection() {
        let c = vec![
            WatchCandidate { index: 0, points: 50, ..Default::default() },
            WatchCandidate { index: 3, points: 10, streak_candidate: true, ..Default::default() },
            WatchCandidate { index: 5, points: 99, drops_condition: true, ..Default::default() },
            WatchCandidate { index: 7, points: 5, multiplier: 1.2, ..Default::default() },
        ];
        use Priority::*;
        assert_eq!(select_streamers(&c, &[Streak, Drops, Order], 2), vec![3, 5]);
        assert_eq!(select_streamers(&c, &[Order], 2), vec![0, 3]);
        assert_eq!(select_streamers(&c, &[PointsDescending], 2), vec![5, 0]);
        assert_eq!(select_streamers(&c, &[PointsAscending], 2), vec![7, 3]);
        assert_eq!(select_streamers(&c, &[Subscribed, Order], 2), vec![7, 0]);
    }

    #[test]
    fn pinned_first() {
        let c = vec![
            WatchCandidate { index: 0, streak_candidate: true, ..Default::default() },
            WatchCandidate { index: 1, ..Default::default() },
            WatchCandidate { index: 2, pinned: true, ..Default::default() },
        ];
        assert_eq!(select_streamers(&c, &[Priority::Streak, Priority::Order], 2), vec![2, 0]);
    }

    #[test]
    fn second_slot_filled_when_first_channel_already_picked() {
        let c = vec![
            WatchCandidate { index: 0, pinned: true, points: 9, multiplier: 2.0, ..Default::default() },
            WatchCandidate { index: 1, points: 1, multiplier: 1.0, ..Default::default() },
        ];
        use Priority::*;
        for p in [Order, PointsDescending, Subscribed] {
            assert_eq!(select_streamers(&c, &[p], 2), vec![0, 1], "{p:?}");
        }
    }

    #[test]
    fn drop_progress() {
        let mut d = DropProgress { minutes_required: 60, ..Default::default() };
        d.update(1, true, None, false);
        assert!(d.is_printable);
        d.update(10, true, None, false);
        assert!(!d.is_printable);
        d.update(15, true, None, false); // 25%
        assert!(d.is_printable);
        d.update(60, true, Some("x".into()), false);
        assert!(d.is_claimable);
        assert!(d.progress_bar().contains("100% [60/60]"));
    }

    #[test]
    fn parsing() {
        assert_eq!("number_3".parse::<Strategy>().unwrap(), Strategy::Number(2));
        assert!("NUMBER_9".parse::<Strategy>().is_err());
        assert_eq!("points_descending".parse::<Priority>().unwrap(), Priority::PointsDescending);
        assert!(ChatPresence::Offline.wants_chat(false));
    }
}
