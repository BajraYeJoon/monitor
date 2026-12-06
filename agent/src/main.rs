use guardian::block;
use guardian::browser;
use guardian::cloud;
use guardian::config::Config;
use guardian::notify;
use guardian::session;
use guardian::store::{self, Event, Store};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let mut args: Vec<String> = std::env::args().skip(1).collect();

    // Global flag: `guardian --config /etc/guardian/guardian.json status`
    let mut config_path: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--config" || args[index] == "-c" {
            if index + 1 < args.len() {
                config_path = Some(PathBuf::from(args.remove(index + 1)));
                args.remove(index);
                continue;
            }
        }
        index += 1;
    }

    let (cfg, loaded) = Config::load(config_path.as_deref());
    let command = args.first().map(String::as_str).unwrap_or("help");

    match command {
        "run" => cmd_run(&cfg, args.iter().any(|a| a == "--once")),
        "status" => cmd_status(&cfg, loaded.as_deref()),
        "history" | "export" => cmd_history(&cfg, &args[1..]),
        "block" => cmd_block(&cfg, loaded, &args[1..]),
        "session" => cmd_session(&cfg, &args[1..]),
        "version" | "--version" => {
            println!("guardian {}", VERSION);
            0
        }
        "help" | "--help" | "-h" => {
            print_help();
            0
        }
        other => {
            eprintln!("guardian: unknown command {:?}\n", other);
            print_help();
            2
        }
    }
}

fn print_help() {
    println!(
        "guardian {VERSION} — parental browsing journal + site blocker

USAGE
  guardian [--config PATH] <command>

COMMANDS
  run [--once]              Resident loop. `--once` collects one batch and exits (cron mode).
  status                    Device id, session, blocklist and queue state.
  history [options]         Print the local timeline (default: last 24h).
      --since 7d            Any duration: 30m, 24h, 7d.
      --blocked             Only blocked hits.
      --limit N             Show the newest N events (default 500, --all for everything).
      --html out.html       Write a static timeline instead of printing.
  block list                Show the configured blocklist.
  block add <domain...>     Add domains, save config, apply to the hosts file.
  block remove <domain...>  Remove domains and re-apply.
  block apply               Re-apply the hosts file (needs root / Administrator).
  block clear               Remove the blocklist from the hosts file (needs root).
  block test <url...>       Explain whether a URL is blocked.
  session request --for 45m [--note \"homework\"]
                            Parent asks for a time-boxed window.
  session accept            Child accepts the pending request (the AnyDesk 'Accept').
  session end               Parent ends the window early.
  session status            Current window state.

FILES
  config   ./guardian.json, ~/.config/guardian/guardian.json or $GUARDIAN_CONFIG
  data     journal.jsonl, pending.jsonl, session.json, watermarks.json, guardian.log
  cloud    optional: set sync=true + convexUrl + convexKey in the config
"
    );
}

// ---------------------------------------------------------------------------
// run
// ---------------------------------------------------------------------------

fn cmd_run(cfg: &Config, once: bool) -> i32 {
    let store = match Store::open(Path::new(&cfg.data_dir)) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("guardian: cannot open {}: {}", cfg.data_dir, e);
            return 1;
        }
    };

    // The remote dashboard may change the blocklist and scan interval at runtime, so the loop
    // works on a mutable copy instead of the loaded config.
    let mut live = cfg.clone();

    let mut state = store.state();
    if state.device_id.is_empty() {
        state.device_id = make_device_id(&cfg.device_name);
    }
    state.agent_version = VERSION.to_string();
    store.save_state(&state);

    // Enforcement is not optional: a monitor that only watches is useless.
    if !cfg.blocked_domains.is_empty() {
        match block::apply(cfg, &cfg.blocked_domains) {
            Ok(message) => store.log(&message),
            Err(e) => {
                eprintln!("guardian: blocklist: {}", e);
                store.log(&format!("blocklist error: {}", e));
            }
        }
    }

    let client = cloud::Client::new(cfg, &state.device_id);
    if once {
        let active = session::is_active(Path::new(&cfg.data_dir));
        collect_once(cfg, &store, client.as_ref());
        send_heartbeat(cfg, &store, client.as_ref(), active, false);
        if let Some(client) = client.as_ref() {
            poll_remote_session(cfg, &store, client, active);
        }
        println!(
            "collected: {} total events, {} queued, sync {}",
            store.state().total_events,
            store.pending_count(),
            if client.is_some() { "on" } else { "off" }
        );
        return 0;
    }

    println!(
        "guardian {} running: device={} sync={} data={} log={}/guardian.log",
        VERSION,
        state.device_id,
        client.is_some(),
        cfg.data_dir,
        cfg.data_dir
    );
    store.log("agent started");

    let mut next_collect = Instant::now();
    let mut next_beat = Instant::now();
    let mut next_poll = Instant::now() + Duration::from_secs(5);
    let mut was_active = session::is_active(Path::new(&cfg.data_dir));
    let mut paused = false;
    let mut paused_logged = false;
    let mut control_rev = -1i64;
    let mut next_control = Instant::now();

    loop {
        let now = Instant::now();
        let active = session::is_active(Path::new(&cfg.data_dir));

        if now >= next_control {
            if let Some(client) = client.as_ref() {
                apply_control(client, &store, &mut live, &mut control_rev, &mut paused);
            }
            next_control = now + Duration::from_secs(live.session_poll_seconds.max(5));
        }

        if active != was_active {
            if active {
                let minutes = session::remaining_ms(Path::new(&cfg.data_dir)) / 60_000;
                notify::send(
                    cfg.notify,
                    "Guardian",
                    &format!("Monitoring is ON for {} more minutes", minutes),
                );
            } else {
                notify::send(cfg.notify, "Guardian", "Monitoring session ended");
            }
            was_active = active;
            next_collect = now;
        }

        if now >= next_collect {
            if paused {
                if !paused_logged {
                    store.log("collection paused from dashboard");
                    paused_logged = true;
                }
                next_collect = now + Duration::from_secs(live.collect_seconds.max(3));
            } else {
                paused_logged = false;
                let events = collect_once(&live, &store, client.as_ref());
                println!(
                    "[{}] {}",
                    chrono::Local::now().format("%H:%M:%S"),
                    scan_line(&events)
                );
                let seconds = if active {
                    live.session_collect_seconds
                } else {
                    live.collect_seconds
                }
                .max(3);
                next_collect = now + Duration::from_secs(seconds);
            }
        }

        if now >= next_beat {
            send_heartbeat(&live, &store, client.as_ref(), active, paused);
            next_beat = now + Duration::from_secs(live.heartbeat_seconds.max(30));
        }

        if now >= next_poll {
            if let Some(client) = client.as_ref() {
                poll_remote_session(&live, &store, client, active);
            }
            next_poll = now + Duration::from_secs(live.session_poll_seconds.max(5));
        }

        std::thread::sleep(Duration::from_millis(500));
    }
}

