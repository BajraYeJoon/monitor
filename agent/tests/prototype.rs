use guardian::browser;
use guardian::session;
use rusqlite::Connection;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

fn tmp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "guardian-test-{}-{}",
        tag,
        std::process::id() as u128 * 1000
            + std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos() as u128
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

// 2023-11-14 in Chrome's WebKit epoch (microseconds since 1601-01-01).
const CHROME_TS: i64 = 1_700_000_000_000_000 + 11_644_473_600_000_000;

#[test]
fn chromium_history_is_read_once_and_respects_ignore_list() {
    let home = tmp("chromium");
    let profile = home.join(".config/chromium/Default");
    fs::create_dir_all(&profile).unwrap();

    let db = profile.join("History");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER DEFAULT 0);
         CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO urls (id, url, title) VALUES (1, 'https://example.com/a', 'Example A')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO urls (id, url, title) VALUES (2, 'https://pornhub.com/x', 'NSFW page')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO urls (id, url, title) VALUES (3, 'https://quiet.example.org/', 'Ignored')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO visits (id, url, visit_time) VALUES (10, 1, ?1)",
        [CHROME_TS],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO visits (id, url, visit_time) VALUES (11, 2, ?1)",
        [CHROME_TS + 1_000_000],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO visits (id, url, visit_time) VALUES (12, 3, ?1)",
        [CHROME_TS + 2_000_000],
    )
    .unwrap();
    drop(conn);

    let ignore = vec!["quiet.example.org".to_string()];
    let (events, marks, warnings) = browser::collect_in_home(&home, &HashMap::new(), &ignore);
    assert!(warnings.is_empty(), "warnings: {:?}", warnings);
    assert_eq!(events.len(), 2, "ignored domain must not be recorded");
    assert_eq!(events[0].domain, "example.com");
    assert_eq!(events[1].domain, "pornhub.com");
    // 2023-11-14T22:13:20Z
    assert_eq!(events[0].ts, 1_700_000_000_000);
    assert!(events[0].id.starts_with("chromium:"));
    assert!(events[0].id.ends_with(":10"));

    // Second run with the returned watermarks: no duplicates.
    let (again, _, _) = browser::collect_in_home(&home, &marks, &ignore);
    assert!(again.is_empty(), "watermark must prevent rereading rows");

    // A brand-new visit after the watermark is picked up.
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO urls (id, url, title) VALUES (4, 'https://news.example.net/', 'News')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO visits (id, url, visit_time) VALUES (13, 4, ?1)",
        [CHROME_TS + 3_000_000],
    )
    .unwrap();
    drop(conn);

    let (fresh, _, _) = browser::collect_in_home(&home, &marks, &ignore);
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].domain, "news.example.net");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn first_scan_takes_the_newest_rows_not_the_oldest() {
    let home = tmp("recent");
    let profile = home.join(".config/chromium/Default");
    fs::create_dir_all(&profile).unwrap();

    let db = profile.join("History");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER DEFAULT 0);
         CREATE TABLE visits (id INTEGER PRIMARY KEY, url INTEGER, visit_time INTEGER);",
    )
    .unwrap();
    conn.execute("BEGIN", []).unwrap();
    for id in 1..=600i64 {
        conn.execute(
            "INSERT INTO urls (id, url, title) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                id,
                format!("https://site{}.example.com/", id),
                format!("Page {}", id)
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO visits (id, url, visit_time) VALUES (?1, ?2, ?3)",
            rusqlite::params![id, id, CHROME_TS + id * 1_000_000],
        )
        .unwrap();
    }
    conn.execute("COMMIT", []).unwrap();
    drop(conn);

    let (events, marks, warnings) = browser::collect_in_home(&home, &HashMap::new(), &[]);
    assert!(warnings.is_empty(), "warnings: {:?}", warnings);
    assert_eq!(events.len(), 500, "first scan is capped");
    assert!(events[0].id.ends_with(":101"), "oldest rows are skipped");
    assert!(events[499].id.ends_with(":600"), "newest row is included");

    let (again, _, _) = browser::collect_in_home(&home, &marks, &[]);
    assert!(again.is_empty(), "watermark must prevent rereading");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn session_needs_explicit_accept_then_expires() {
    let dir = tmp("session");

    let requested = session::request(&dir, 30, "homework").unwrap();
    assert_eq!(requested.status, session::PENDING);
    assert!(!session::is_active(&dir), "pending must not monitor the child");

    let accepted = session::accept(&dir).unwrap();
    assert_eq!(accepted.status, session::ACTIVE);
    assert!(session::is_active(&dir));
    assert!(session::remaining_ms(&dir) > 0);

    let mut expired = session::load(&dir);
    expired.ends_at = 1;
    session::save(&dir, &expired).unwrap();
    assert!(!session::is_active(&dir));
    assert_eq!(session::load(&dir).status, session::ENDED);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn blocked_hits_are_flagged_in_the_store() {
    let dir = tmp("store");
    let store = guardian::store::Store::open(&dir).unwrap();
    let mut event = guardian::store::Event {
        id: "chromium:abc:1".into(),
        ts: guardian::store::now_ms(),
        url: "https://m.roblox.com/games".into(),
        title: "Roblox".into(),
        domain: "m.roblox.com".into(),
        browser: "chromium".into(),
        blocked: false,
    };
    event.blocked = guardian::block::is_blocked(&event.domain, &["roblox.com".to_string()]);
    store.append_events(&[event]).unwrap();

    let journal = store.journal();
    assert_eq!(journal.len(), 1);
    assert!(journal[0].blocked);
    assert_eq!(store.pending_count(), 1);

    let _ = fs::remove_dir_all(&dir);
}
