//! Web GUI: live channel overview, enable/disable + pin controls, and a
//! per-channel statistics view. Also hosts the analytics routes if enabled.

use crate::app::App;
use crate::models::now;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Json};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub async fn serve(app: Arc<App>, host: String, port: u16, hosts: Vec<String>, extra: Option<Router>) {
    let analytics_on = extra.is_some();
    let mut router = Router::new()
        .route("/", get(move || async move { Html(INDEX_HTML.replace("{{analytics}}", &analytics_on.to_string())) }))
        .route(
            "/analytics",
            get(move || async move { Html(INDEX_HTML.replace("{{analytics}}", &analytics_on.to_string())) }),
        )
        .route(
            "/activity",
            get(move || async move { Html(INDEX_HTML.replace("{{analytics}}", &analytics_on.to_string())) }),
        )
        .route("/api/status", get(status))
        .route("/api/events", get(events))
        .route("/api/control", axum::routing::post(control))
        .route("/api/order", axum::routing::post(order))
        .route("/api/streamer/:name", get(detail).post(update))
        .route("/api/streamer/:name/unfollow", axum::routing::post(unfollow))
        .route("/api/streamer/:name/restore", axum::routing::post(restore))
        .with_state(app);
    if let Some(r) = extra {
        router = router.merge(r);
    }
    let bound = host.clone();
    router =
        router.layer(axum::middleware::from_fn(move |req: axum::extract::Request, next: axum::middleware::Next| {
            let ok = allowed(&bound, &hosts, header(&req, "host"), header(&req, "origin"));
            async move {
                if ok {
                    let mut res = next.run(req).await;
                    // Other sites must not frame the page and steer clicks onto its buttons.
                    res.headers_mut().insert("x-frame-options", axum::http::HeaderValue::from_static("DENY"));
                    res
                } else {
                    (StatusCode::FORBIDDEN, "request from another site or host name refused").into_response()
                }
            }
        }));
    let addr = format!("{host}:{port}");
    if !is_loopback(&host) {
        tracing::warn!("Web GUI has no password and is bound to {host}; anyone who can reach it can change settings.");
    }
    match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => {
            tracing::info!("🌐 Web GUI running on http://{addr}/");
            if let Err(e) = axum::serve(l, router).await {
                tracing::error!("web server error: {e}");
            }
        }
        Err(e) => tracing::error!("Can't bind web GUI to {addr}: {e}"),
    }
}

fn is_loopback(name: &str) -> bool {
    matches!(name, "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

fn header<'a>(req: &'a axum::extract::Request, name: &str) -> Option<&'a str> {
    req.headers().get(name).map(|v| v.to_str().unwrap_or(""))
}

/// The GUI has no password, so refuse what a foreign web page could send: a request whose
/// `Origin` is another site, or a `Host` name that isn't ours (DNS rebinding).
fn allowed(bound: &str, hosts: &[String], host: Option<&str>, origin: Option<&str>) -> bool {
    let host = host.unwrap_or("");
    let name = match host.rsplit_once(':') {
        Some((n, port)) if port.parse::<u16>().is_ok() => n,
        _ => host,
    };
    // A rebinding page needs a DNS name of its own, so a bare IP address is safe on a LAN bind.
    let lan = !is_loopback(bound)
        && (name.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok() || name.eq_ignore_ascii_case(bound));
    if !(is_loopback(name) || lan || hosts.iter().any(|h| h.eq_ignore_ascii_case(name))) {
        return false;
    }
    origin.is_none_or(|o| o.split_once("://").is_some_and(|(_, a)| a.eq_ignore_ascii_case(host)))
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn refuses_other_sites_and_rebinding() {
        let none: [String; 0] = [];
        let ok = |bound: &str, host, origin| allowed(bound, &none, Some(host), origin);
        let me = "127.0.0.1:5000";
        assert!(ok("127.0.0.1", me, None));
        assert!(ok("127.0.0.1", me, Some("http://127.0.0.1:5000")));
        assert!(ok("127.0.0.1", "[::1]:5000", None));
        assert!(!ok("127.0.0.1", me, Some("https://evil.example")));
        assert!(!ok("127.0.0.1", me, Some("null")));
        assert!(!ok("127.0.0.1", "evil.example:5000", None));
        assert!(!ok("127.0.0.1", "192.168.1.5:5000", None));
        assert!(ok("0.0.0.0", "192.168.1.5:5000", Some("http://192.168.1.5:5000")));
        assert!(ok("0.0.0.0", "[fe80::1]:5000", None));
        assert!(!ok("0.0.0.0", "192.168.1.5:5000", Some("https://evil.example")));
        assert!(!ok("0.0.0.0", "evil.example:5000", Some("http://evil.example:5000")));
        let proxy = ["miner.example".to_string()];
        assert!(allowed("127.0.0.1", &proxy, Some("miner.example"), Some("https://miner.example")));
    }
}

fn summary(st: &crate::models::Streamer) -> Value {
    json!({
        "name": st.username,
        "enabled": st.enabled,
        "pinned": st.pinned,
        "hidden": st.hidden,
        "rank": st.rank,
        "online": st.is_online,
        "watching": st.watching,
        "points": st.channel_points,
        "gained": st.channel_points - st.starting_points,
        "session_watch_secs": st.session_watch_secs.round(),
        "total_watch_secs": st.total_watch_secs.round(),
        "game": st.stream.game.as_ref().map(|g| g.display_name.clone()),
        "title": if st.is_online { Some(st.stream.title.clone()) } else { None },
        "viewers": st.stream.viewers_count,
        "streak_missing": st.stream.watch_streak_missing,
        "last_broadcast": st.last_broadcast_at.map(|t| t.timestamp()),
        "last_broadcast_title": st.last_broadcast_title,
        "last_broadcast_game": st.last_broadcast_game,
        "multiplier": st.total_multiplier(),
        "drops": st.drops_condition(),
    })
}