fn collect_once(
    cfg: &Config,
    store: &Store,
    client: Option<&cloud::Client>,
) -> Vec<Event> {
    let marks = store.watermarks();
    let (mut events, new_marks, warnings) =
        browser::collect_in_home(&cfg.resolved_home(), &marks, &cfg.ignore_domains);

    for warning in warnings.iter().take(4) {
        store.log(&format!("collect: {}", warning));
    }
    if new_marks != marks {
        store.save_watermarks(&new_marks);
    }
    for event in events.iter_mut() {
        event.blocked = block::is_blocked(&event.domain, &cfg.blocked_domains);
    }
    if let Err(e) = store.append_events(&events) {
        store.log(&format!("append failed: {}", e));
        return Vec::new();
    }
    store.log(&scan_line(&events));

    // Liveness marker: updated on every scan, even when there is nothing new.
    let mut state = store.state();
    state.last_collect_ts = store::now_ms();
    store.save_state(&state);

    // Upload even when no new visits exist: a previous attempt may have failed.
    if let Some(client) = client {
        let pending = store.pending();
        if !pending.is_empty() {
            match client.ingest(&pending) {
                Ok(count) => {
                    store.clear_pending();
                    store.log(&format!("uploaded {} events", count));
                }
                Err(e) => store.log(&format!("upload failed, {} queued: {}", pending.len(), e)),
            }
        }
    }

    events
}

/// One readable line for the terminal and the log: what was picked up, and what was blocked.
fn scan_line(events: &[Event]) -> String {
    if events.is_empty() {
        return "scan: 0 new visits".to_string();
    }
    let shown: Vec<String> = events
        .iter()
        .take(6)
        .map(|event| {
            if event.blocked {
                format!("{} [blocked]", event.domain)
            } else {
                event.domain.clone()
            }
        })
        .collect();
    let more = if events.len() > 6 {
        format!(" +{} more", events.len() - 6)
    } else {
        String::new()
    };
    format!(
        "scan: {} new visit(s): {}{}",
        events.len(),
        shown.join(", "),
        more
    )
}

