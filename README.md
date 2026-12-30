# tcpm — Twitch Channel Points Miner (Rust)

A self-contained, single-binary Rust port of
[rdavydov/Twitch-Channel-Points-Miner-v2](https://github.com/rdavydov/Twitch-Channel-Points-Miner-v2).
No Python, no runtime dependencies — one static-ish executable plus a TOML config.

## Features (parity with the Python project)

| Feature | Status |
|---|---|
| TV device-code login, session saved to `cookies/<user>.json` (validated on start) | ✅ |
| Watch up to 2 streams at once (PlaybackAccessToken → HLS → spade `minute-watched`) | ✅ |
| Priorities: `ORDER STREAK DROPS SUBSCRIBED POINTS_ASCENDING POINTS_DESCENDING` | ✅ |
| Auto-claim bonus chests, moments, join raids | ✅ |
| Watch-streak detection | ✅ |
| Predictions: `SMART MOST_VOTED HIGH_ODDS PERCENTAGE SMART_MONEY NUMBER_1..8`, stealth mode, filter conditions, delay modes | ✅ |
| Drops: campaign sync, progress bars, auto-claim, claim-on-startup | ✅ |
| Community-goal contributions | ✅ |
| IRC chat presence (`ALWAYS/NEVER/ONLINE/OFFLINE`) + mention alerts | ✅ |
| Mine all followed channels, blacklist | ✅ |
| Notifications: Telegram, Discord, Webhook, Gotify, Pushover, Matrix | ✅ |
| Analytics JSON + web dashboard (same file format as the Python version) | ✅ |
| **Web GUI**: live channel list, which 2 channels hold watch credit, enable/disable and 📌 pin per channel, per-channel stats (points, session/all-time watch time, earnings by reason, drops, predictions, 30-day chart) | ✅ |
| PubSub pool, 50 topics/connection, ping/pong watchdog, auto-reconnect | ✅ |

## Version

Current version: **0.0.19**. See [CHANGELOG.md](CHANGELOG.md) for detailed release notes. The version is shown in the console at startup and in the web GUI header.

## Download (Windows)

[tcpm-rs-windows-x64.zip](https://github.com/meowserkat/tcpm-rs/releases/download/tcpm-rs-latest/tcpm-rs-windows-x64.zip):
extract it, then run `tcpm.exe init` once, edit `config.toml`, and run `tcpm.exe`.

## Build

```sh
cargo build --release          # binary: target/release/tcpm
```

Static Linux binary (optional): `rustup target add x86_64-unknown-linux-musl && cargo build --release --target x86_64-unknown-linux-musl`.

## Use

```sh
./tcpm init                    # writes config.toml
$EDITOR config.toml            # set username + streamers
./tcpm                         # first run prints a code for https://www.twitch.tv/activate
./tcpm -c other.toml run       # alternate config
```

Open **http://127.0.0.1:5000/** for the web GUI (host/port under `[analytics]`). Pinned/disabled choices and all-time stats persist in `state/<user>.json`. To reach the GUI by a host name other than `localhost` or an IP address (a reverse proxy, say), list it in `allowed_hosts`.

### Followed channels, order and portability
With `streamers = []` (the default) the miner loads every channel you follow at startup. In the GUI you can drag rows (or ▲▼) to set their order, uncheck channels you don't want to earn on, and 📌 pin favourites. Everything is saved to `state/<user>.json` as you change it, along with all-time watch time and points earned.

To move to another computer, copy the whole folder (`tcpm.exe`, `config.toml`, `state\`, and optionally `analytics\`). Copying `cookies\` too skips the login; leave it out if you'd rather log in fresh.

### Watch-credit priority
Twitch credits only 2 channels at a time. Slots are filled in this order: 1) pinned channels (in your `streamers` list order), 2) the `priority` list (`STREAK`, `DROPS`, `ORDER`, …). Disabled channels are never watched, never join chat and never get bets.

`Ctrl+C` / `SIGTERM` prints a session report (points gained per streamer, prediction recap).

Files created under `data_dir`: `cookies/<user>.json` (keep private), `logs/<user>.log`,
`analytics/<user>/<streamer>.json`. Existing Python `analytics/` folders can be reused;
Python `.pkl` cookie files cannot — you'll log in once again.

## Differences vs. the Python version

- Config is a TOML file instead of editing `run.py`.
- The Twitch client version is cached for 15 min instead of fetching twitch.tv before *every* GQL call.
- Saved tokens are validated at startup; an expired token triggers a fresh login instead of `ERR_BADAUTH` loops.
- Fixed upstream quirks: community goals were contributed twice per refresh; drop/campaign time windows compared naive local time against UTC; `bet_placed` was never set.
- Selenium/browser-cookie backup login paths (dead code upstream) are not ported.

## Caveat

Twitch changes its private GQL persisted-query hashes and PubSub behaviour from time to time;
when upstream updates `constants.py`, mirror the hash in `src/constants.rs`.
Automating viewing may violate Twitch's Terms of Service — use at your own risk.

License: GPL-3.0 (same as upstream).
