//! Twitch session lifecycle: Play (connect), Stop (drop every Twitch connection while
//! the program and web GUI keep running) and Restart (stop + play).

use crate::app::App;
use crate::config::StreamerSettingsCfg;
use crate::models::Streamer;
use crate::notify::Event;
use crate::pubsub::{self, Topic};
use futures_util::StreamExt;
use rand::Rng;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Stopped,
    Starting,
    Running,
    Stopping,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Stopped => "stopped",
            Phase::Starting => "starting",
            Phase::Running => "running",
            Phase::Stopping => "stopping",
        }
    }
}

pub fn phase(app: &App) -> Phase {
    *app.phase.lock()
}

/// ▶ Play. No-op unless stopped.
pub async fn play(app: &Arc<App>) {
    let _g = app.control.lock().await;
    if phase(app) != Phase::Stopped {
        return;
    }
    *app.phase.lock() = Phase::Starting;
    app.running.store(true, Ordering::SeqCst);
    *app.loading.lock() = "Connecting to Twitch…".into();
    app.notifier.event(Event::Other, "▶ Connecting to Twitch…");
    let a = app.clone();
    let h = tokio::spawn(async move {
        if let Err(e) = run_session(&a).await {
            tracing::error!("Session failed to start: {e:#}");
            a.notifier.event(Event::Other, format!("⚠ Session failed to start: {e}"));
            // Can't hold the control lock here (we may be aborted by it), so stop inline.
            stop_inner(&a);
        }
    });
    app.tasks.lock().push(h);
}

/// ⏹ Stop. Aborts every Twitch-facing task and connection.
pub async fn stop(app: &Arc<App>) {
    let _g = app.control.lock().await;
    let p = phase(app);
    if p == Phase::Stopped || p == Phase::Stopping {
        return;
    }
    stop_inner(app);
    app.notifier.event(Event::Other, "⏹ Stopped: all Twitch connections closed");
}

fn stop_inner(app: &Arc<App>) {
    *app.phase.lock() = Phase::Stopping;
    app.running.store(false, Ordering::SeqCst);
    let tasks: Vec<_> = app.tasks.lock().drain(..).collect();
    for t in tasks {
        t.abort();
    }
    for s in app.streamers.lock().iter_mut() {
        if let Some(h) = s.chat.take() {
            h.abort();
        }
        s.watching = false;
    }
    app.save_state();
    *app.loading.lock() = String::new();
    *app.phase.lock() = Phase::Stopped;
}

/// 🔄 Restart: recycle all Twitch connections.
pub async fn restart(app: &Arc<App>) {
    app.notifier.event(Event::Other, "🔄 Restarting Twitch connections…");
    stop(app).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    play(app).await;
}

