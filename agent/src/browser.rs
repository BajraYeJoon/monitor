use crate::block;
use crate::config::home_dir;
use crate::store::Event;
use rusqlite::params;
use rusqlite::Connection;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Never pull a whole year of history in one tick.
const ROWS_PER_RUN: i64 = 500;

/// Reads Chrome/Edge/Brave/Chromium and Firefox history, without touching the live database.
/// Watermark = last `visits.id` / `moz_historyvisits.id` seen, because timestamps collide and
/// back-dated syncs lose rows.
pub fn collect_in_home(
    home: &Path,
    watermarks: &HashMap<String, i64>,
    ignore: &[String],
) -> (Vec<Event>, HashMap<String, i64>, Vec<String>) {
    let mut events = Vec::new();
    let mut marks = watermarks.clone();
    let mut warnings = Vec::new();

    for profile in chromium_profiles(home) {
        match read_chromium(&profile, &marks, ignore) {
            Ok((found, last_id)) => {
                if last_id > 0 {
                    marks.insert(profile_key("chromium", &profile), last_id);
                }
                events.extend(found);
            }
            Err(e) => warnings.push(format!("chromium {}: {}", profile.display(), e)),
        }
    }

    for profile in firefox_profiles(home) {
        match read_firefox(&profile, &marks, ignore) {
            Ok((found, last_id)) => {
                if last_id > 0 {
                    marks.insert(profile_key("firefox", &profile), last_id);
                }
                events.extend(found);
            }
            Err(e) => warnings.push(format!("firefox {}: {}", profile.display(), e)),
        }
    }

    events.sort_by_key(|e| e.ts);
    (events, marks, warnings)
}

pub fn collect(
    watermarks: &HashMap<String, i64>,
    ignore: &[String],
) -> (Vec<Event>, HashMap<String, i64>, Vec<String>) {
    collect_in_home(&home_dir(), watermarks, ignore)
}