async fn status(State(app): State<Arc<App>>) -> Json<Value> {
    let s = app.streamers.lock();
    let mut sorted: Vec<&crate::models::Streamer> = s.iter().collect();
    sorted.sort_by_key(|x| x.rank);
    let list: Vec<Value> = sorted.into_iter().map(summary).collect();
    Json(json!({
        "username": app.username,
        "version": env!("CARGO_PKG_VERSION"),
        "streamers": list,
        "watching": s.iter().filter(|x| x.watching).map(|x| x.username.clone()).collect::<Vec<_>>(),
        "priority": app.cfg.priority,
        "server_time": now(),
        "loading": app.loading.lock().clone(),
        "phase": crate::session::phase(&app).name(),
    }))
}

async fn detail(State(app): State<Arc<App>>, Path(name): Path<String>) -> impl IntoResponse {
    let preds: Vec<Value> = app
        .predictions
        .lock()
        .values()
        .filter(|p| p.streamer_name == name)
        .map(|p| {
            json!({
                "title": p.title,
                "status": p.status,
                "placed": p.bet.decision.as_ref().map(|d| d.amount),
                "choice": p.bet.decision.as_ref().and_then(|d| p.bet.outcomes.get(d.choice).map(|o| o.title.clone())),
                "result": p.result.as_ref().map(|r| r.text.clone()),
                "gained": p.result.as_ref().map(|r| r.gained),
                "created_at": p.created_at.to_rfc3339(),
            })
        })
        .collect();
    let s = app.streamers.lock();
    let Some(st) = s.iter().find(|x| x.username == name) else {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown streamer"})));
    };
    let mut v = summary(st);
    v["channel_id"] = json!(st.channel_id);
    v["starting_points"] = json!(st.starting_points);
    v["online_since"] = json!(if st.is_online && st.online_at > 0.0 { Some(st.online_at) } else { None });
    v["minutes_watched_stream"] = json!(st.stream.minute_watched);
    v["tags"] = json!(st.stream.tags);
    v["history"] = Value::Array(
        st.history.iter().map(|(k, h)| json!({"reason": k, "count": h.counter, "amount": h.amount})).collect(),
    );
    v["lifetime_earned"] = json!(st.lifetime_earned);
    v["campaigns"] = Value::Array(
        st.stream
            .campaigns
            .iter()
            .map(|c| {
                json!({
                    "name": c.name,
                    "drops": c.drops.iter().map(|d| json!({
                        "name": d.name, "benefit": d.benefit,
                        "percent": d.progress.percentage_progress,
                        "current": d.progress.current_minutes_watched,
                        "required": d.progress.minutes_required,
                    })).collect::<Vec<_>>()
                })
            })
            .collect(),
    );
    v["settings"] = json!({
        "make_predictions": st.settings.make_predictions,
        "strategy": st.settings.bet.strategy.to_string(),
        "chat": format!("{:?}", st.settings.chat).to_uppercase(),
        "claim_drops": st.settings.claim_drops,
        "watch_streak": st.settings.watch_streak,
        "follow_raid": st.settings.follow_raid,
    });
    v["predictions"] = Value::Array(preds);
    (StatusCode::OK, Json(v))
}

#[derive(Deserialize)]
struct EventsQ {
    limit: Option<usize>,
}

async fn events(State(app): State<Arc<App>>, axum::extract::Query(q): axum::extract::Query<EventsQ>) -> Json<Value> {
    let list = app.notifier.recent(q.limit.unwrap_or(1000).min(1000));
    Json(Value::Array(list.into_iter().map(|(t, m)| json!({"t": t, "msg": m})).collect()))
}

#[derive(Deserialize)]
struct Control {
    action: String,
}

/// ▶ play / ⏹ stop / 🔄 restart the Twitch session. Returns immediately; poll /api/status for `phase`.
async fn control(State(app): State<Arc<App>>, Json(c): Json<Control>) -> impl IntoResponse {
    let a = app.clone();
    match c.action.as_str() {
        "play" => {
            tokio::spawn(async move { crate::session::play(&a).await });
        }
        "stop" => {
            tokio::spawn(async move { crate::session::stop(&a).await });
        }
        "restart" => {
            tokio::spawn(async move { crate::session::restart(&a).await });
        }
        _ => return (StatusCode::BAD_REQUEST, Json(json!({"error": "action must be play, stop or restart"}))),
    }
    (StatusCode::OK, Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct Order {
    names: Vec<String>,
}

async fn order(State(app): State<Arc<App>>, Json(o): Json<Order>) -> Json<Value> {
    app.set_order(&o.names);
    Json(json!({"ok": true}))
}

#[derive(Deserialize)]
struct Update {
    enabled: Option<bool>,
    pinned: Option<bool>,
}

async fn update(State(app): State<Arc<App>>, Path(name): Path<String>, Json(u): Json<Update>) -> impl IntoResponse {
    if app.set_controls(&name, u.enabled, u.pinned) {
        (StatusCode::OK, Json(json!({"ok": true})))
    } else {
        (StatusCode::NOT_FOUND, Json(json!({"error": "unknown streamer"})))
    }
}

async fn unfollow(State(app): State<Arc<App>>, Path(name): Path<String>) -> impl IntoResponse {
    follow_reply(app.unfollow(&name).await)
}

async fn restore(State(app): State<Arc<App>>, Path(name): Path<String>) -> impl IntoResponse {
    follow_reply(app.restore(&name).await)
}

fn follow_reply((known, r): (bool, Result<(), String>)) -> (StatusCode, Json<Value>) {
    if !known {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "unknown streamer"})));
    }
    match r {
        Ok(()) => (StatusCode::OK, Json(json!({"ok": true, "twitch_ok": true}))),
        Err(e) => (StatusCode::OK, Json(json!({"ok": true, "twitch_ok": false, "error": e}))),
    }
}

