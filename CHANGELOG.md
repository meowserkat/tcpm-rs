# Changelog

All notable changes to **tcpm** (Twitch Channel Points Miner, Rust port) are recorded here.
Versions follow [Semantic Versioning](https://semver.org/); while the version is `0.0.x` the
project is pre-release and any update may change behaviour or config format.

Each entry lists **Added**, **Changed**, **Fixed** and **Removed** items, plus **Upgrade notes**
when you need to do something after updating.

---

## [0.0.19] — 2026-12-30

Fixes from a security audit of 0.0.18.

### Fixed
- The GUI now refuses unknown host names when `host` is a LAN address or `0.0.0.0` too.
- Other websites can no longer frame the GUI.
- The playback token no longer appears in the console or log file.
- A chat message could no longer knock the miner off a channel's chat.
- Chat mentions are reported at most once a minute per channel.
- Raids and moments are skipped for channels you turned off or removed.
- Discord notifications can't ping anyone.
- Analytics requests only open files that exist and have a channel name.
- On Linux and macOS the saved login is private from the moment it is written.
- The chart library is checked against a fixed hash before it runs.
- Builds use the library versions in `Cargo.lock`; the build action and Docker images are pinned.

### Added
- `allowed_hosts` under `[analytics]`: extra host names the GUI answers to.

### Upgrade notes
- If you open the GUI by a name other than `localhost` or an IP address, add it to `allowed_hosts`.
- Behind a reverse proxy, pass the original `Host` and `Origin` headers and add the public name to
  `allowed_hosts`. Do **not** rewrite `Origin`, as 0.0.18 suggested: that lets other websites
  control the GUI.
- Old log files can contain playback tokens. Delete them before sharing logs.

---

## [0.0.18] — 2026-12-27

### Fixed
- **The login token was written to the log file** at `file_level = "debug"` (the default in `init`).
- One of the two watch slots could stay empty with `ORDER`, the points priorities or `SUBSCRIBED`.
- Other websites could control the web GUI, for example unfollow channels.
- Saved order, pins and totals could be overwritten with defaults during startup, or when
  `state/<user>.json` was damaged. A damaged state or analytics file is now kept as `.json.bad`.
- Chat sent the login token unencrypted.
- Unchecked channels could still place a waiting bet or give to community goals.
- Twitch errors were hidden; bets and donations with no reply were treated as successful.
- A network problem at startup stopped the miner or loaded part of your follows; it now retries.
- A Twitch outage could force a new login.
- "Gained this session" could show the whole balance.
- Refunded bets were counted as earnings.
- Analytics date ranges used UTC days instead of local days.
- Notification errors could log a bot token.

### Changed
- `delay_mode = "PERCENTAGE"` now requires `delay` from 0 to 1.

### Removed
- `refresh` and `days_ago` from the example config; they never did anything.

### Upgrade notes
- Old `logs\<user>.log` files contain your login token. Delete them. If you ever shared one, remove
  the connection on twitch.tv (Settings, Connections), delete `cookies\<user>.json` and log in again.
- Behind a reverse proxy, see the notes under 0.0.19.

---

## [0.0.17] — 2026-11-03

### Changed
- Console and log-file timestamps no longer show the UTC offset:
  `2026-11-03 19:24:44` instead of `2026-11-03 19:24:44 (UTC-06:00)`.

### Fixed
- Windows paths in log messages (e.g. `Logs file:`, `Data folder:`) no longer start with the
  `\\?\` prefix.

---

## [0.0.16] — 2026-11-03

### Changed
- **All times use 24-hour format**, in local time:
  - console and log file: `2026-11-03 19:16:42 (UTC-06:00)` (was `07:16:42 PM`);
  - GUI header clock, Activity page times and their hover tooltips;
  - "last stream" hover text on the Channels page;
  - Analytics chart axis labels and tooltips (`03 Nov 19:16`).
- The GUI forces 24-hour display regardless of the browser's language setting.

---

## [0.0.15] — 2026-11-01

### Fixed
- **Channel order, pins, disabled and removed channels could appear to reset between
  launches.** The data folder (`data_dir = "."`) was resolved against the folder the program
  was *started from*, so launching from `tcpm-rs\` one time and `tcpm-rs\target\release\`
  another time used two different `state\` (and `cookies\`) folders. A relative `data_dir`
  now always means *the folder that contains `config.toml`*.
- **Removed channels disappeared after a successful Twitch unfollow**, because they were no
  longer in the follow list on the next launch. They are now kept in the Removed tab using
  the channel id saved in the state file (no extra Twitch lookups).

### Added
- Startup log lines showing where data is stored and what was restored, e.g.
  `📁 Data folder: C:\tcpm` and
  `💾 Restored channel order and settings from C:\tcpm\state\meowserkat.json (2 pinned, 5 disabled, 3 removed)`.
- `channel_id` is now saved per channel in `state/<user>.json`.

### Changed
- Removed channels no longer subscribe to Twitch live events.

### Upgrade notes
- After updating, `cookies\`, `state\`, `logs\` and `analytics\` are read from the folder that
  holds your `config.toml`. If you previously ran from a different folder, copy those folders
  next to `config.toml` (keep the newest `state\meowserkat.json`).

---

## [0.0.14] — 2026-11-01

### Fixed
- **Analytics page had a different title bar.** It was a separate page with its own layout.
  Analytics is now part of the main app, so every page (Channels, Activity, Analytics) shares
  the same header: app name, username and version, tabs, connection status,
  ▶ ■ ⟳ controls and the clock.

### Changed
- Analytics redesigned to match the rest of the GUI: "Analytics" page title, date range and
  sort controls beside it, channel list on the left, chart on the right; follows light/dark
  theme.
- Chart x-axis is clamped to the selected date range (previously it could extend past it).
- Channels with only one or two data points show visible markers instead of a lone dot.
- If the chart library (loaded from cdnjs) can't be downloaded, a built-in chart is drawn instead.
- When analytics is disabled, the Analytics page explains how to enable it.

### Removed
- The standalone analytics HTML page (its data endpoints `/streamers`, `/json/:streamer`
  and `/json_all` are unchanged).

---

## [0.0.13] — 2026-10-31

### Changed
- **Header status shows the current startup step** instead of a static "Connecting…",
  e.g. `Checking points and live status… 182/302`. Hover for the full text.
- **Much faster channel lookup.** Channel ids are fetched 100 at a time with one Twitch request
  per batch (about 4 requests for 300 follows) instead of one request plus a pause per channel.
  Falls back to the old one-by-one lookup if the batch request fails.
- **Points and live-status checks run 4 channels at a time** (with a short random pause each)
  instead of strictly one after another, roughly 4× faster at startup and on Play/Restart.

### Added
- Startup steps are written to the Activity page so progress is visible there too:
  claiming drops, fetching followed channels, looking up N channels, fetching last-stream
  dates, checking points and live status, connected.

---

## [0.0.12] — 2026-10-31

### Added
- **Play / Stop / Restart controls** in the header of every GUI page:
  - **▶ Play** connects to Twitch and starts mining (loads channels, checks who's live,
    starts watching, PubSub, chat, drops sync).
  - **■ Stop** closes *every* Twitch connection (watching, PubSub websockets, IRC chats,
    drops sync, periodic refreshes, pending bets). The program and web GUI stay running.
  - **⟳ Restart** stops, waits 2 s, and connects again (recycles all connections).
  - Button states: Play is greyed out while running and lights up green once stopped;
    Stop is greyed out after it completes; Restart is only available while running.
  - Status indicator: ● Connected / Connecting… / Stopping… / Stopped.
  - A banner on the Channels page explains when the miner is stopped.
- **Activity page** (`/activity`) replacing the small "Recent activity" box: fills the
  window, keeps the last 1,000 events (was 200), groups them by day, and has a filter box
  with an event count.
- **Page navigation** tabs: Channels · Activity · Analytics.
- **Page titles** at the top of each page ("Channels", "Recent activity", "Analytics") and in
  the browser tab.
- **Info icon (i)** next to the Channels title; the help text now lives in its popover.
- API: `POST /api/control {"action":"play"|"stop"|"restart"}`, `GET /api/events?limit=N`,
  `phase` field in `/api/status`.

### Changed
- Startup logic moved into a reusable session module, so it can run again on Play/Restart.
  Channels already loaded keep their session stats (points gained, watch time) across
  Stop/Play; newly followed channels are added on each Play.
- On Play every channel is re-checked from scratch, so online state and chats are rebuilt.
- All Twitch API calls are refused while stopped, and Unfollow/Restore explain that the
  miner must be playing.
- Saved state (`state/<user>.json`) is only applied once per channel per run, so in-memory
  stats are not overwritten on Restart.

### Removed
- The help paragraph above the channel list (now in the info popover).
- The inline "Recent activity" panel on the Channels page (now its own page).

---

## [0.0.11] — 2026-10-31

### Added
- **Last stream info for offline channels.** The channel list now shows
  `offline · last stream 3 days ago` (or `no recent streams`). Hovering shows the exact
  local date/time plus the game and title of that broadcast.
- **"Last stream" stat** in the channel detail panel for offline channels.
- Data comes from Twitch itself (one plain GQL query per 100 channels, public web client id,
  no login needed). Fetched at startup (progress banner: "Fetching last-stream dates…") and
  refreshed every 30 minutes.
- When a channel goes offline while the miner is running, its last-stream time updates immediately.

### Notes
- The time shown is when the last broadcast **started** (that is what Twitch reports).
- twitchtracker.com was considered and not used: no public API, scraping is fragile, and it
  would mean sending Twitch credentials to a third party.

---

## [0.0.10] — 2026-10-31

### Added
- **Unfollow from the GUI.** A ✕ button on each row and an **Unfollow** button in the detail
  panel. After confirmation the miner asks Twitch to unfollow (`FollowButton_UnfollowUser`)
  and removes the channel from mining: not watched, chat left, hidden on future launches.
- **Removed tab** in the channel list, with a **Restore** button that brings the channel back
  and attempts to re-follow it on Twitch (`FollowButton_FollowUser`).
- `hidden` flag saved per channel in `state/<user>.json`.
- If Twitch rejects the follow/unfollow request, the GUI explains and links to the channel so
  it can be done manually; the miner-side change still applies.

### Changed
- Row numbers in the list are now consecutive for visible channels (removed channels no
  longer leave gaps).
- ▲▼ / ⤒ ordering ignores removed channels.

### Removed
- Automatic browser launch of the Twitch activation page (added in 0.0.9). The URL and code
  are printed only, since the miner usually runs on a different machine from the viewer.

### Notes
- Twitch's unfollow mutation is undocumented and reportedly rejected for non-browser clients;
  treat it as best effort.

---

## [0.0.9] — 2026-10-31

### Fixed
- **Text selection in PowerShell stopped working** (side effect of 0.0.8). QuickEdit is now:
  - left **on** during login, so the activation URL and code can be selected and copied;
  - turned **off** only once mining starts (prevents click-to-freeze);
  - **restored** to its original setting when the program exits (Ctrl+C or error).
- On startup the miner re-enables QuickEdit in case an older build left the window broken.

### Added
- Console tip explaining that selection is paused while mining.
- Activation page opened automatically in the default browser *(removed again in 0.0.10)*.
- Login prints the exact `verification_uri` returned by Twitch.

---

## [0.0.8] — 2026-10-31

### Added
- **Local time in logs.** Console and log file timestamps use the computer's time zone, e.g.
  `2026-10-31 08:24:12 AM (UTC-05:00)` instead of UTC.
- **Recent activity feed** in the GUI: last 60 events (points, bonuses, raids, online/offline,
  bets, drops) with local times; hover for full date.
- **"Updated <time> <time zone>"** clock in the GUI header.
- **Move to top (⤒)** button per channel: jumps directly below the pinned channels; other
  channels keep their relative order.
- **← Channels** link on the Analytics page.

### Fixed
- **Program freezing ("unresponsive")** on Windows when the console window was clicked:
  QuickEdit mode is disabled while mining *(refined in 0.0.9)*.
- Analytics endpoints read history files on a blocking thread pool so they can't stall the
  miner, and very long histories are downsampled to ~1,500 points per chart.

### Changed
- New Windows-only dependency: `windows-sys` (console mode).

---

## [0.0.7] — 2026-10-31

### Fixed
- **Web GUI didn't load until all channels were processed** (could take minutes with many
  follows). The server now starts right after login.

### Added
- **Startup progress banner** in the GUI ("Claiming drops…", "Fetching the channels you
  follow…", "Looking up channels… 23/140", "Checking points and live status…").
- Channels appear in the list as they are loaded (`…` shown until their saved order is applied).

### Changed
- Session "gained" points baseline is taken per channel as soon as its balance is loaded.

---

## [0.0.6] — 2026-10-31

### Changed
- Default values written by `tcpm init`:
  - `claim_drops_startup = true`
  - `enable_analytics = true`
  - `[streamer_defaults] make_predictions = false`

### Upgrade notes
- Existing `config.toml` files are not modified; run `tcpm init --force` to regenerate
  (re-enter your `username` afterwards).

---

## [0.0.5] — 2026-10-31

### Added
- **Followed channels load automatically** when `streamers = []` (new default in the template).
- **Channel ordering in the GUI**: drag rows by the ⠿ handle, or use ▲▼. Higher channels win
  the two watch-credit slots (after pinned / streak / drops rules).
- **Persistent state file** `state/<user>.json`: enabled/disabled, pinned, order, all-time
  watch time and all-time points earned per channel. Saved on every change.
- State for channels not loaded in a given run (e.g. temporarily unfollowed) is preserved.
- `POST /api/order` endpoint.
- Portability: copy the folder (`tcpm.exe`, `config.toml`, `state\`, optional `cookies\`,
  `analytics\`) to move to another computer.

### Changed
- `followers = true` now means "also add followed channels" when `streamers` is non-empty.
- Watch scheduler sorts candidates by the user-defined rank.

---

## [0.0.4] — 2026-10-31

### Fixed
- **`unknown field 'streamers'` config error.** The template placed the `streamers` list after
  the `[streamer_defaults.bet]` table, so TOML assigned it to that table. The list now sits
  above all `[section]` headers.

### Upgrade notes
- Regenerate with `tcpm init --force`, or move the `streamers = [...]` block above `[logger]`.

---

## [0.0.3] — 2026-10-31

### Fixed
- **Release build crashed the compiler on Windows** (`STATUS_ACCESS_VIOLATION` in rustc).
  The release profile now uses thin LTO instead of full LTO with a single codegen unit and
  `panic = "abort"`.
- Removed five dead-code warnings (unused GQL operations; unused fields marked explicitly).

---

## [0.0.2] — 2026-10-31

### Added
- **Web GUI** at `http://127.0.0.1:5000/` (host/port from `[analytics]`), always on:
  - channel list with live/offline status, **WATCHING** and **DROPS** badges, points,
    session gain, session watch time, current game;
  - header showing which two channels hold watch credit;
  - **checkbox** to stop watching a channel (also leaves its chat and skips its predictions);
  - **📌 pin** to force a channel into a watch slot ahead of all other rules;
  - filters: All / Live / Disabled;
  - **channel detail panel**: points, session and all-time watch time, all-time earnings,
    multiplier, watch-streak status, live duration, 30-day points chart (when analytics is on),
    earnings by reason (session and all-time), drop progress bars, predictions, settings.
- `GET /api/status`, `GET/POST /api/streamer/:name` endpoints.
- Credited watch time tracking per channel.
- Warning when the GUI is bound to a non-loopback address (it has no password).

### Changed
- Analytics dashboard moved to `/analytics` and is served by the same web server.

---

## [0.0.1] — 2026-10-31

Initial Rust port of [rdavydov/Twitch-Channel-Points-Miner-v2](https://github.com/rdavydov/Twitch-Channel-Points-Miner-v2).

### Added
- Single self-contained binary (`tcpm`) with TOML config (`tcpm init` writes a template).
- Twitch TV device-code login; session saved to `cookies/<user>.json` and validated at startup
  (expired tokens trigger a fresh login).
- Minute-watched events for up to two channels (PlaybackAccessToken → HLS → spade).
- Watch priorities: `ORDER`, `STREAK`, `DROPS`, `SUBSCRIBED`, `POINTS_ASCENDING`,
  `POINTS_DESCENDING`.
- Auto-claim of bonus chests and moments; raid following; watch-streak detection.
- Predictions: `SMART`, `MOST_VOTED`, `HIGH_ODDS`, `PERCENTAGE`, `SMART_MONEY`,
  `NUMBER_1`–`NUMBER_8`; stealth mode; filter conditions; delay modes.
- Drops: campaign sync, progress output, auto-claim, claim-on-startup.
- Community-goal contributions.
- IRC chat presence (`ALWAYS` / `NEVER` / `ONLINE` / `OFFLINE`) with mention alerts.
- Mining followed channels; blacklist.
- Notifications: Telegram, Discord, generic webhook, Gotify, Pushover, Matrix.
- Analytics JSON storage (compatible with the Python version) and web dashboard.
- PubSub connection pool (50 topics per connection) with ping/pong watchdog and auto-reconnect.
- Session report on Ctrl+C / SIGTERM.
- Dockerfile and GitHub Actions workflow for Linux, Windows and macOS builds.
- Unit tests for betting math, strategies, priority selection, drop progress and config parsing.

### Fixed (compared with the Python original)
- Client version cached for 15 minutes instead of fetching twitch.tv before every API call.
- Community goals no longer contributed twice per refresh.
- Drop/campaign time windows compared in UTC (previously naive local time).
- `bet_placed` is now set, so outcomes stop updating after a bet is placed.

### Not ported
- Selenium / browser-cookie backup login (dead code upstream).
- Python `.pkl` cookie files (log in once again).
