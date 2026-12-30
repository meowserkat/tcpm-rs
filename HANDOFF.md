# tcpm (Twitch Channel Points Miner, Rust): handoff

> Moved to `meowserkat/tcpm-rs`. The project is now the repository root; any `tcpm-rs/` paths and `claude-projects` references below are from before the move.

As of 2026-12-30, version **0.0.19**. Setup and use: [README.md](README.md). Full history: [CHANGELOG.md](CHANGELOG.md).

## What it is

A single-binary Rust port of [rdavydov/Twitch-Channel-Points-Miner-v2](https://github.com/rdavydov/Twitch-Channel-Points-Miner-v2)
with a built-in web GUI at `http://127.0.0.1:5000/`. It earns channel points by "watching" up to 2 followed channels at a
time, claims bonus chests, moments, raids and drops, and can bet on predictions. It runs on Windows.

## Architecture decisions

| Decision | Why |
|---|---|
| One Rust binary (tokio, reqwest + rustls, axum, tungstenite) | No Python or runtime to install. The GUI's HTML is built into the `.exe`. |
| TOML config (`tcpm init` writes it) instead of editing `run.py` | Easier to edit. The `streamers` list must sit above any `[section]` header (the 0.0.4 bug). |
| Defaults from `init`: `streamers = []`, analytics on, claim drops at startup, predictions off | Your choices (0.0.6). An empty `streamers` list means "mine every channel I follow". |
| Watch slots: pinned first, then `priority = ["STREAK", "DROPS", "ORDER"]` | Twitch credits only 2 channels at a time. ORDER is the drag order in the GUI. Disabled channels are never watched, chatted or bet on. |
| GUI choices saved in `state/<user>.json` | Order, pins, disabled, removed (with `channel_id`) and all-time stats survive restarts and can be copied to another PC. |
| A relative `data_dir` means the folder holding `config.toml` | Launching from different folders used to create separate `state\` and `cookies\` folders (0.0.15). |
| Device-code ("TV") login, token in `cookies/<user>.json`, checked at startup | Same flow as upstream. An expired token triggers a new login instead of `ERR_BADAUTH` loops. Python `.pkl` cookies can't be read. |
| Play / Stop / Restart in the GUI (`src/session.rs`) | Stop closes every Twitch connection while the program and GUI stay up. All Twitch calls are refused while stopped. |
| GUI starts right after login and shows the current startup step | With ~300 follows, startup used to look stuck. |
| Channel lookup and last-stream dates in batches of 100 (plain GQL); points/live checks 4 at a time | Startup went from minutes to seconds. Falls back to one-by-one if the batch call fails. |
| Last-stream dates from Twitch, not twitchtracker.com | twitchtracker has no API, and your Twitch login should not go to a third party. |
| Unfollow uses the website's `FollowButton_UnfollowUser` request | Twitch has no public unfollow. If Twitch refuses it, the channel is still removed from mining and the GUI says to unfollow on twitch.tv. |
| QuickEdit off on Windows only after login, restored on exit | A click in the console froze the program; text selection is still needed to copy the activation code. No browser auto-launch, because the GUI is often on another device. |
| Times in local 24-hour format, no UTC offset | Your request (0.0.16, 0.0.17). The GUI forces 24-hour whatever the browser language. |
| Analytics is a page inside the main GUI, same JSON files as upstream | One shared header (0.0.14). The chart loads from cdnjs, with a built-in fallback chart. |
| Twitch client version cached 15 minutes | Upstream fetched twitch.tv before every GQL call. |
| Release profile uses thin LTO | Full LTO with one codegen unit crashed `rustc` on Windows (`STATUS_ACCESS_VIOLATION`). |
| GUI has no password and listens on 127.0.0.1 | Keep it that way unless it sits behind a proxy with sign-in; the miner warns if `host` changes. |

Upstream bugs fixed in the port: community goals contributed twice per refresh, drop campaign times compared local time
against UTC, and `bet_placed` never set.

## Where the code is

| Path | Contents |
|---|---|
| `src/main.rs` | CLI (`init`, `run`), logging, startup |
| `src/config.rs` | Config format and the `init` template |
| `src/session.rs` | Play / Stop / Restart and the startup steps |
| `src/app.rs` | Shared state and all Twitch GQL calls (watching, bonuses, raids, predictions, drops, follows) |
| `src/pubsub.rs`, `src/chat.rs` | Twitch live events (50 topics per socket) and IRC chat presence |
| `src/logic.rs` | Betting strategies, watch priority, drop progress (unit tested) |
| `src/web.rs` | Web GUI and its `/api/*` routes |
| `src/analytics.rs`, `src/notify.rs` | Points history and notifications (Telegram, Discord, webhook, Gotify, Pushover, Matrix) |
| `src/constants.rs` | Twitch client ids and GQL persisted-query hashes |

## Current status

- 0.0.17 is on `main` (merged in pull request 4 on 2026-11-21).
- `state/` added to `tcpm-rs/.gitignore` on 2026-12-27; it was missing before, so check `git status` in an old clone before committing.
- It builds and runs on Windows with `cargo build --release`; the last build seen was on 2026-12-12 on a second PC.
- 0.0.18 (2026-12-27) fixes the findings of a code audit; chat now uses Twitch's secure WebSocket, not yet tried live.
- Unit tests, mostly in `src/logic.rs`. Twitch-facing features were written without being able to reach Twitch, and
  were then checked only by your runs.
- Not yet confirmed against the real service: whether Twitch accepts the unfollow/re-follow requests, and whether
  last-stream dates fill in (if every offline channel says "no recent streams", check `logs\<user>.log` for `last-broadcast`).
- `.github/workflows/tcpm-rs-release.yml` tests and builds the Windows `.exe` on pull requests. On `main` it also publishes
  `tcpm-rs-v<version>` and `tcpm-rs-latest` when that version has no release yet. The zip's Linux and macOS builds were
  not carried over.

## Next steps

1. Try Unfollow on one channel and check your Following list on Twitch.
2. When upstream changes `constants.py` (GQL hashes), copy the new values into `src/constants.rs`.
3. `Cargo.lock` is committed and the release builds with `--locked`: after changing dependencies, commit the updated lock file. Run `cargo update` now and then for library fixes.

## Making a change

1. Work on a branch and run `cargo test` in `tcpm-rs`.
2. Raise `version` in `Cargo.toml` and the version line in `README.md`, and add a section to `CHANGELOG.md`
   (Added / Changed / Fixed / Removed, plus Upgrade notes when you must do something).
3. Open a pull request and merge it.

Never commit `config.toml`, `cookies/`, `state/`, `logs/` or `analytics/`; all are in `.gitignore`, and `cookies/` holds your Twitch login token.