const INDEX_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Points Miner</title>
<style>
:root{--bg:#f4f4f6;--panel:#fff;--fg:#18181b;--muted:#6b6b76;--line:#e3e3e8;--accent:#7c3aed;--live:#e5484d;--ok:#16a34a;--chip:#efeff3}
@media (prefers-color-scheme:dark){:root{--bg:#0d0d10;--panel:#17171b;--fg:#ececf1;--muted:#9a9aa6;--line:#2a2a31;--chip:#24242b}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--fg);font:14px/1.45 ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif}
header{position:sticky;top:0;z-index:2;background:var(--bg);border-bottom:1px solid var(--line);padding:14px 20px;display:flex;flex-wrap:wrap;gap:12px 24px;align-items:center}
h1{font-size:15px;margin:0;font-weight:650;letter-spacing:.01em}h1 small{color:var(--muted);font-weight:400}
.slots{display:flex;gap:8px;align-items:center;color:var(--muted);font-size:13px}
.slot{padding:3px 10px;border-radius:99px;background:var(--chip);color:var(--fg);font-weight:550}
.slot.empty{color:var(--muted);font-weight:400}
.spacer{flex:1}
.filters{display:flex;gap:6px}
.filters button,.btn{font:inherit;font-size:13px;border:1px solid var(--line);background:var(--panel);color:var(--fg);padding:5px 11px;border-radius:7px;cursor:pointer}
.filters button.on{background:var(--fg);color:var(--bg);border-color:var(--fg)}
a.btn{text-decoration:none}
main{padding:16px 20px;max-width:1200px;margin:0 auto}
.note{color:var(--muted);font-size:13px;margin:0 0 12px}
table{width:100%;border-collapse:collapse;background:var(--panel);border:1px solid var(--line);border-radius:12px;overflow:hidden}
th,td{padding:10px 12px;text-align:left;border-bottom:1px solid var(--line);white-space:nowrap}
th{font-size:12px;font-weight:550;color:var(--muted);text-transform:uppercase;letter-spacing:.04em}
tbody tr{cursor:pointer}tbody tr:hover{background:color-mix(in srgb,var(--accent) 6%,transparent)}
tbody tr.off{opacity:.45}
nav.tabs{display:flex;gap:4px}
nav.tabs a{color:var(--muted);text-decoration:none;padding:6px 11px;border-radius:7px;font-weight:550;font-size:13px}
nav.tabs a:hover{color:var(--fg);background:var(--chip)}nav.tabs a.on{color:var(--fg);background:var(--chip)}
.ptitle{display:flex;align-items:center;gap:12px;flex-wrap:wrap;margin:4px 0 14px;position:relative}
.ptitle h2{margin:0;font-size:22px;font-weight:700;letter-spacing:-.01em}
.info{border:1px solid var(--line);background:var(--panel);color:var(--muted);width:24px;height:24px;border-radius:50%;cursor:pointer;font:600 13px/1 Georgia,serif;display:inline-grid;place-items:center;padding:0}
.info:hover,.info.on{color:var(--accent);border-color:var(--accent)}
.pop{position:absolute;top:34px;left:0;z-index:5;max-width:520px;background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:12px 14px;box-shadow:0 8px 30px #0003;font-size:13px;line-height:1.55;display:none}
.pop.on{display:block}.pop p{margin:0 0 8px}.pop p:last-child{margin:0}
.ctl{display:flex;gap:4px;padding:3px;border:1px solid var(--line);border-radius:9px;background:var(--panel)}
.ctl button{border:0;background:none;color:var(--fg);width:34px;height:28px;border-radius:6px;cursor:pointer;font-size:14px;display:grid;place-items:center}
.ctl button:hover:not(:disabled){background:var(--chip)}
.ctl button:disabled{opacity:.28;cursor:default}
.ctl #bplay:not(:disabled){background:var(--ok);color:#fff}
.ctl #bstop:not(:disabled):hover{background:color-mix(in srgb,var(--live) 15%,transparent);color:var(--live)}
.state{font-size:12px;font-weight:600;display:flex;align-items:center;gap:6px;color:var(--muted);max-width:340px}.state span{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.state i{flex:none}
.state i{width:8px;height:8px;border-radius:50%;background:var(--muted);display:inline-block}
.state.running{color:var(--ok)}.state.running i{background:var(--ok)}
.state.starting,.state.stopping{color:#d97706}.state.starting i,.state.stopping i{background:#d97706;animation:pulse 1s infinite}
@keyframes pulse{50%{opacity:.3}}
.banner{background:var(--panel);border:1px solid var(--line);border-radius:8px;padding:10px 12px;margin-bottom:12px;font-size:13px}
.banner.stopped{border-color:color-mix(in srgb,var(--live) 40%,var(--line))}
.evfull{height:calc(100vh - 170px);min-height:300px;overflow:auto}
#evq{font:inherit;font-size:13px;padding:6px 10px;border:1px solid var(--line);border-radius:7px;background:var(--panel);color:var(--fg);width:220px}
#evcount{color:var(--muted);font-size:12px}
.actl{display:flex;gap:8px;flex-wrap:wrap}.actl input,.actl select{font:inherit;font-size:13px;padding:5px 8px;border:1px solid var(--line);border-radius:7px;background:var(--panel);color:var(--fg);color-scheme:light dark}
.agrid{display:grid;grid-template-columns:240px 1fr;gap:16px}
@media (max-width:760px){.agrid{grid-template-columns:1fr}}
#alist{padding:0;overflow:auto;max-height:calc(100vh - 170px)}
#alist button{display:flex;justify-content:space-between;width:100%;border:0;border-bottom:1px solid var(--line);background:none;color:var(--fg);padding:10px 12px;cursor:pointer;font:inherit;text-align:left}
#alist button:hover{background:color-mix(in srgb,var(--accent) 8%,transparent)}#alist button.on{box-shadow:inset 3px 0 var(--accent)}
#alist small{color:var(--muted)}#achart{padding:10px;min-height:440px}
.ev{display:flex;gap:12px;padding:7px 0;border-bottom:1px solid var(--line);font-size:13px}.ev:last-child{border:0}
.ev time{color:var(--muted);font-variant-numeric:tabular-nums;white-space:nowrap;min-width:92px}
#clock{color:var(--muted);font-size:12px;font-variant-numeric:tabular-nums}
.unf{border:0;background:none;color:var(--muted);cursor:pointer;font-size:14px;padding:2px 6px;border-radius:5px}.unf:hover{color:var(--live);background:color-mix(in srgb,var(--live) 12%,transparent)}
tbody tr.drag{opacity:.3}tbody tr.over{box-shadow:inset 0 2px var(--accent)}
.handle{cursor:grab;color:var(--muted);user-select:none;font-size:15px;padding-right:4px}
.mv{border:0;background:none;color:var(--muted);cursor:pointer;padding:0 2px;font-size:11px}.mv:hover{color:var(--accent)}
.rk{font-variant-numeric:tabular-nums;color:var(--muted);font-size:12px;min-width:18px;display:inline-block}
td.num{text-align:right;font-variant-numeric:tabular-nums}th.num{text-align:right}
.name{font-weight:600}.sub{color:var(--muted);font-size:12px;max-width:280px;overflow:hidden;text-overflow:ellipsis}
.dot{display:inline-block;width:8px;height:8px;border-radius:50%;background:var(--line);margin-right:8px;vertical-align:middle}
.dot.live{background:var(--live);box-shadow:0 0 0 3px color-mix(in srgb,var(--live) 25%,transparent)}
.badge{display:inline-block;font-size:11px;font-weight:650;padding:2px 7px;border-radius:5px;margin-left:6px;vertical-align:middle}
.badge.w{background:color-mix(in srgb,var(--ok) 18%,transparent);color:var(--ok)}
.badge.d{background:color-mix(in srgb,var(--accent) 18%,transparent);color:var(--accent)}
.pos{color:var(--ok)}.neg{color:var(--live)}
input[type=checkbox]{width:17px;height:17px;accent-color:var(--accent);cursor:pointer}
.pin{border:0;background:none;cursor:pointer;font-size:16px;opacity:.3;padding:2px 4px;filter:grayscale(1)}
.pin.on{opacity:1;filter:none}
.wrap{overflow-x:auto;border-radius:12px}
/* drawer */
#shade{position:fixed;inset:0;background:#0006;opacity:0;pointer-events:none;transition:opacity .15s;z-index:3}
#shade.open{opacity:1;pointer-events:auto}
#drawer{position:fixed;top:0;right:0;bottom:0;width:min(560px,100vw);background:var(--bg);border-left:1px solid var(--line);transform:translateX(100%);transition:transform .2s;z-index:4;overflow-y:auto;padding:20px}
#drawer.open{transform:none}
.dh{display:flex;align-items:center;gap:10px;margin-bottom:4px}.dh h2{margin:0;font-size:20px}
.close{margin-left:auto}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:10px;margin:16px 0}
.stat{background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:10px 12px}
.stat b{display:block;font-size:20px;font-variant-numeric:tabular-nums;font-weight:650}
.stat>span{color:var(--muted);font-size:12px}
h3{font-size:13px;text-transform:uppercase;letter-spacing:.05em;color:var(--muted);margin:22px 0 8px;font-weight:600}
.card{background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:4px 12px}
.row{display:flex;justify-content:space-between;gap:12px;padding:8px 0;border-bottom:1px solid var(--line)}.row:last-child{border:0}
.row span:last-child{font-variant-numeric:tabular-nums}
.bar{height:6px;background:var(--chip);border-radius:3px;overflow:hidden;margin-top:5px}.bar i{display:block;height:100%;background:var(--accent)}
.controls{display:flex;gap:16px;align-items:center;margin-top:10px;flex-wrap:wrap}
.controls label{display:flex;gap:7px;align-items:center;cursor:pointer}
svg.chart{width:100%;height:160px;display:block}
.empty{color:var(--muted);padding:10px 0}
@media (max-width:700px){.hide-sm{display:none}}
</style>
</head>
<body>
<header>
  <h1>Points Miner <small id="user"></small></h1>
  <nav class="tabs"><a href="./" data-v="channels">Channels</a><a href="activity" data-v="activity">Activity</a><a id="alink" href="analytics" data-v="analytics" style="display:none">Analytics</a></nav>
  <div class="spacer"></div>
  <span id="state" class="state"><i></i><span></span></span>
  <div class="ctl">
    <button id="bplay" data-c="play" title="Play: connect to Twitch and start mining" disabled>▶</button>
    <button id="bstop" data-c="stop" title="Stop: close every Twitch connection (the program keeps running)" disabled>■</button>
    <button id="brestart" data-c="restart" title="Restart: recycle all Twitch connections" disabled>⟳</button>
  </div>
  <span id="clock"></span>
</header>
<main>
 <section id="v-channels">
  <div class="ptitle">
    <h2>Channels</h2>
    <button class="info" id="infobtn" title="How this works" aria-label="How this works">i</button>
    <div class="pop" id="infopop">
      <p><b>Twitch credits only 2 channels at once.</b> Higher channels in this list win the two watch slots.</p>
      <p><b>Order:</b> drag the ⠿ handle, or use ⤒ (to top, under pinned) and ▲▼.</p>
      <p><b>📌 Pin</b> always gives a channel a slot first. <b>Uncheck</b> to stop earning on a channel. <b>✕</b> unfollows and removes it (see the Removed tab).</p>
      <p>Slot rules: pinned → <code id="prio"></code>. Changes save automatically.</p>
    </div>
    <div class="slots">Watch credit <span id="slots"></span></div>
    <div class="spacer"></div>
    <div class="filters" id="filters">
      <button data-f="all" class="on">All</button><button data-f="live">Live</button><button data-f="off">Disabled</button><button data-f="removed">Removed</button>
    </div>
  </div>
  <div id="loading" class="banner" style="display:none"></div>
  <div class="wrap"><table>
    <thead><tr><th>#</th><th>On</th><th>Pin</th><th>Channel</th><th class="num">Points</th><th class="num">Session</th><th class="num hide-sm">Watched</th><th class="hide-sm">Playing</th><th></th></tr></thead>
    <tbody id="rows"></tbody>
  </table></div>
 </section>
 <section id="v-analytics" hidden>
  <div class="ptitle"><h2>Analytics</h2>
    <div class="spacer"></div>
    <div class="actl"><input type="date" id="astart"><input type="date" id="aend">
    <select id="asort"><option value="name">Sort: name</option><option value="points">Sort: points</option><option value="last_activity">Sort: last activity</option></select></div>
  </div>
  <div class="agrid"><nav id="alist" class="card"></nav><section class="card" id="achart"><div class="empty">Loading…</div></section></div>
 </section>
 <section id="v-activity" hidden>
  <div class="ptitle"><h2>Recent activity</h2><input id="evq" type="search" placeholder="Filter events…"><span id="evcount"></span></div>
  <div class="card evfull" id="events"><div class="empty">Nothing yet.</div></div>
 </section>
</main>
<div id="shade"></div>
<aside id="drawer"></aside>
<script>
const ANALYTICS={{analytics}};
let data=null,filter='all',openName=null;
if(ANALYTICS)document.getElementById('alink').style.display='';
const $=s=>document.querySelector(s);
const dt24=ms=>new Date(ms).toLocaleString(undefined,{year:'numeric',month:'short',day:'numeric',hour:'2-digit',minute:'2-digit',second:'2-digit',hourCycle:'h23'});
const n=v=>v==null?'–':Number(v).toLocaleString();
const c=v=>v==null?'–':Intl.NumberFormat(undefined,{notation:'compact',maximumFractionDigits:1}).format(v);
const dur=s=>{s=Math.round(s||0);const h=Math.floor(s/3600),m=Math.floor(s%3600/60);return h?`${h}h ${m}m`:`${m}m`};
const esc=s=>String(s??'').replace(/[&<>"]/g,ch=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[ch]));
const ago=t=>{const d=Date.now()/1e3-t;if(d<3600)return Math.max(1,Math.round(d/60))+'m ago';if(d<86400)return Math.round(d/3600)+'h ago';const days=Math.round(d/86400);if(days<45)return days+(days===1?' day ago':' days ago');const mo=Math.round(days/30);if(mo<18)return mo+' months ago';return Math.round(days/365)+' years ago'};
const lastTip=s=>`${dt24(s.last_broadcast*1000)}${s.last_broadcast_game?' · '+s.last_broadcast_game:''}${s.last_broadcast_title?' · '+s.last_broadcast_title:''}`;
const signed=v=>`<span class="${v>0?'pos':v<0?'neg':''}">${v>0?'+':''}${n(v)}</span>`;

async function post(name,body){await fetch('api/streamer/'+encodeURIComponent(name),{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)});await load();if(openName===name)openDetail(name)}

async function load(){
  try{data=await (await fetch('api/status')).json()}catch(e){return}
  $('#user').textContent='· '+data.username+' · v'+data.version;
  const tf=t=>new Date(t*1000).toLocaleTimeString(undefined,{hour:'2-digit',minute:'2-digit',second:'2-digit',hourCycle:'h23'});
  $('#clock').textContent='Updated '+tf(data.server_time)+' '+Intl.DateTimeFormat().resolvedOptions().timeZone.replace('_',' ');
  renderPhase(data.phase,data.loading);
  const lb=$('#loading');
  if(data.phase==='stopped'){lb.style.display='';lb.className='banner stopped';lb.textContent='■ The miner is stopped: no connections to Twitch. Press ▶ to connect.'}
  else if(data.loading){lb.style.display='';lb.className='banner';lb.textContent='⏳ '+data.loading}
  else lb.style.display='none';$('#prio').textContent=data.priority.join(' → ');
  const w=data.watching;$('#slots').innerHTML=[0,1].map(i=>w[i]?`<span class="slot">${esc(w[i])}</span>`:'<span class="slot empty">idle</span>').join('');
  let list=data.streamers;
  if(filter==='live')list=list.filter(s=>s.online);if(filter==='off')list=list.filter(s=>!s.enabled&&!s.hidden);
  list=filter==='removed'?list.filter(s=>s.hidden):list.filter(s=>!s.hidden);
  if(dragging)return; // don't re-render mid-drag
  const ordered=filter==='all';
  $('#rows').innerHTML=list.map((s,i)=>`<tr class="${s.enabled?'':'off'}" data-n="${esc(s.name)}" draggable="${ordered}">
   <td style="white-space:nowrap">${ordered?`<span class="handle" title="Drag to reorder">⠿</span>`:''}<span class="rk">${s.rank>1e6?'…':(ordered?i+1:s.rank+1)}</span>${ordered?`<button class="mv" data-act="top" title="Move to top (under pinned)">⤒</button><button class="mv" data-act="up" title="Move up">▲</button><button class="mv" data-act="down" title="Move down">▼</button>`:''}</td>
   <td><input type="checkbox" data-act="en" ${s.enabled?'checked':''} title="Watch this channel"></td>
   <td><button class="pin ${s.pinned?'on':''}" data-act="pin" title="Always give this channel a watch slot" ${s.enabled?'':'disabled'}>📌</button></td>
   <td><span class="dot ${s.online?'live':''}"></span><span class="name">${esc(s.name)}</span>${s.watching?'<span class="badge w">WATCHING</span>':''}${s.drops?'<span class="badge d">DROPS</span>':''}
     <div class="sub" ${!s.online&&s.last_broadcast?`title="${esc(lastTip(s))}"`:''}>${s.online?esc(s.title||''):'offline'+(s.last_broadcast?' · last stream '+ago(s.last_broadcast):' · no recent streams')}</div></td>
   <td class="num">${n(s.points)}</td><td class="num">${signed(s.gained)}</td>
   <td class="num hide-sm">${dur(s.session_watch_secs)}</td><td class="hide-sm sub">${esc(s.game||'')}</td>
   <td>${s.hidden?`<button class="btn" data-act="restore" title="Bring back (and re-follow)">Restore</button>`:`<button class="unf" data-act="unf" title="Unfollow on Twitch and remove">✕</button>`}</td></tr>`).join('')||'<tr><td colspan="9" class="empty">No channels</td></tr>';
}

$('#rows').addEventListener('click',e=>{
  const tr=e.target.closest('tr[data-n]');if(!tr)return;const name=tr.dataset.n,act=e.target.dataset.act;
  const s=data.streamers.find(x=>x.name===name);
  if(act==='en'){post(name,{enabled:e.target.checked});return}
  if(act==='unf'){doUnfollow(name);return}
  if(act==='restore'){doRestore(name);return}
  if(act==='top'){const vis=data.streamers.filter(x=>!x.hidden);const names=vis.map(x=>x.name).filter(x=>x!==name);const pinned=vis.filter(x=>x.pinned&&x.name!==name).map(x=>x.name);const rest=names.filter(x=>!pinned.includes(x));saveOrder([...pinned,name,...rest]);return}
  if(act==='up'||act==='down'){const names=data.streamers.filter(x=>!x.hidden).map(x=>x.name),i=names.indexOf(name),j=act==='up'?i-1:i+1;if(j<0||j>=names.length)return;[names[i],names[j]]=[names[j],names[i]];saveOrder(names);return}
  if(e.target.classList.contains('handle'))return;
  if(act==='pin'){post(name,{pinned:!s.pinned});return}
  openDetail(name);
});
let dragging=null;
async function doUnfollow(name){
  if(!confirm(`Unfollow ${name} on Twitch and remove it from the miner?\n(You can bring it back from the "Removed" tab.)`))return;
  const r=await (await fetch(`api/streamer/${encodeURIComponent(name)}/unfollow`,{method:'POST'})).json();
  if(r.twitch_ok===false)alert(`${name} was removed from the miner, but Twitch didn't accept the unfollow (${r.error}).\nYou can unfollow it on twitch.tv/${name}.`);
  if(openName===name)closeDrawer();await load();
}
async function doRestore(name){
  const r=await (await fetch(`api/streamer/${encodeURIComponent(name)}/restore`,{method:'POST'})).json();
  if(r.twitch_ok===false)alert(`${name} is back in the miner, but Twitch didn't accept the re-follow (${r.error}).\nYou can follow it again on twitch.tv/${name}.`);
  await load();
}
async function saveOrder(names){await fetch('api/order',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({names})});await load()}
const tb=$('#rows');
tb.addEventListener('dragstart',e=>{const tr=e.target.closest('tr[data-n]');if(!tr)return;dragging=tr;tr.classList.add('drag');e.dataTransfer.effectAllowed='move';e.dataTransfer.setData('text/plain',tr.dataset.n)});
tb.addEventListener('dragover',e=>{if(!dragging)return;e.preventDefault();const tr=e.target.closest('tr[data-n]');tb.querySelectorAll('.over').forEach(x=>x.classList.remove('over'));if(tr&&tr!==dragging)tr.classList.add('over')});
tb.addEventListener('drop',e=>{e.preventDefault();const tr=e.target.closest('tr[data-n]');if(dragging&&tr&&tr!==dragging)tb.insertBefore(dragging,tr)});
tb.addEventListener('dragend',()=>{if(!dragging)return;dragging.classList.remove('drag');tb.querySelectorAll('.over').forEach(x=>x.classList.remove('over'));const names=[...tb.querySelectorAll('tr[data-n]')].map(r=>r.dataset.n);dragging=null;saveOrder(names)});
$('#filters').addEventListener('click',e=>{if(!e.target.dataset.f)return;filter=e.target.dataset.f;document.querySelectorAll('#filters button').forEach(b=>b.classList.toggle('on',b===e.target));load()});
// ---- views
const PATH=location.pathname.replace(/\/+$/,'');
const VIEW=PATH.endsWith('/activity')?'activity':PATH.endsWith('/analytics')?'analytics':'channels';
document.querySelectorAll('nav.tabs a').forEach(a=>a.classList.toggle('on',a.dataset.v===VIEW));
for(const v of ['channels','activity','analytics'])$('#v-'+v).hidden=VIEW!==v;
document.title={channels:'Channels',activity:'Recent activity',analytics:'Analytics'}[VIEW]+' · Points Miner';
// ---- analytics view
let acur=null,achart=null,arows=[];
const iso=o=>new Date(Date.now()-o*864e5).toLocaleDateString('en-CA'); // local yyyy-mm-dd
function loadApex(){return window.ApexCharts?Promise.resolve():new Promise((ok,bad)=>{const s=document.createElement('script');s.src='https://cdnjs.cloudflare.com/ajax/libs/apexcharts/3.45.1/apexcharts.min.js';s.integrity='sha512-mDe5mwqn4f61Fafj3rll7+89g6qu7/1fURxsWbbEkTmOuMebO9jf1C3Esw95oDfBLUycDza2uxAiPa4gdw/hfg==';s.crossOrigin='anonymous';s.onload=ok;s.onerror=bad;document.head.appendChild(s)})}
async function aList(){try{arows=await (await fetch('streamers')).json()}catch(e){arows=[]}aDraw();if(!acur&&arows.length)aSelect(arows[0].name);if(!arows.length)$('#achart').innerHTML='<div class="empty">No analytics data yet. Points history appears here as channels earn points.</div>'}
function aDraw(){const k=$('#asort').value;const r=[...arows].sort((a,b)=>k==='name'?a.name.localeCompare(b.name):(b[k]||0)-(a[k]||0));
  $('#alist').innerHTML=r.map(s=>`<button class="${s.name===acur?'on':''}" data-n="${esc(s.name)}"><span>${esc(s.name)}</span><small>${c(s.points)}</small></button>`).join('')}
$('#alist').addEventListener('click',e=>{const b=e.target.closest('button[data-n]');if(b)aSelect(b.dataset.n)});
async function aSelect(name){acur=name;aDraw();
  const q=new URLSearchParams({startDate:$('#astart').value,endDate:$('#aend').value});
  const j=await (await fetch(`json/${encodeURIComponent(name)}?${q}`)).json();
  // Fall back to the built-in chart if the chart library can't be downloaded.
  try{await loadApex()}catch(e){if(achart){achart.destroy();achart=null}$('#achart').innerHTML=`<div style="font-weight:650;margin:4px 2px 8px">${esc(name)}</div>`+chart(j.series).replace('height:160px','height:380px').replace('class="chart"','class="chart" style="height:380px"');return}
  const dark=matchMedia('(prefers-color-scheme: dark)').matches;
  const lo=new Date($('#astart').value+'T00:00').getTime(),hi=new Date($('#aend').value+'T23:59:59').getTime();
  const o={chart:{type:'area',height:440,background:'transparent',toolbar:{show:true},animations:{enabled:false},fontFamily:'inherit'},theme:{mode:dark?'dark':'light'},
    colors:['#7c3aed'],dataLabels:{enabled:false},markers:{size:j.series.length<3?5:0},stroke:{curve:'stepline',width:2},fill:{type:'gradient',gradient:{opacityFrom:.35,opacityTo:.02}},
    series:[{name:'Points',data:j.series.map(p=>({x:p.x,y:p.y,z:p.z}))}],xaxis:{type:'datetime',min:lo,max:hi,labels:{datetimeUTC:false,datetimeFormatter:{hour:'HH:mm',minute:'HH:mm:ss'}}},
    yaxis:{labels:{formatter:c}},grid:{borderColor:dark?'#2a2a31':'#e3e3e8'},
    tooltip:{x:{format:'dd MMM HH:mm'},custom:({dataPointIndex:i,w})=>{const p=w.config.series[0].data[i];return `<div style="padding:6px 8px"><b>${p.y.toLocaleString()}</b><br>${esc(p.z||'')}</div>`}},
    annotations:{xaxis:j.annotations},title:{text:name,style:{color:dark?'#ececf1':'#18181b',fontWeight:650}},
    noData:{text:'No points recorded in this date range'}};
  if(achart)achart.destroy();$('#achart').innerHTML='';achart=new ApexCharts($('#achart'),o);achart.render()}
if(VIEW==='analytics'){
  if(!ANALYTICS)$('#achart').innerHTML='<div class="empty">Analytics is off. Set <code>enable_analytics = true</code> in config.toml and restart the program.</div>';
  else{$('#astart').value=iso(7);$('#aend').value=iso(0);
    $('#astart').onchange=$('#aend').onchange=()=>acur&&aSelect(acur);$('#asort').onchange=aDraw;aList();
    setInterval(()=>{$('#aend').value=iso(0);aList().then(()=>acur&&aSelect(acur))},5*6e4)}
}
// ---- info popover
$('#infobtn').onclick=e=>{e.stopPropagation();$('#infopop').classList.toggle('on');$('#infobtn').classList.toggle('on')};
document.addEventListener('click',e=>{if(!e.target.closest('#infopop')){$('#infopop').classList.remove('on');$('#infobtn').classList.remove('on')}});
// ---- play / stop / restart
const LABEL={running:'Connected',starting:'Connecting…',stopping:'Stopping…',stopped:'Stopped'};
function renderPhase(p,detail){
  const st=$('#state');st.className='state '+p;
  // While connecting, show the current step (e.g. "Checking points and live status… 182/302").
  const txt=p==='starting'&&detail?detail:(LABEL[p]||p);
  st.querySelector('span').textContent=txt;st.title=txt;
  $('#bplay').disabled=p!=='stopped';
  $('#bstop').disabled=!(p==='running'||p==='starting');
  $('#brestart').disabled=p!=='running';
}
document.querySelector('.ctl').addEventListener('click',async e=>{
  const b=e.target.closest('button[data-c]');if(!b||b.disabled)return;const a=b.dataset.c;
  renderPhase(a==='play'?'starting':'stopping');
  await fetch('api/control',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({action:a})});
  setTimeout(load,400);
});
// ---- activity
let evs=[];
async function loadEvents(){
  try{evs=await (await fetch('api/events?limit=1000')).json()}catch(e){return}
  renderEvents();
}
function renderEvents(){
  const q=$('#evq').value.trim().toLowerCase();
  const list=q?evs.filter(e=>e.msg.toLowerCase().includes(q)):evs;
  $('#evcount').textContent=`${list.length} event${list.length===1?'':'s'}`;
  const tf=t=>new Date(t*1000).toLocaleTimeString(undefined,{hour:'2-digit',minute:'2-digit',second:'2-digit',hourCycle:'h23'});
  let last='';
  $('#events').innerHTML=list.length?list.map(e=>{const d=new Date(e.t*1000).toLocaleDateString(undefined,{weekday:'short',month:'short',day:'numeric'});const h=d!==last?`<div class="ev" style="font-weight:650;color:var(--muted)">${d}</div>`:'';last=d;return h+`<div class="ev"><time title="${dt24(e.t*1000)}">${tf(e.t)}</time><span>${esc(e.msg)}</span></div>`}).join(''):'<div class="empty">Nothing yet.</div>';
}
$('#evq').addEventListener('input',renderEvents);
$('#shade').onclick=closeDrawer;document.addEventListener('keydown',e=>e.key==='Escape'&&closeDrawer());
function closeDrawer(){openName=null;$('#drawer').classList.remove('open');$('#shade').classList.remove('open')}

function chart(series){
  if(!series||series.length<2)return '<div class="empty">Not enough history yet.</div>';
  const W=520,H=160,P=4,xs=series.map(p=>p.x),ys=series.map(p=>p.y);
  const x0=Math.min(...xs),x1=Math.max(...xs),y0=Math.min(...ys),y1=Math.max(...ys);
  const X=x=>P+(x-x0)/(x1-x0||1)*(W-2*P),Y=y=>H-P-(y-y0)/(y1-y0||1)*(H-2*P);
  const d=series.map((p,i)=>`${i?'L':'M'}${X(p.x).toFixed(1)},${Y(p.y).toFixed(1)}`).join('');
  return `<svg class="chart" viewBox="0 0 ${W} ${H}" preserveAspectRatio="none"><path d="${d}L${X(x1)},${H}L${X(x0)},${H}Z" fill="var(--accent)" opacity=".12"/><path d="${d}" fill="none" stroke="var(--accent)" stroke-width="2" vector-effect="non-scaling-stroke"/></svg>
   <div class="row" style="border:0;color:var(--muted);font-size:12px"><span>${new Date(x0).toLocaleDateString()}</span><span>${c(y0)} → ${c(y1)}</span><span>${new Date(x1).toLocaleDateString()}</span></div>`;
}

async function openDetail(name){
  openName=name;const r=await fetch('api/streamer/'+encodeURIComponent(name));if(!r.ok)return;const s=await r.json();
  let hist='';
  if(ANALYTICS){try{const from=new Date(Date.now()-30*864e5).toISOString().slice(0,10);const j=await (await fetch(`json/${encodeURIComponent(name)}?startDate=${from}`)).json();hist=chart(j.series)}catch(e){hist='<div class="empty">No analytics data.</div>'}}
  const lifetime=Object.entries(s.lifetime_earned||{}).filter(([,v])=>v);
  const lifeTotal=lifetime.reduce((a,[,v])=>a+v,0);
  const dr=$('#drawer'),keep=dr.classList.contains('open')?dr.scrollTop:0;
  dr.innerHTML=`
   <div class="dh"><span class="dot ${s.online?'live':''}"></span><h2>${esc(s.name)}</h2>${s.watching?'<span class="badge w">WATCHING</span>':''}<button class="btn close" onclick="closeDrawer()">Close</button></div>
   <div class="sub" style="max-width:none">${s.online?`${esc(s.game||'')} · ${n(s.viewers)} viewers · ${esc(s.title||'')}`:'Offline'}</div>
   <div class="controls">
     <label><input type="checkbox" ${s.enabled?'checked':''} onchange="post('${esc(s.name)}',{enabled:this.checked})"> Watch this channel</label>
     <label><input type="checkbox" ${s.pinned?'checked':''} ${s.enabled?'':'disabled'} onchange="post('${esc(s.name)}',{pinned:this.checked})"> Pin (priority slot)</label>
     <a class="btn" href="https://twitch.tv/${encodeURIComponent(s.name)}" target="_blank" rel="noopener">Open on Twitch</a>
     ${s.hidden?`<button class="btn" onclick="doRestore('${esc(s.name)}')">Restore</button>`:`<button class="btn" style="color:var(--live)" onclick="doUnfollow('${esc(s.name)}')">Unfollow</button>`}
   </div>
   <div class="grid">
     <div class="stat"><b>${n(s.points)}</b><span>Channel points</span></div>
     <div class="stat"><b>${signed(s.gained)}</b><span>Gained this session</span></div>
     <div class="stat"><b>${dur(s.session_watch_secs)}</b><span>Watched this session</span></div>
     <div class="stat"><b>${dur(s.total_watch_secs)}</b><span>Watched all-time</span></div>
     <div class="stat"><b>${c(lifeTotal)}</b><span>Earned all-time</span></div>
     <div class="stat"><b>${s.multiplier?('×'+(1+s.multiplier).toFixed(1)):'×1'}</b><span>Points multiplier</span></div>
     <div class="stat"><b>${s.streak_missing?'Pending':'Earned'}</b><span>Watch streak</span></div>
     <div class="stat"><b>${s.online_since?dur(data.server_time-s.online_since):'–'}</b><span>Live for</span></div>
     ${s.online?'':`<div class="stat" title="${s.last_broadcast?esc(lastTip(s)):''}"><b>${s.last_broadcast?ago(s.last_broadcast):'–'}</b><span>Last stream${s.last_broadcast?' · '+new Date(s.last_broadcast*1000).toLocaleDateString():''}</span></div>`}
   </div>
   ${ANALYTICS?`<h3>Points, last 30 days</h3><div class="card">${hist}</div>`:''}
   <h3>Earned this session</h3><div class="card">${s.history.length?s.history.filter(h=>h.count).map(h=>`<div class="row"><span>${esc(h.reason.replaceAll('_',' ').toLowerCase())} <span class="sub">×${h.count}</span></span><span>${signed(h.amount)}</span></div>`).join(''):'<div class="empty">Nothing yet.</div>'}</div>
   <h3>Earned all-time</h3><div class="card">${lifetime.length?lifetime.map(([k,v])=>`<div class="row"><span>${esc(k.replaceAll('_',' ').toLowerCase())}</span><span>${signed(v)}</span></div>`).join(''):'<div class="empty">Nothing yet.</div>'}</div>
   <h3>Drops</h3><div class="card">${s.campaigns.length?s.campaigns.map(cp=>cp.drops.map(d=>`<div class="row" style="display:block"><div style="display:flex;justify-content:space-between"><span>${esc(d.name)} <span class="sub">${esc(cp.name)}</span></span><span>${d.current}/${d.required} min</span></div><div class="bar"><i style="width:${Math.min(100,d.percent)}%"></i></div></div>`).join('')).join(''):'<div class="empty">No active drop campaigns.</div>'}</div>
   <h3>Predictions</h3><div class="card">${s.predictions.length?s.predictions.map(p=>`<div class="row"><span>${esc(p.title)}<div class="sub">${p.choice?'on '+esc(p.choice)+' · ':''}${p.placed?n(p.placed)+' pts':esc(p.status)}</div></span><span>${p.gained!=null?signed(p.gained):esc(p.status)}</span></div>`).join(''):'<div class="empty">No predictions this session.</div>'}</div>
   <h3>Settings</h3><div class="card">${Object.entries(s.settings).map(([k,v])=>`<div class="row"><span>${k.replaceAll('_',' ')}</span><span>${esc(v)}</span></div>`).join('')}</div>`;
  dr.classList.add('open');$('#shade').classList.add('open');dr.scrollTop=keep;
}
load();if(VIEW==='activity')loadEvents();
setInterval(()=>{load();if(VIEW==='activity')loadEvents();if(openName)openDetail(openName)},5000);
</script>
</body></html>"##;