fn read_chromium(
    profile: &Path,
    marks: &HashMap<String, i64>,
    ignore: &[String],
) -> Result<(Vec<Event>, i64), String> {
    let key = profile_key("chromium", profile);
    let since = marks.get(&key).copied().unwrap_or(0);
    let tmp = temp_dir("chromium")?;
    let db = tmp.join("History");
    copy_db(&profile.join("History"), &db)?;

    let result = (|| -> Result<(Vec<Event>, i64), String> {
        let conn = Connection::open(&db).map_err(|e| e.to_string())?;
        // First ever scan: take the *newest* rows, not the oldest. A large existing history
        // would otherwise keep the agent busy replaying old visits and today's browsing
        // would not show up for a long time.
        let floor = if since > 0 {
            since
        } else {
            let newest: i64 = conn
                .query_row("SELECT COALESCE(MAX(id), 0) FROM visits", [], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            (newest - ROWS_PER_RUN).max(0)
        };
        let mut stmt = conn
            .prepare(
                "SELECT v.id, v.visit_time, u.url, COALESCE(u.title, '') \
                 FROM visits v JOIN urls u ON u.id = v.url \
                 WHERE v.id > ?1 ORDER BY v.id ASC LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![floor, ROWS_PER_RUN], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;

        let mut events = Vec::new();
        let mut last_id = since;
        for row in rows {
            let (id, chrome_time, url, title) = row.map_err(|e| e.to_string())?;
            last_id = last_id.max(id);
            // Chrome/WebKit epoch: microseconds since 1601-01-01 UTC.
            let ts = chrome_time / 1000 - 11_644_473_600_000;
            if let Some(event) = build_event("chromium", profile, id, ts, &url, &title, ignore) {
                events.push(event);
            }
        }
        Ok((events, last_id))
    })();

    let _ = fs::remove_dir_all(&tmp);
    result
}

fn read_firefox(
    profile: &Path,
    marks: &HashMap<String, i64>,
    ignore: &[String],
) -> Result<(Vec<Event>, i64), String> {
    let key = profile_key("firefox", profile);
    let since = marks.get(&key).copied().unwrap_or(0);
    let tmp = temp_dir("firefox")?;
    let db = tmp.join("places.sqlite");
    copy_db(&profile.join("places.sqlite"), &db)?;

    let result = (|| -> Result<(Vec<Event>, i64), String> {
        let conn = Connection::open(&db).map_err(|e| e.to_string())?;
        let floor = if since > 0 {
            since
        } else {
            let newest: i64 = conn
                .query_row("SELECT COALESCE(MAX(id), 0) FROM moz_historyvisits", [], |row| {
                    row.get(0)
                })
                .map_err(|e| e.to_string())?;
            (newest - ROWS_PER_RUN).max(0)
        };
        let mut stmt = conn
            .prepare(
                "SELECT v.id, v.visit_date, p.url, COALESCE(p.title, '') \
                 FROM moz_historyvisits v JOIN moz_places p ON p.id = v.place_id \
                 WHERE v.id > ?1 ORDER BY v.id ASC LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![floor, ROWS_PER_RUN], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?;

        let mut events = Vec::new();
        let mut last_id = since;
        for row in rows {
            let (id, firefox_time, url, title) = row.map_err(|e| e.to_string())?;
            last_id = last_id.max(id);
            // Firefox PRTime: microseconds since the Unix epoch.
            let ts = firefox_time / 1000;
            if let Some(event) = build_event("firefox", profile, id, ts, &url, &title, ignore) {
                events.push(event);
            }
        }
        Ok((events, last_id))
    })();

    let _ = fs::remove_dir_all(&tmp);
    result
}

fn build_event(
    browser: &str,
    profile: &Path,
    row_id: i64,
    ts: i64,
    url: &str,
    title: &str,
    ignore: &[String],
) -> Option<Event> {
    if ts <= 0 {
        return None;
    }
    let domain = domain_of(url)?;
    if block::is_blocked(&domain, ignore) {
        return None;
    }
    Some(Event {
        id: format!(
            "{}:{:x}:{}",
            browser,
            fnv1a(&profile.display().to_string()),
            row_id
        ),
        ts,
        url: sanitize(url, 2000),
        title: sanitize(title, 300),
        domain,
        browser: browser.to_string(),
        blocked: false,
    })
}

/// Only real web pages. chrome://, file://, about:blank and extension pages are noise.
pub fn domain_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let host = rest
        .split(['/', '?', '#'])
        .next()?
        .rsplit('@')
        .next()?
        .split(':')
        .next()?
        .trim_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() || host.contains(' ') || !host.contains('.') {
        return None;
    }
    Some(host)
}

fn chromium_profiles(home: &Path) -> Vec<PathBuf> {
    let mut bases = Vec::new();

    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local);
            bases.push(base.join("Google/Chrome/User Data"));
            bases.push(base.join("Microsoft/Edge/User Data"));
            bases.push(base.join("Chromium/User Data"));
            bases.push(base.join("BraveSoftware/Brave-Browser/User Data"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        let support = home.join("Library/Application Support");
        bases.push(support.join("Google/Chrome"));
        bases.push(support.join("Microsoft Edge"));
        bases.push(support.join("Chromium"));
        bases.push(support.join("BraveSoftware/Brave-Browser"));
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        bases.push(config.join("google-chrome"));
        bases.push(config.join("chromium"));
        bases.push(config.join("microsoft-edge"));
        bases.push(config.join("BraveSoftware/Brave-Browser"));
        // Flatpak and Snap installs keep their own profile trees.
        bases.push(home.join(".var/app/com.google.Chrome/config/google-chrome"));
        bases.push(home.join(".var/app/org.chromium.Chromium/config/chromium"));
        bases.push(home.join(".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser"));
        bases.push(home.join("snap/chromium/common/chromium"));
    }

    let mut profiles = Vec::new();
    for base in bases {
        if !base.is_dir() {
            continue;
        }
        if base.join("History").is_file() {
            profiles.push(base.clone());
        }
        if let Ok(entries) = fs::read_dir(&base) {
            for entry in entries.flatten() {
                let dir = entry.path();
                if dir.is_dir() && dir.join("History").is_file() {
                    profiles.push(dir);
                }
            }
        }
    }
    profiles
}

fn firefox_profiles(home: &Path) -> Vec<PathBuf> {
    let mut bases = Vec::new();

    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            bases.push(PathBuf::from(appdata).join("Mozilla/Firefox/Profiles"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        bases.push(home.join("Library/Application Support/Firefox/Profiles"));
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        bases.push(home.join(".mozilla/firefox"));
        bases.push(home.join("snap/firefox/common/.mozilla/firefox"));
        bases.push(home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"));
    }

    let mut profiles = Vec::new();
    for base in bases {
        if !base.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&base) {
            for entry in entries.flatten() {
                let dir = entry.path();
                if dir.is_dir() && dir.join("places.sqlite").is_file() {
                    profiles.push(dir);
                }
            }
        }
    }
    profiles
}

/// Copy the database *and* its WAL/SHM sidecars: a lone `History` copy is missing the newest
/// visits that have not been checkpointed yet.
fn copy_db(src: &Path, dst: &Path) -> Result<(), String> {
    fs::copy(src, dst).map_err(|e| format!("copy {}: {}", src.display(), e))?;
    for suffix in ["-wal", "-shm"] {
        let from = sidecar(src, suffix);
        if from.is_file() {
            let _ = fs::copy(&from, sidecar(dst, suffix));
        }
    }
    Ok(())
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn temp_dir(tag: &str) -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("guardian-{}-{}-{}", tag, std::process::id(), nanos));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn profile_key(browser: &str, profile: &Path) -> String {
    format!("{}|{}", browser, profile.display())
}

fn fnv1a(value: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn sanitize(value: &str, max_chars: usize) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.chars().take(max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_parsing() {
        assert_eq!(
            domain_of("https://www.example.com/a?b=1").as_deref(),
            Some("www.example.com")
        );
        assert_eq!(domain_of("http://user:pw@example.com:8080/x").as_deref(), Some("example.com"));
        assert_eq!(domain_of("chrome://settings"), None);
        assert_eq!(domain_of("file:///etc/hosts"), None);
        assert_eq!(domain_of("about:blank"), None);
    }
}