/// Apply a changed row from the dashboard. Guarded by `revision`, so the 15 s poll is cheap and
/// never rewrites the hosts file unless the parent actually changed something.
fn apply_control(
    client: &cloud::Client,
    store: &Store,
    live: &mut Config,
    revision: &mut i64,
    paused: &mut bool,
) {
    match client.control() {
        Ok(remote) => {
            if remote.revision == *revision {
                return;
            }
            *revision = remote.revision;
            *paused = remote.paused;
            if let Some(seconds) = remote.collect_seconds {
                live.collect_seconds = seconds.clamp(3, 3600);
            }
            if let Some(domains) = remote.blocked_domains {
                let clean: Vec<String> = domains
                    .iter()
                    .filter_map(|domain| block::normalize(domain))
                    .collect();
                if clean != live.blocked_domains {
                    live.blocked_domains = clean;
                    match block::apply(live, &live.blocked_domains) {
                        Ok(message) => store.log(&format!("control: {}", message)),
                        Err(e) => store.log(&format!("control: blocklist not applied: {}", e)),
                    }
                }
            }
            store.log(&format!(
                "control: rev {} paused={} blocked={}",
                *revision,
                *paused,
                live.blocked_domains.len()
            ));
        }
        Err(e) => store.log(&format!("control poll failed: {}", e)),
    }
}

fn send_heartbeat(
    cfg: &Config,
    store: &Store,
    client: Option<&cloud::Client>,
    active: bool,
    paused: bool,
) {
    let Some(client) = client else { return };
    let state = store.state();
    let payload = serde_json::json!({
        "deviceId": state.device_id,
        "name": cfg.device_name,
        "platform": std::env::consts::OS,
        "agentVersion": VERSION,
        "lastSeen": store::now_ms(),
        "sessionActive": active,
        "paused": paused,
        "blockedHosts": cfg.blocked_domains.len(),
        "totalEvents": state.total_events,
    });
    if let Err(e) = client.heartbeat(payload) {
        store.log(&format!("heartbeat failed: {}", e));
    }
}


fn poll_remote_session(
    cfg: &Config,
    store: &Store,
    client: &cloud::Client,
    active: bool,
) {
    if active {
        return;
    }
    let remote = match client.pending_session() {
        Ok(Some(remote)) => remote,
        Ok(None) => return,
        Err(e) => {
            store.log(&format!("session poll failed: {}", e));
            return;
        }
    };
    if remote.status != session::PENDING {
        return;
    }

    let mut state = store.state();
    if remote.id == state.last_session_id {
        return;
    }

    let dir = Path::new(&cfg.data_dir);
    let body = format!(
        "Parent requested {} minutes of browsing visibility.{}",
        remote.minutes,
        if remote.note.is_empty() {
            String::new()
        } else {
            format!("\n\nNote: {}", remote.note)
        }
    );
    notify::send(cfg.notify, "Guardian", &body);

    match notify::ask("Guardian monitoring", &body) {
        Some(true) => {
            let _ = session::request(dir, remote.minutes, &remote.note);
            match session::accept(dir) {
                Ok(session) => {
                    let _ = client.ack_session(&remote.id, true);
                    notify::send(
                        cfg.notify,
                        "Guardian",
                        &format!("Monitoring is ON for {} minutes", session.minutes),
                    );
                }
                Err(e) => store.log(&format!("remote accept failed: {}", e)),
            }
        }
        Some(false) => {
            let _ = client.ack_session(&remote.id, false);
        }
        None => {
            // No dialog tool on this desktop: leave a pending session that the child accepts
            // from a terminal. This is still an explicit consent step.
            let mut pending = session::load(dir);
            pending.id = remote.id.clone();
            pending.status = session::PENDING.to_string();
            pending.minutes = remote.minutes;
            pending.note = remote.note.clone();
            pending.requested_at = store::now_ms();
            pending.accepted_at = 0;
            pending.ends_at = 0;
            let _ = session::save(dir, &pending);
            notify::send(
                cfg.notify,
                "Guardian",
                "Open a terminal and run: guardian session accept",
            );
        }
    }

    state.last_session_id = remote.id;
    store.save_state(&state);
}