/// Everything that used to happen at startup, now repeatable.
async fn run_session(app: &Arc<App>) -> anyhow::Result<()> {
    if app.cfg.claim_drops_startup {
        *app.loading.lock() = "Claiming drops from your inventory…".into();
        app.notifier.event(Event::Other, "📦 Claiming drops from your inventory…");
        app.claim_all_drops_from_inventory().await;
    }

    // ---- resolve streamer list (keeps existing entries and their session stats)
    let blacklist: HashSet<String> = app.cfg.blacklist.iter().map(|s| s.trim().to_lowercase()).collect();
    let mut seen: HashSet<String> = app.streamers.lock().iter().map(|s| s.username.clone()).collect();
    let mut wanted: Vec<(String, StreamerSettingsCfg)> = vec![];
    for s in &app.cfg.streamers {
        let u = s.username();
        if !blacklist.contains(&u) && seen.insert(u.clone()) {
            wanted.push((u, s.overrides()));
        }
    }
    if app.cfg.followers || app.cfg.streamers.is_empty() {
        *app.loading.lock() = "Fetching the channels you follow…".into();
        app.notifier.event(Event::Other, "📋 Fetching the channels you follow…");
        let f = app.get_followers(&app.cfg.followers_order).await;
        tracing::info!("📋 Load {} followers from your profile!", f.len());
        for u in f {
            if !blacklist.contains(&u) && seen.insert(u.clone()) {
                wanted.push((u, StreamerSettingsCfg::default()));
            }
        }
    }
    let first_new = app.streamers.lock().len();
    if !wanted.is_empty() {
        tracing::info!("🤓 Loading data for {} new streamers. Please wait...", wanted.len());
    }
    let total = wanted.len();
    if total > 0 {
        *app.loading.lock() = format!("Looking up {total} channels…");
        app.notifier.event(Event::Other, format!("🔎 Looking up {total} channels…"));
        let logins: Vec<String> = wanted.iter().map(|(u, _)| u.clone()).collect();
        let ids = app.get_channel_ids(&logins).await;
        for (k, (u, over)) in wanted.into_iter().enumerate() {
            let id = match &ids {
                Some(map) => map.get(&u).cloned(),
                // Batch lookup unavailable: fall back to one request per channel.
                None => {
                    *app.loading.lock() = format!("Looking up channels… {}/{total}", k + 1);
                    let pause = rand::thread_rng().gen_range(0.3..0.7);
                    tokio::time::sleep(Duration::from_secs_f64(pause)).await;
                    app.get_channel_id(&u).await
                }
            };
            match id {
                Some(id) => {
                    let settings = over.resolve(&app.cfg.streamer_defaults)?;
                    app.streamers.lock().push(Streamer::new(u, id, settings));
                }
                None => tracing::info!("😢 Streamer {u} does not exist"),
            }
        }
    }
    let n = app.streamers.lock().len();
    if n == 0 {
        anyhow::bail!("no valid streamers to mine; add some to `streamers` or follow some channels");
    }
    // Keep removed channels in the Removed tab even after Twitch drops them from your follows.
    for (login, id) in app.saved_removed_channels() {
        let settings = StreamerSettingsCfg::default().resolve(&app.cfg.streamer_defaults)?;
        let mut st = Streamer::new(login, id, settings);
        st.hidden = true;
        st.enabled = false;
        app.streamers.lock().push(st);
    }
    app.load_state();
    app.normalize_ranks();
    app.save_state();
    let (pinned, disabled, removed) = {
        let s = app.streamers.lock();
        (
            s.iter().filter(|x| x.pinned).count(),
            s.iter().filter(|x| !x.enabled && !x.hidden).count(),
            s.iter().filter(|x| x.hidden).count(),
        )
    };
    tracing::info!(
        "💾 Restored channel order and settings from {} ({pinned} pinned, {disabled} disabled, {removed} removed)",
        app.state_file().display()
    );

    *app.loading.lock() = "Fetching last-stream dates…".into();
    app.notifier.event(Event::Other, format!("📅 Fetching last-stream dates for {n} channels…"));
    app.refresh_last_broadcasts().await;

    // Re-check every channel from scratch so chats and online state are rebuilt.
    for s in app.streamers.lock().iter_mut() {
        s.is_online = false;
        s.online_at = 0.0;
        s.offline_at = 0.0;
        s.watching = false;
    }
    app.notifier.event(Event::Other, format!("📡 Checking points and live status for {n} channels…"));
    // A few channels at a time (polite to Twitch, ~4x faster than one by one).
    let done = std::sync::atomic::AtomicUsize::new(0);
    futures_util::stream::iter(0..n)
        .for_each_concurrent(4, |i| {
            let app = app.clone();
            let done = &done;
            async move {
                let pause = rand::thread_rng().gen_range(0.2..0.5);
                tokio::time::sleep(Duration::from_secs_f64(pause)).await;
                app.load_channel_points_context(i).await;
                if i >= first_new {
                    let mut s = app.streamers.lock();
                    s[i].starting_points = s[i].channel_points;
                }
                app.check_streamer_online(i).await;
                let k = done.fetch_add(1, Ordering::Relaxed) + 1;
                *app.loading.lock() = format!("Checking points and live status… {k}/{n}");
            }
        })
        .await;

    *app.loading.lock() = "Starting watchers and live connections…".into();

    // ---- background workers
    let mut handles = vec![];
    let any = |f: fn(&Streamer) -> bool| app.streamers.lock().iter().any(f);
    if any(|s| s.settings.claim_drops) {
        handles.push(tokio::spawn(app.clone().sync_campaigns()));
    }
    handles.push(tokio::spawn(app.clone().minute_watcher()));

    let mut topics = vec![Topic::user("community-points-user-v1", &app.user_id)];
    if any(|s| s.settings.make_predictions) {
        topics.push(Topic::user("predictions-user-v1", &app.user_id));
    }
    for s in app.streamers.lock().iter().filter(|s| !s.hidden) {
        topics.push(Topic::channel("video-playback-by-id", &s.channel_id));
        if s.settings.follow_raid {
            topics.push(Topic::channel("raid", &s.channel_id));
        }
        if s.settings.make_predictions {
            topics.push(Topic::channel("predictions-channel-v1", &s.channel_id));
        }
        if s.settings.claim_moments {
            topics.push(Topic::channel("community-moments-channel-v1", &s.channel_id));
        }
        if s.settings.community_goals {
            topics.push(Topic::channel("community-points-channel-v1", &s.channel_id));
        }
    }
    handles.extend(pubsub::start(app.clone(), topics));
    handles.push(tokio::spawn(refresh_loop(app.clone())));
    app.tasks.lock().extend(handles);

    *app.loading.lock() = String::new();
    *app.phase.lock() = Phase::Running;
    app.notifier.event(Event::Other, format!("▶ Connected: mining {n} channels"));
    Ok(())
}

/// Every 30 minutes: refresh balances of live channels and last-stream dates.
async fn refresh_loop(app: Arc<App>) {
    let mut last = Instant::now();
    while app.is_running() {
        app.nap(30.0).await;
        if last.elapsed() >= Duration::from_secs(30 * 60) {
            last = Instant::now();
            let online: Vec<usize> =
                app.streamers.lock().iter().enumerate().filter(|(_, s)| s.is_online).map(|(i, _)| i).collect();
            for i in online {
                app.load_channel_points_context(i).await;
            }
            app.refresh_last_broadcasts().await;
        }
    }
}
