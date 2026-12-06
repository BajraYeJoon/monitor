# Guardian

**A parent-side browsing journal and site blocker for a child's Windows laptop, with a phone dashboard.**

A single Rust binary reads Chrome/Edge/Brave/Chromium and Firefox history, writes a local
timeline, enforces a parent-editable hosts blocklist, and optionally syncs to Convex so you can
read it from your phone. The agent is ~2.6 MB, uses ~5 MB of RAM, and has no runtime dependencies.

- **Windows:** [download the latest build](https://github.com/BajraYeJoon/guardian-monitor/releases/latest)
- **Linux:** `guardian-linux-x86_64.tar.gz` on the same releases page
- **Phone dashboard:** `web/` (React + Vite, realtime via Convex)
- **Status:** working prototype, tested on Linux; Windows binary cross-compiled and smoke-tested
  under Wine, not yet on a real laptop.

---

## Does the child have to accept anything?

**No, not for normal monitoring.** This is the part that is easy to misread:

| What | Starts by itself? | Child sees a prompt? | How often |
|---|---|---|---|
| **Blocking** (hosts file) | yes, at boot | none | always |
| **Journal → your phone** | yes, at boot | none | every 60 s (`collectSeconds`) |
| **Live session** (optional) | only when the parent asks | **Accept / Decline** | every 10 s while accepted |

The journal never asks permission and shows no window. You install it, it runs as a background
process, and visits show up on the phone roughly a minute later.

The AnyDesk-style **Accept** prompt belongs only to the *live session* feature — the parent taps
"Ask to monitor" and the child gets 15/30/60 minutes of tighter 10-second collection. That is
opt-in on both sides by design. If you do not want that flow, simply never send a session request;
the timeline and blocking are unaffected. If you want 10-second collection permanently, set
`"collectSeconds": 10` in the config and do not use sessions at all.

In short: **you built a monitor, not a remote-support tool.** The consent screen is an optional
extra, not a gate in front of the history.

## What it does

- Reads browser history safely (copies the SQLite DB and its WAL, never locks the browser).
- Writes a plain-text `guardian.log`, a JSONL journal, and `state.json` you can inspect yourself.
- Blocks domains through the OS hosts file, with a parent-editable list; no wildcards, no DNS
  proxy.
- Uploads batches plus a heartbeat to Convex; the phone page updates through a reactive query, so
  no polling or refresh.
- Supports a time-boxed live session with child consent, server-side expiry, and an early end.

## Install on Windows

**Requirements:** Windows 10/11, Administrators rights for setup, and the child on a **standard
user account** (an administrator child can switch all of this off).

### 1. Download

Grab the latest release:

<https://github.com/BajraYeJoon/guardian-monitor/releases/latest>

| Asset | What it is |
|---|---|
| `guardian-windows-x86_64.zip` | `guardian.exe` + sample config + quickstart |
| `guardian-linux-x86_64.tar.gz` | Linux binary + sample config |
| `SHA256SUMS.txt` | checksums for both |

### 2. Verify and extract

In PowerShell:

```powershell
Get-FileHash .\guardian-windows-x86_64.zip -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

The two hashes should match. Then extract to `C:\guardian`.

### 3. Create the config

```powershell
cd C:\guardian
Copy-Item guardian.windows.json.example guardian.windows.json
notepad guardian.windows.json
```

At minimum set:

| Field | Value |
|---|---|
| `convexKey` | your `GUARDIAN_KEY` from the Convex deployment (see below) |
| `homeDir` | `C:\\Users\\<the child's Windows user>` |
| `blockedDomains` | the sites you want blocked |

`dataDir` defaults to `%LOCALAPPDATA%\Guardian`; the hosts path defaults to the real Windows hosts
file. Set `homeDir` explicitly because a scheduled task running as SYSTEM has its own
`%USERPROFILE%`, not the child's.

### 4. First run (Administrator PowerShell)

```powershell
cd C:\guardian
.\guardian.exe --config .\guardian.windows.json status
.\guardian.exe --config .\guardian.windows.json run --once
```

You should see `collected: N total events ...` and a line in
`%LOCALAPPDATA%\Guardian\guardian.log`. Blocking writes
`C:\Windows\System32\drivers\etc\hosts`, so it needs the elevated shell; without elevation the
journal still runs but blocking does not.

Browse a little, then check:

```powershell
.\guardian.exe --config .\guardian.windows.json history --since 1h
Get-Content "$env:LOCALAPPDATA\Guardian\guardian.log" -Tail 20
```

### 5. Start at boot as SYSTEM

```powershell
schtasks /Create /TN Guardian /SC ONSTART /RU SYSTEM /RL HIGHEST `
  /TR "\"C:\guardian\guardian.exe\" --config \"C:\guardian\guardian.windows.json\" run"
schtasks /Run /TN Guardian
schtasks /Query /TN Guardian /V /FO LIST
```

A SYSTEM task survives logoff and Task Manager cannot stop it; an Administrator still can. A real
Windows service wrapper is the next milestone (see [Limits](#limits)).

### Turning it off

```powershell
schtasks /End /TN Guardian
.\guardian.exe --config .\guardian.windows.json block clear   # unblock sites
schtasks /Delete /TN Guardian /F
```

Do not delete the task without `block clear`, or blocked sites stay blocked.

## Phone dashboard

The page shows device online/last-seen, today's totals, a live timeline, pause/resume, the
blocklist editor, and the session button. It is a Vite SPA; Convex pushes changes, so the phone
does not poll.

### Hosted

1. Import this repo into Vercel.
2. Root directory: `web`. Framework: Vite. Output: `dist`.
3. Environment variable: `VITE_CONVEX_URL=https://<your-deployment>.convex.cloud`.
4. Open the URL on the phone and paste `PARENT_KEY` once.

### Locally

```bash
cd web
npm install
npm run dev -- --host      # --host makes it reachable from the phone on your LAN
```

`web/.env.example` documents the one variable. The key is stored in
`localStorage["guardian.parentKey"]`; the lock button clears it.

## Set up your own Convex backend

The agent talks to four HTTP actions, so you can run your own deployment instead of sharing one.

```bash
npm install
npx convex dev          # log in, create the dev deployment, writes .env.local
npx convex env set GUARDIAN_KEY "$(openssl rand -hex 24)"
npx convex env set PARENT_KEY "$(openssl rand -hex 24)"
```

`GUARDIAN_KEY` is for the agent (write visits, read control). `PARENT_KEY` is for you (dashboard and
parent mutations). Both are checked server-side; neither is ever shipped in the web bundle.

Deploy to production when ready:

```bash
npx convex deploy --yes
```

Then the agent config uses `"convexUrl": "https://<deployment>.convex.cloud"` (a `.convex.site`
URL also works; the agent normalises it).

## Linux

**Quick local test, no root, no cloud:**

```bash
./run-local.sh
./agent/target/release/guardian --config guardian.local.json status
./agent/target/release/guardian --config guardian.local.json history --since 1d
```

Everything lands in `test-data/`; real browser profiles are read, nothing is uploaded.

**Real monitoring, with blocking and boot persistence:**

```bash
sudo ./deploy/install.sh          # asks for the child's home directory
sudo ./deploy/monitor.sh on       # block + collect
sudo ./deploy/monitor.sh status
sudo ./deploy/monitor.sh off      # when you use the laptop yourself
```

Log: `/var/lib/guardian/guardian.log`; service: `journalctl -u guardian -f`. Only root can switch
it, which is the point.

## Build from source

```bash
# Linux
cd agent
cargo build --release                      # target/release/guardian

# Windows, cross-compiled from Linux (mingw-w64 required)
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
# target/x86_64-pc-windows-gnu/release/guardian.exe
```

CI (`.github/workflows/release.yml`) runs `cargo test` and cross-builds both targets on every push.
Pushing a tag `v*` publishes a GitHub release with both archives and `SHA256SUMS.txt`, so
`/releases/latest/download/guardian-windows-x86_64.zip` is a stable URL.

## How it works

```
 kid's machine                                      your phone
┌─────────────────────────────┐                    ┌──────────────────────┐
│ guardian (SYSTEM / root)    │  HTTPS batches     │ Convex               │
│                             │ ─────────────────► │ devices, events,     │
│ browser History ─► journal  │  /ingest           │ sessions, settings   │
│        │                    │  /heartbeat        │        │             │
│        └─► blocked flag     │ ◄───────────────── │        ▼             │
│ hosts ◄── parent blocklist  │  /control (15 s)   │ React dashboard      │
│ session.json                │  /session          │ (reactive query)     │
└─────────────────────────────┘                    └──────────────────────┘
```

Two clocks, deliberately:

1. **Passive journal** — new visits every 60 s, one JSONL line each, uploaded in batches; heartbeat
   every 5 minutes. No prompt, no window.
2. **Live session** — parent requests 15/30/60 min; the child accepts; collection tightens to 10 s;
   the server and the agent both stop at `endsAt`.

The agent polls `GET /control` and applies settings only when `revision` changes, so pause, the
blocklist and the interval all reach the laptop within 15 s without a websocket client.

| Route | Purpose |
|---|---|
| `POST /ingest` | batch of visits, idempotent on `(deviceId, eventId)` |
| `POST /heartbeat` | device upsert + `lastSeen`, pause state |
| `GET /session` | newest pending window |
| `POST /session/ack` | accept/decline |
| `GET /control` | revision, pause, blocklist, collect interval |

Local files (default `%LOCALAPPDATA%\Guardian` on Windows, `/var/lib/guardian` on Linux):
`journal.jsonl`, `pending.jsonl`, `guardian.log`, `state.json`, `watermarks.json`, `session.json`.

## Limits

- **Standard user only.** If the child is an Administrator on Windows, no userland tool can stop
  them removing the task or editing hosts.
- **Chrome Secure DNS bypasses hosts.** Router-level DNS filtering (NextDNS, AdGuard Home, Pi-hole)
  is the real fix; hosts is the 80% answer.
- **Incognito/private windows are invisible.** History only covers normal profiles.
- **No Windows service yet.** The SYSTEM scheduled task is the v0.1 equivalent; a `windows-service`
  wrapper with `sc failure` restart is the next step.
- **One shared parent key.** There are no accounts; anyone with `PARENT_KEY` can read everything.
  Convex Auth is the next step.
- **No screen capture, keystrokes, or app tracking.** Browsing history only.
- **Storage:** roughly 40 MB/month of URL text; prune old events before the free tier gets tight.
- **Wine is not Windows.** The exe was smoke-tested under Wine (profile discovery, journal, hosts),
  but service behavior, `ipconfig /flushdns` and real ACLs still need the laptop.

## Layout

```
agent/                  Rust agent (CLI + library)
  src/browser.rs        Chrome/Firefox discovery, WAL-safe copy, watermark
  src/block.rs          hosts render/apply/clear
  src/session.rs        pending → active → ended state machine
  src/cloud.rs          Convex HTTP client (ureq)
  src/store.rs          journal.jsonl, pending.jsonl, watermarks, state
  src/main.rs           run, status, history, block, session
  tests/prototype.rs    end-to-end with a synthetic Chrome DB
convex/                 schema, events, devices, sessions, settings, dashboard, http, cron
web/                    React + Vite phone dashboard
deploy/                 systemd units, install.sh, monitor.sh, Windows quickstart
.github/workflows/      test + cross-build + release
RESEARCH.md             sourced notes on scope, service model, AnyDesk, pricing
```

## More

- `RESEARCH.md` — why screen streaming was left out, service/anti-bypass model, AnyDesk mechanics.
- `deploy/windows-quickstart.txt` — the same Windows steps as a plain text file, shipped in the zip.
- `agent/guardian.example.json` — every config field with defaults.