// ---------------------------------------------------------------------------
// status
// ---------------------------------------------------------------------------

fn cmd_status(cfg: &Config, config_path: Option<&Path>) -> i32 {
    let store = Store::open(Path::new(&cfg.data_dir));
    let state = store.as_ref().map(|s| s.state()).unwrap_or_default();
    let pending = store.as_ref().map(|s| s.pending_count()).unwrap_or(0);
    let session = session::load(Path::new(&cfg.data_dir));

    let session_line = match session.status.as_str() {
        "" => "none".to_string(),
        session::ACTIVE => format!(
            "active, {} min left",
            session::remaining_ms(Path::new(&cfg.data_dir)) / 60_000
        ),
        other => other.to_string(),
    };

    println!(
        "device      {} ({})",
        cfg.device_name,
        if state.device_id.is_empty() {
            "unpaired"
        } else {
            state.device_id.as_str()
        }
    );
    println!(
        "config      {}",
        config_path
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "built-in defaults".to_string())
    );
    println!("data        {}", cfg.data_dir);
    println!(
        "sync        {}",
        if cfg.sync && !cfg.convex_url.is_empty() {
            format!("on -> {}", cfg.convex_url)
        } else {
            "off (local only)".to_string()
        }
    );
    println!("session     {}", session_line);
    println!(
        "blocklist   {} domains -> {}",
        cfg.blocked_domains.len(),
        cfg.hosts_path
    );
    println!(
        "events      {} total, last {}",
        state.total_events,
        if state.last_event_ts == 0 {
            "never".to_string()
        } else {
            fmt_ts(state.last_event_ts, "%F %T")
        }
    );
    println!(
        "last scan   {}",
        if state.last_collect_ts == 0 {
            "never".to_string()
        } else {
            fmt_ts(state.last_collect_ts, "%F %T")
        }
    );
    println!("pending     {} events waiting for upload", pending);
    println!("log         {}/guardian.log", cfg.data_dir);
    0
}

// ---------------------------------------------------------------------------
// history / export
// ---------------------------------------------------------------------------

fn cmd_history(cfg: &Config, args: &[String]) -> i32 {
    let mut since_ms = store::now_ms() - 24 * 60 * 60 * 1000;
    let mut html: Option<String> = None;
    let mut blocked_only = false;
    let mut limit: usize = 500;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--since" | "-s" if index + 1 < args.len() => {
                let minutes = parse_duration(&args[index + 1]).unwrap_or(24 * 60);
                since_ms = store::now_ms() - (minutes as i64) * 60_000;
                index += 2;
            }
            "--html" if index + 1 < args.len() => {
                html = Some(args[index + 1].clone());
                index += 2;
            }
            "--limit" if index + 1 < args.len() => {
                limit = args[index + 1].parse().unwrap_or(500);
                index += 2;
            }
            "--all" => {
                limit = usize::MAX;
                index += 1;
            }
            "--blocked" => {
                blocked_only = true;
                index += 1;
            }
            _ => index += 1,
        }
    }

    let store = match Store::open(Path::new(&cfg.data_dir)) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("guardian: {}", e);
            return 1;
        }
    };

    let mut events: Vec<Event> = store
        .journal()
        .into_iter()
        .filter(|e| e.ts >= since_ms && (!blocked_only || e.blocked))
        .collect();
    if events.len() > limit {
        events = events.split_off(events.len() - limit);
    }

    match html {
        Some(path) => {
            let document = render_html(&events, since_ms);
            if let Err(e) = std::fs::write(&path, document) {
                eprintln!("guardian: write {}: {}", path, e);
                return 1;
            }
            println!("wrote {} events to {}", events.len(), path);
        }
        None => print_timeline(&events),
    }
    0
}

fn print_timeline(events: &[Event]) {
    if events.is_empty() {
        println!("no events in this window");
        return;
    }
    let mut current_day = String::new();
    for event in events {
        let day = fmt_ts(event.ts, "%F");
        if day != current_day {
            println!("\n{}", day);
            current_day = day;
        }
        let title: String = event.title.chars().take(60).collect();
        println!(
            "  {}  {:<28} {}{}",
            fmt_ts(event.ts, "%H:%M"),
            truncate(&event.domain, 28),
            if event.blocked { "[BLOCKED] " } else { "" },
            title
        );
    }
    println!("\n{} events", events.len());
}

