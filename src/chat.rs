//! Minimal IRC client: joins a channel's chat (counts as "presence") and
//! reports when someone mentions you.

use crate::app::App;
use crate::constants::{IRC_HOST, IRC_PORT};
use crate::notify::Event;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

pub fn spawn(app: Arc<App>, channel: String) -> JoinHandle<()> {
    tokio::spawn(async move {
        tracing::info!("💬 Join IRC Chat: {channel}");
        let mut backoff = 5u64;
        while app.is_running() {
            match run(&app, &channel).await {
                Ok(()) => backoff = 5,
                Err(e) => tracing::debug!("IRC {channel}: {e:#}"),
            }
            tokio::time::sleep(Duration::from_secs(backoff)).await;
            backoff = (backoff * 2).min(300);
        }
    })
}

async fn run(app: &Arc<App>, channel: &str) -> anyhow::Result<()> {
    let stream = TcpStream::connect((IRC_HOST, IRC_PORT)).await?;
    let (r, mut w) = stream.into_split();
    let nick = app.username.to_lowercase();
    w.write_all(format!("PASS oauth:{}\r\nNICK {nick}\r\nJOIN #{channel}\r\n", app.token).as_bytes()).await?;

    let mention = if app.cfg.disable_at_in_nickname { nick.clone() } else { format!("@{nick}") };
    let mut lines = BufReader::new(r).lines();
    while let Some(line) = tokio::time::timeout(Duration::from_secs(600), lines.next_line()).await?? {
        if let Some(rest) = line.strip_prefix("PING") {
            w.write_all(format!("PONG{rest}\r\n").as_bytes()).await?;
            continue;
        }
        if line.contains("Login authentication failed") {
            anyhow::bail!("IRC authentication failed");
        }
        // :nick!nick@nick.tmi.twitch.tv PRIVMSG #channel :message
        if let Some((prefix, rest)) = line.split_once(" PRIVMSG ") {
            let Some((_, msg)) = rest.split_once(" :") else { continue };
            if msg.to_lowercase().contains(&mention) {
                let who = prefix.trim_start_matches(':').split('!').next().unwrap_or("?");
                app.notifier.event(Event::ChatMention, format!("💬 {who} at #{channel} wrote: {msg}"));
            }
        }
    }
    Ok(())
}
