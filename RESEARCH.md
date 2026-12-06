# Feasibility research — Windows activity / screen / browser telemetry

Scope: the DESIGN.md pasted in chat on 2026-12-03 (Go agent + FFmpeg + PWA dashboard).
Every claim below is attached to the source that owns it. Numbers marked **(derived)** are
arithmetic on top of a cited figure — they are estimates, not measurements.

---

## 1. Screen capture on Windows

| Claim | Source |
| --- | --- |
| `ddagrab` exists since FFmpeg 6.0, uses the Desktop Duplication API, Windows 8+ 64-bit builds only. | [FFmpeg filter docs](https://ayosec.github.io/ffmpeg-filters-docs/8.0/Sources/Video/ddagrab.html), [PinballY notes](http://mjrnet.org/pinscape/downloads/PinballY/Help/CaptureFfmpegOptions.html) |
| `ddagrab` returns **D3D11 hardware frames only**; any software filter needs an explicit `hwdownload` (a GPU→CPU copy, i.e. the cost you were trying to avoid). | [FFmpeg filter docs](https://ayosec.github.io/ffmpeg-filters-docs/8.0/Sources/Video/ddagrab.html) |
| Direct GPU→encoder path works: `ddagrab` + `h264_nvenc` / `h264_amf`; Intel QSV needs `hwmap=derive_device=qsv`. | [FFmpeg Capture/Desktop wiki](https://trac.ffmpeg.org/wiki/Capture/Desktop) |
| `ddagrab` can only capture within **one monitor's bounds**; `gdigrab` can span multiple monitors. | [PinballY notes](http://mjrnet.org/pinscape/downloads/PinballY/Help/CaptureFfmpegOptions.html) |
| Duplication dies with `DXGI_ERROR_ACCESS_LOST` on desktop switch, mode change, DWM on/off, or full-screen app; the interface must be released and recreated. | [IDXGIOutputDuplication::AcquireNextFrame](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/nf-dxgi1_2-idxgioutputduplication-acquirenextframe) |
| Duplication "provides protection against accessing protected video content" — DRM/streaming surfaces come back black. | [Desktop Duplication (driver docs)](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/desktop-duplication-api) |
| Any window can opt out of capture entirely via `WDA_EXCLUDEFROMCAPTURE` (Windows 10 2004+); the window is simply absent from the captured image. | [SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity) |
| The modern `Windows.Graphics.Capture` API draws a system yellow border and requires a picker UI — not drop-in for silent continuous recording. | [Screen capture (Windows apps)](https://learn.microsoft.com/en-us/windows/apps/develop/media-authoring-processing/screen-capture) |

**Consequence.** Black/absent frames are the *normal*, documented behaviour for banking, DRM video,
and some password managers. This is not a bug to fix; it needs to be a visible "unavailable" state
in the timeline, otherwise it reads as a broken recorder.

## 2. "Tray-backed background service" is two incompatible things

| Claim | Source |
| --- | --- |
| Services run in Terminal Services **session 0**, which "does not support processes that interact with the user". | [Service Changes for Windows Vista](https://learn.microsoft.com/en-us/windows/win32/services/service-changes-for-windows-vista) |
| A service cannot capture the interactive desktop; capture must run inside the active user session. | [Microsoft Q&A](https://learn.microsoft.com/en-us/answers/questions/5875437/screen-recording-from-a-windows-service-which-is-r) |
| In session 0, `EnumWindows` / `GetForegroundWindow` / `PrintWindow` "silently return empty results". | [cua diagnostics.rs](https://github.com/trycua/cua/blob/cua-driver-rs-v0.36.0/libs/cua-driver/rust/crates/platform-windows/src/diagnostics.rs) |

**Consequence.** The agent must be a **per-user logon process** (Task Scheduler "at logon", or
Run key), not a Windows service. A service is only justified if you later add a privileged
updater — and then it must spawn work into the user session, not capture itself.

## 3. Browser history reading

| Claim | Source |
| --- | --- |
| `History` is locked while the browser is running; you must copy it out first. | [BrowserForensics](https://www.browserforensics.app/en/blog/chrome-history-file-locations) |
| Copying only `History` **loses the newest visits**: uncheckpointed rows live in `History-wal`, and a copy is only valid to its last checkpoint. Measured: 40 of 340 committed rows invisible. | [XERJ study](https://xerj.org/answers/full-text-search-browser-history) |
| Must copy `History`, `History-wal`, `History-shm` together, or use SQLite's backup API. | [BrowserForensics](https://www.browserforensics.app/en/blog/chrome-history-file-locations) |
| Schema: `urls(id,url,title,visit_count,typed_count,last_visit_time,hidden)`, `visits(id,url,visit_time,…)`, `keyword_search_terms(keyword_id,url_id,term,normalized_term)`. | [René Nyffenegger](https://renenyffenegger.ch/notes/development/web/browser/Chrome/user-data-directory/_profile/History/index), [annotated schema gist](https://gist.github.com/mootari/8ad87b5217897eb7859603396bd347bc) |
| Chromium is moving History to **exclusive locking** mode (WAL behind a feature flag). | [crbug 1153459](https://bugs.chromium.org/p/chromium/issues/detail?id=1153459) |
| Chrome timestamps are microseconds since **1601-01-01 UTC** (WebKit epoch), not Unix. | [BrowserForensics](https://www.browserforensics.app/en/blog/chrome-history-file-locations) |

**Consequence.** `keyword_search_terms` already contains the typed query — the design's
"parse `?q=` out of the URL" step is redundant and lossier. Watermark by **`visits.id`**, not by
timestamp; equal timestamps and back-dated syncs make time watermarks lose rows.

## 4. Security / signing guardrails

| Claim | Source |
| --- | --- |
| A **self-signed certificate behaves the same as no signature** for SmartScreen. | [Microsoft Learn: SmartScreen reputation](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation) |
| Self-signed certs "trigger a strong SmartScreen block for any user who hasn't manually installed the certificate as a trusted root" — dev/testing only. | [Microsoft Learn: code signing options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options) |
| OV certs are warned on first download until reputation accumulates; EV no longer bypasses. | [Distribution feature status](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/distribution-feature-status) |
| Locally compiled executables carry no Mark of the Web, so the download-reputation gate is not engaged. | [Windows unsigned-apps note](https://chrplr.github.io/note-about-windows-unsigned-apps) |

**Consequence.** The design's "self-signed cert in Trusted Root" gains nothing for SmartScreen.
If you build and run the binary on the target machine, SmartScreen is a non-issue anyway; the
real friction is Defender behaviour heuristics against a screen-capture/keylogger-shaped process.

## 5. PWA push

| Claim | Source |
| --- | --- |
| iOS/iPadOS **16.4+**, and only for web apps **added to the Home Screen**. | [WebKit blog](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados), [Apple docs](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers) |
| Permission requires a user gesture (a tap) — an automatic prompt is ignored. | [WebKit blog](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados) |
| Android, desktop, and macOS Safari need no install. | [MobiLoud](https://www.mobiloud.com/blog/pwa-push-notifications/) |

## 6. Size and bandwidth (the real constraint)

| Claim | Source |
| --- | --- |
| Typical H.264 **screen-recording** bitrate: 1080p ≈ 1.4–2.6 Mbps, 1440p ≈ 2.4–4.8 Mbps. | [smaller.video bitrate table](https://smaller.video/tools/video-bitrate-calculator) |
| Code editor with scrolling: 1.5–3 Mbps at 24–30 fps. | [smaller.video blog](https://smaller.video/blog/compressing-screen-recordings) |
| Constant bitrate burns bytes on static screens: 50,002 bytes/frame at 12 Mbps; the same footage re-encoded at CRF 23 was **98.5% smaller** at equal SSIM (0.970 vs 0.971). | [DEV measurement](https://dev.to/pm_cheng_3f36acecfb9c59f5/screen-recordings-get-fat-at-capture-time-50002-bytes-per-still-frame-at-constant-bitrate-77-4666) |
| 1080p30 continuous ≈ 5–10 MB/minute; 8-hour session ≈ 2–5 GB. | [DEV WebCodecs post](https://dev.to/siwetzhou/how-i-recorded-10-hours-of-my-screen-in-3-mb-using-webcodecs-41a) |

**Derived (8 h/day, CRF, 30 fps):**

| Mode | Bitrate | Per day | Per 30 days |
| --- | --- | --- | --- |
| 1080p30, static-ish UI | 1.5 Mbps | ~5 GB | ~150 GB |
| 1080p30, mixed work | 3 Mbps | ~10 GB | ~300 GB |
| 1440p30, mixed work | 5 Mbps | ~17 GB | ~500 GB |

At ~$0.015/GB-month that is ~$2–8/month to *store*. **Playback egress is the expensive half**:
watching 2 h/day at 5 Mbps is ~4.5 GB/day (~135 GB/month), which is why zero-egress object
storage matters more than cheap storage. (Gravity Index returned no catalog match for object
storage — no vendor recommended here.)

---

## 7. The AnyDesk connection model (what to copy, what to skip)

AnyDesk's actual flow, from its own docs:

1. Peer has a **9–10 digit ID or alias**; the caller types it into "Remote Address".
2. Either the remote user clicks **Accept** in a per-session prompt, *or* a previously set
   **Unattended Access password** is submitted (`echo <pw> | anydesk.exe <ID> --with-password`).
3. The Accept window also shows **permission profiles** — connect ≠ full control by default.
4. Interactive Access has three settings: **Always show** / **only when AnyDesk's window is open** /
   **Never** (password-only). This is the "on/off" surface the user is asking to replicate.

So AnyDesk's zero-config connectivity is not magic — it is (a) a rendezvous service that maps ID →
current address, and (b) a relay for symmetric NAT. Copying (a) is a few hundred lines. Copying (b)
(relay + codec + input injection) is the expensive 90% and monitoring does not need it.

**Session 0 / capture split** — Microsoft's own answer to "capture from a service":
> "Running the service under LocalSystem in Session 0 is fine for privileged work. But screen capture
> should not be done from there, because Session 0 cannot access the user's desktop… Keep your service
> in Session 0 (LocalSystem) for control, permissions, and lifecycle; run a separate component in the
> user session to do screen capture." — Microsoft Q&A, 2026

Supported pattern: LocalSystem service + per-session helper launched with `WTSQueryUserToken` +
`CreateProcessAsUser`, talking over a named pipe with an explicit SDDL. A standard user cannot stop a
LocalSystem service (needs admin), which is the actual anti-bypass property — not hiding the icon.

- https://support.anydesk.com/knowledge/interactive-access
- https://support.anydesk.com/knowledge/accepting-the-connection
- https://support.anydesk.com/docs/command-line-interface-for-windows
- https://learn.microsoft.com/en-us/answers/questions/5875437/screen-recording-from-a-windows-service-which-is-r

## 8. Convex free-tier math for this workload

Free/Starter allowance (per **team**, all projects summed): **1M function calls**, 1 GB DB I/O,
0.5 GB DB storage, 1 GB file storage, 1 GB egress, 20 action GB-hours per month. Free is a **hard
cap** (writes past it can fail); Starter is the same allowance but bills overage. Referrals give
**extra resources on top of the free plan** for up to 5 referred teams (marketed as "double your free
quota"), and only apply while you stay on free.

Critical billing rule: *"Explicit client calls, scheduled executions, **subscription updates**, and
file accesses count as function calls."* A live `useQuery` on a table that grows all day is a
per-update function-call meter.

Estimated for one child's laptop, batched:

| Stream | Raw volume | Batched calls/month |
|---|---|---|
| Heartbeat every 30 s | 86,400/mo | 86,400 (or 2,880 at 15 min) |
| URL events ~600/day | 18,000 rows | ~1,800 (batch of 10) |
| Foreground-window samples every 5 s | 518,400 rows/mo (~40 MB) | ~8,600 (batch of 60) |
| Parent reads history on demand | — | hundreds |
| **Total** | | **well under 1M calls** ✅ |

The binding constraint is **0.5 GB storage**, not function calls — and it is blown instantly if any
video or screenshot frames go into Convex. Keep frames out (or in a separate bucket) and rotate rows.

- https://docs.convex.dev/production/state/limits
- https://docs.convex.dev/dashboard/teams/teams
- https://www.convex.dev/pricing

## 9. Go vs Rust for a quiet Windows background agent

Measured, light-workload programs on Windows:

| | Go | Rust |
|---|---|---|
| Peak memory | ~6 MiB | ~4 MiB |
| Binary | ~2.7 MB | ~162 KB |
| Windows service API | `golang.org/x/sys/windows/svc` | `windows-rs` (more manual) |
| Cross-compile to win/amd64 | `GOOS=windows go build`, free | needs MSVC target toolchain |

Under load the gap widens (Go 82 MB vs Rust 38 MB baseline on a server benchmark), but this agent's
load is a few KB/s of JSON. A real Windows tray tool written in Rust idles at ~2.4 MB.

**The number that decides it**: if capture shells out to FFmpeg, FFmpeg's own working set (100–300 MB
while encoding) dwarfs the 2 MiB language difference. If capture is in-process periodic screenshots
(BitBlt / `Windows.Graphics.Capture` + JPEG), the whole agent stays single-digit MB in either language.

- https://github.com/JustInTheCode/LangPerformanceEval
- https://johal.in/rust-185-vs-go-124-vs-java-24
- https://medium.com/@lorenzo.pompili/why-i-built-nextm-a-1-mb-windows-task-manager-system-monitor-written-in-pure-rust-b277908b0083

---

## Open items this research did **not** settle

1. Actual bitrate on the specific laptop (measure a 5-minute CRF capture; the range above is broad).
2. Whether the target machine has an NVENC/AMF/QSV encoder, or falls back to `libx264` + `hwdownload`.
3. Whether the laptop is driven over RDP (duplication behaviour changes) or has a hybrid GPU.
4. Defender's real-world verdict on the built binary — needs an actual run, not a citation.
5. ~~Legal/consent position~~ — answered in grill round 1: parent/guardian monitoring their own
   minor children. Still: the child needs to be a **standard user account**, and every anti-bypass
   claim in this doc depends on that.
6. Whether the home router can do DNS filtering (decides whether site-blocking is done at the router
   or locally by the agent).
7. Cleanup path for the `WAL`/`-shm` copies and temp files once real browser history is read on the
   actual machine.
