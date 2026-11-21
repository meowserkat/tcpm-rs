//! Points history persistence (JSON, same format as the Python version so old
//! analytics folders keep working) and a small embedded web dashboard.

use axum::extract::{Path as AxPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json};
use axum::routing::get;
use axum::Router;
use chrono::{NaiveDate, TimeZone, Utc};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub struct Analytics {
    dir: PathBuf,
    lock: Arc<Mutex<()>>,
}

fn title_case(s: &str) -> String {
    s.replace('_', " ")
        .split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Analytics {
    pub fn new(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(Analytics { dir, lock: Arc::new(Mutex::new(())) })
    }

    fn file(&self, streamer: &str) -> PathBuf {
        self.dir.join(format!("{streamer}.json"))
    }

    fn append(&self, streamer: &str, key: &str, item: Value) {
        let _g = self.lock.lock();
        let path = self.file(streamer);
        let mut doc: Value = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({}));
        if !doc[key].is_array() {
            doc[key] = json!([]);
        }
        doc[key].as_array_mut().unwrap().push(item);
        let tmp = path.with_extension("json.temp");
        if std::fs::write(&tmp, serde_json::to_vec(&doc).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    fn now_ms() -> i64 {
        Utc::now().timestamp() * 1000
    }

    pub fn series(&self, streamer: &str, points: i64, event: &str) {
        self.append(streamer, "series", json!({"x": Self::now_ms(), "y": points, "z": title_case(event)}));
    }

    pub fn annotation(&self, streamer: &str, kind: &str, text: &str) {
        let color = match kind.to_uppercase().as_str() {
            "WATCH_STREAK" => "#45c1ff",
            "PREDICTION_MADE" => "#ffe045",
            "WIN" => "#36b535",
            "LOSE" => "#ff4545",
            _ => return,
        };
        self.append(
            streamer,
            "annotations",
            json!({
                "x": Self::now_ms(),
                "borderColor": color,
                "label": {"style": {"color": "#000", "background": color}, "text": text}
            }),
        );
    }

    fn read(&self, streamer: &str) -> Option<Value> {
        let name = streamer.trim_end_matches(".json");
        if name.contains(['/', '\\']) || name.contains("..") {
            return None;
        }
        let _g = self.lock.lock();
        std::fs::read_to_string(self.file(name)).ok().and_then(|t| serde_json::from_str(&t).ok())
    }

    fn list(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter_map(|e| e.file_name().to_str().map(String::from))
                    .filter(|n| n.ends_with(".json"))
                    .map(|n| n.trim_end_matches(".json").to_string())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}

#[derive(Deserialize)]
struct Range {
    #[serde(rename = "startDate")]
    start: Option<String>,
    #[serde(rename = "endDate")]
    end: Option<String>,
}

fn filter(doc: &Value, r: &Range) -> Value {
    let day_ms = |s: &Option<String>, end: bool| -> Option<i64> {
        let d = NaiveDate::parse_from_str(s.as_deref()?, "%Y-%m-%d").ok()?;
        let t = if end { d.and_hms_opt(23, 59, 59)? } else { d.and_hms_opt(0, 0, 0)? };
        Some(Utc.from_utc_datetime(&t).timestamp() * 1000)
    };
    let (lo, hi) = (day_ms(&r.start, false).unwrap_or(i64::MIN), day_ms(&r.end, true).unwrap_or(i64::MAX));
    let pick = |key: &str| -> Value {
        Value::Array(
            doc[key]
                .as_array()
                .map(|a| {
                    a.iter().filter(|p| p["x"].as_i64().map(|x| x >= lo && x <= hi).unwrap_or(false)).cloned().collect()
                })
                .unwrap_or_default(),
        )
    };
    json!({"series": pick("series"), "annotations": pick("annotations")})
}

#[allow(dead_code)]
struct Srv {
    a: Analytics,
    refresh: u32,
    days_ago: u32,
    username: String,
}

/// Analytics routes (mounted into the web GUI server).
pub fn router(a: Analytics, refresh: u32, days_ago: u32, username: String) -> Router {
    let st = Arc::new(Srv { a, refresh, days_ago, username });
    Router::new()
        .route("/streamers", get(streamers))
        .route("/json/:streamer", get(one))
        .route("/json_all", get(all))
        .with_state(st)
}

/// Keep responses small: at most `max` points, always including the last one.
fn downsample(v: &mut Value, max: usize) {
    if let Some(a) = v["series"].as_array_mut() {
        if a.len() > max {
            let step = a.len() as f64 / max as f64;
            let last = a.last().cloned();
            let mut out: Vec<Value> = (0..max).map(|i| a[(i as f64 * step) as usize].clone()).collect();
            if let Some(l) = last {
                out.push(l);
            }
            *a = out;
        }
    }
}

async fn streamers(State(s): State<Arc<Srv>>) -> Json<Value> {
    let a = s.a.clone();
    let v = tokio::task::spawn_blocking(move || {
        a.list()
            .into_iter()
            .map(|name| {
                let doc = a.read(&name).unwrap_or(Value::Null);
                let last = doc["series"].as_array().and_then(|x| x.last()).cloned().unwrap_or(Value::Null);
                json!({"name": name, "points": last["y"], "last_activity": last["x"]})
            })
            .collect::<Vec<Value>>()
    })
    .await
    .unwrap_or_default();
    Json(Value::Array(v))
}

async fn one(State(s): State<Arc<Srv>>, AxPath(name): AxPath<String>, Query(r): Query<Range>) -> impl IntoResponse {
    let a = s.a.clone();
    let doc = tokio::task::spawn_blocking(move || a.read(&name).map(|d| (d, name))).await.ok().flatten();
    match doc {
        Some((doc, _)) => {
            let mut v = filter(&doc, &r);
            downsample(&mut v, 1500);
            (StatusCode::OK, Json(v))
        }
        None => (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))),
    }
}

async fn all(State(s): State<Arc<Srv>>) -> Json<Value> {
    let a = s.a.clone();
    let v = tokio::task::spawn_blocking(move || {
        a.list()
            .into_iter()
            .map(|n| {
                let mut d = a.read(&n).unwrap_or(Value::Null);
                downsample(&mut d, 1500);
                json!({"name": n, "data": d})
            })
            .collect::<Vec<Value>>()
    })
    .await
    .unwrap_or_default();
    Json(Value::Array(v))
}