fn render_html(events: &[Event], since_ms: i64) -> String {
    let mut rows = String::new();
    for event in events {
        rows.push_str(&format!(
            "<tr class=\"{}\"><td>{}</td><td>{}</td><td><a href=\"{}\" rel=\"noreferrer noopener\">{}</a></td><td>{}</td><td>{}</td></tr>\n",
            if event.blocked { "blocked" } else { "" },
            fmt_ts(event.ts, "%F %H:%M"),
            escape(&event.domain),
            escape(&event.url),
            escape(&event.title),
            escape(&event.browser),
            if event.blocked { "blocked" } else { "" }
        ));
    }
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Guardian timeline</title>\
<style>body{{font:14px/1.45 system-ui,sans-serif;margin:32px;color:#111}}\
h1{{font-size:18px;font-weight:600}}p{{color:#666}}\
table{{border-collapse:collapse;width:100%}}th,td{{text-align:left;padding:6px 10px;border-bottom:1px solid #eee}}\
tr.blocked td{{background:#fff1f1}}td:nth-child(1){{white-space:nowrap;color:#555}}\
a{{color:#0645ad;text-decoration:none}}a:hover{{text-decoration:underline}}</style></head><body>\
<h1>Guardian timeline</h1><p>{} events since {}</p>\
<table><thead><tr><th>Time</th><th>Domain</th><th>Page</th><th>Browser</th><th>Status</th></tr></thead>\
<tbody>{}</tbody></table></body></html>\n",
        events.len(),
        fmt_ts(since_ms, "%F %H:%M"),
        rows
    )
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_string()
    } else {
        let mut out: String = value.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn fmt_ts(ms: i64, format: &str) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format(format).to_string())
        .unwrap_or_default()
}

fn parse_duration(raw: &str) -> Option<u64> {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty() {
        return None;
    }
    let (number, unit) = match value.char_indices().last() {
        Some((index, ch)) if ch.is_alphabetic() => (value[..index].parse::<u64>().ok()?, Some(ch)),
        _ => (value.parse::<u64>().ok()?, None),
    };
    let minutes = match unit {
        Some('m') => number,
        Some('h') | None => number * 60,
        Some('d') => number * 1440,
        Some('s') => number / 60,
        _ => return None,
    };
    (minutes > 0).then_some(minutes)
}

// ---------------------------------------------------------------------------
// block
// ---------------------------------------------------------------------------

fn cmd_block(cfg: &Config, config_path: Option<PathBuf>, args: &[String]) -> i32 {
    match args.first().map(String::as_str).unwrap_or("list") {
        "list" => {
            let mut domains: Vec<String> = cfg
                .blocked_domains
                .iter()
                .filter_map(|d| block::normalize(d))
                .collect();
            domains.sort();
            domains.dedup();
            for domain in &domains {
                println!("{}", domain);
            }
            println!("\n{} domains -> {}", domains.len(), cfg.hosts_path);
            0
        }
        "add" => {
            let mut cfg = cfg.clone();
            for raw in &args[1..] {
                match block::normalize(raw) {
                    Some(domain) => {
                        let exists = cfg
                            .blocked_domains
                            .iter()
                            .any(|d| block::normalize(d).as_deref() == Some(domain.as_str()));
                        if !exists {
                            cfg.blocked_domains.push(domain);
                        }
                    }
                    None => eprintln!("guardian: ignoring invalid domain {:?}", raw),
                }
            }
            persist(&cfg, &config_path);
            report_apply(&cfg)
        }
        "remove" => {
            let mut cfg = cfg.clone();
            let removals: Vec<String> = args[1..]
                .iter()
                .filter_map(|raw| block::normalize(raw))
                .collect();
            cfg.blocked_domains.retain(|existing| {
                let normalized = block::normalize(existing);
                !removals.iter().any(|r| Some(r.as_str()) == normalized.as_deref())
            });
            persist(&cfg, &config_path);
            report_apply(&cfg)
        }
        "apply" => report_apply(cfg),
        "clear" => match block::clear(cfg) {
            Ok(message) => {
                println!("{}", message);
                0
            }
            Err(e) => {
                eprintln!("{}", e);
                1
            }
        },
        "test" => {
            for raw in &args[1..] {
                match block::normalize(raw) {
                    Some(domain) => println!(
                        "{}  {}",
                        if block::is_blocked(&domain, &cfg.blocked_domains) {
                            "BLOCKED"
                        } else {
                            "allowed"
                        },
                        domain
                    ),
                    None => println!("invalid  {}", raw),
                }
            }
            0
        }
        other => {
            eprintln!("guardian: unknown block command {:?}", other);
            2
        }
    }
}

fn report_apply(cfg: &Config) -> i32 {
    match block::apply(cfg, &cfg.blocked_domains) {
        Ok(message) => {
            println!("{}", message);
            0
        }
        Err(e) => {
            eprintln!("{}", e);
            1
        }
    }
}

fn persist(cfg: &Config, path: &Option<PathBuf>) {
    let target = path
        .clone()
        .unwrap_or_else(|| PathBuf::from("guardian.json"));
    match serde_json::to_string_pretty(cfg) {
        Ok(text) => match std::fs::write(&target, text) {
            Ok(()) => println!("saved {}", target.display()),
            Err(e) => eprintln!("guardian: cannot save {}: {}", target.display(), e),
        },
        Err(e) => eprintln!("guardian: {}", e),
    }
}

// ---------------------------------------------------------------------------
// session
// ---------------------------------------------------------------------------

fn cmd_session(cfg: &Config, args: &[String]) -> i32 {
    let dir = Path::new(&cfg.data_dir);
    match args.first().map(String::as_str).unwrap_or("status") {
        "request" => {
            let mut minutes = 30u64;
            let mut note = String::new();
            let mut index = 1;
            while index < args.len() {
                match args[index].as_str() {
                    "--for" | "-f" if index + 1 < args.len() => {
                        minutes = parse_duration(&args[index + 1]).unwrap_or(30);
                        index += 2;
                    }
                    "--note" | "-n" if index + 1 < args.len() => {
                        note = args[index + 1].clone();
                        index += 2;
                    }
                    _ => index += 1,
                }
            }
            match session::request(dir, minutes, &note) {
                Ok(session) => {
                    notify::send(
                        cfg.notify,
                        "Guardian",
                        &format!(
                            "Parent wants {} minutes of visibility. Run: guardian session accept",
                            session.minutes
                        ),
                    );
                    println!(
                        "pending: {} minutes requested (id {}). Accept: guardian session accept",
                        session.minutes, session.id
                    );
                    0
                }
                Err(e) => {
                    eprintln!("guardian: {}", e);
                    1
                }
            }
        }
        "accept" => match session::accept(dir) {
            Ok(session) => {
                if let Some(client) = cloud_client(cfg) {
                    let _ = client.ack_session(&session.id, true);
                }
                notify::send(
                    cfg.notify,
                    "Guardian",
                    &format!("Monitoring is ON for {} minutes", session.minutes),
                );
                println!(
                    "session active: {} minutes, until {}",
                    session.minutes,
                    fmt_ts(session.ends_at, "%F %T")
                );
                0
            }
            Err(e) => {
                eprintln!("guardian: {}", e);
                1
            }
        },
        "end" => match session::end(dir) {
            Ok(_) => {
                if let Some(client) = cloud_client(cfg) {
                    let current = session::load(dir);
                    let _ = client.ack_session(&current.id, false);
                }
                notify::send(cfg.notify, "Guardian", "Monitoring session ended");
                println!("session ended");
                0
            }
            Err(e) => {
                eprintln!("guardian: {}", e);
                1
            }
        },
        "status" => {
            let session = session::load(dir);
            if session.status.is_empty() {
                println!("no session");
            } else {
                let left = session::remaining_ms(dir) / 60_000;
                println!(
                    "{} — {} min{}",
                    session.status,
                    if session.status == session::ACTIVE {
                        left
                    } else {
                        session.minutes as i64
                    },
                    if session.status == session::ACTIVE {
                        " left"
                    } else {
                        ""
                    }
                );
            }
            0
        }
        other => {
            eprintln!("guardian: unknown session command {:?}", other);
            2
        }
    }
}

fn cloud_client(cfg: &Config) -> Option<cloud::Client> {
    let store = Store::open(Path::new(&cfg.data_dir)).ok()?;
    let state = store.state();
    cloud::Client::new(cfg, &state.device_id)
}

fn make_device_id(name: &str) -> String {
    let slug: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{:x}", slug.trim_matches('-'), nanos % 0xff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("45m"), Some(45));
        assert_eq!(parse_duration("2h"), Some(120));
        assert_eq!(parse_duration("7d"), Some(10_080));
        assert_eq!(parse_duration("30"), Some(1800));
        assert_eq!(parse_duration("nope"), None);
    }
}
