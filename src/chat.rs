//! Minimal IRC client: joins a channel's chat (counts as "presence") and
//! reports when someone mentions you.

use crate::app::App;
use crate::constants::IRC_URL;
use crate::notify::Event;
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

pub fn spawn(app: Arc<App>, channel: String) -> JoinHandle<()> {
    tokio::spawn(async move {
        tracing::info!("💬 Join IRC Chat: {channel}");
        let mut backoff = 5u64;
        // Anyone in chat can mention you, so report at most one a minute per channel.
        let mut mentioned: Option<Instant> = None;
        while app.is_running() {
            match run(&app, &channel, &mut mentioned).await {
                Ok(()) => backoff = 5,
                Err(e) => tracing::debug!("IRC {channel}: {e:#}"),
            }
            tokio::time::sleep(Duration::from_secs(backoff)).await;
            backoff = (backoff * 2).min(300);
        }
    })
}

async fn run(app: &Arc<App>, channel: &str, mentioned: &mut Option<Instant>) -> anyhow::Result<()> {
    let (mut ws, _) = tokio_tungstenite::connect_async(IRC_URL).await?;
    let nick = app.username.to_lowercase();
    for line in [format!("PASS oauth:{}", app.token), format!("NICK {nick}"), format!("JOIN #{channel}")] {
        ws.send(Message::Text(line)).await?;
    }

    let mention = if app.cfg.disable_at_in_nickname { nick.clone() } else { format!("@{nick}") };
    while let Some(msg) = tokio::time::timeout(Duration::from_secs(600), ws.next()).await? {
        let Message::Text(text) = msg? else { continue };
        // One WebSocket message can carry several IRC lines.
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("PING") {
                ws.send(Message::Text(format!("PONG{rest}"))).await?;
                continue;
            }
            // Only the server's own notice: chat messages can contain the same words.
            if line.starts_with(":tmi.twitch.tv NOTICE ") && line.contains("Login authentication failed") {
                anyhow::bail!("IRC authentication failed");
            }
            // :nick!nick@nick.tmi.twitch.tv PRIVMSG #channel :message
            if let Some((prefix, rest)) = line.split_once(" PRIVMSG ") {
                let Some((_, msg)) = rest.split_once(" :") else { continue };
                if msg.to_lowercase().contains(&mention) && mentioned.is_none_or(|t| t.elapsed().as_secs() >= 60) {
                    *mentioned = Some(Instant::now());
                    let who = prefix.trim_start_matches(':').split('!').next().unwrap_or("?");
                    app.notifier.event(Event::ChatMention, format!("💬 {who} at #{channel} wrote: {msg}"));
                }
            }
        }
    }
    Ok(())
}
