use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Keep the journal bounded. Older events live in the cloud (if sync is on) or are dropped.
const MAX_JOURNAL_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// Stable id so the cloud can dedupe retries: browser + profile hash + visit row id.
    pub id: String,
    /// Unix milliseconds.
    pub ts: i64,
    pub url: String,
    pub title: String,
    pub domain: String,
    pub browser: String,
    pub blocked: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    pub device_id: String,
    pub last_event_ts: i64,
    pub total_events: u64,
    pub last_collect_ts: i64,
    /// Highest remote session id already shown to the child, so we never re-prompt.
    pub last_session_id: String,
    pub agent_version: String,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn p(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn state(&self) -> State {
        read_json(&self.p("state.json")).unwrap_or_default()
    }

    pub fn save_state(&self, state: &State) {
        let _ = write_json(&self.p("state.json"), state);
    }

    pub fn watermarks(&self) -> HashMap<String, i64> {
        read_json(&self.p("watermarks.json")).unwrap_or_default()
    }

    pub fn save_watermarks(&self, map: &HashMap<String, i64>) {
        let _ = write_json(&self.p("watermarks.json"), map);
    }

    /// Journal (for `guardian history`) and pending (for cloud upload) are written together.
    /// Pending is cleared only after Convex accepts the batch, so a network outage loses nothing.
    pub fn append_events(&self, events: &[Event]) -> io::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let mut journal = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.p("journal.jsonl"))?;
        let mut pending = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.p("pending.jsonl"))?;
        for event in events {
            let line = serde_json::to_string(event).map_err(io::Error::other)?;
            writeln!(journal, "{}", line)?;
            writeln!(pending, "{}", line)?;
        }
        journal.flush()?;
        pending.flush()?;

        let mut state = self.state();
        if let Some(last) = events.last() {
            state.last_event_ts = last.ts;
        }
        state.total_events += events.len() as u64;
        state.last_collect_ts = now_ms();
        self.save_state(&state);
        self.rotate_journal();
        Ok(())
    }

    pub fn pending(&self) -> Vec<Event> {
        read_jsonl(&self.p("pending.jsonl"))
    }

    pub fn pending_count(&self) -> usize {
        self.pending().len()
    }

    pub fn clear_pending(&self) {
        let _ = fs::remove_file(self.p("pending.jsonl"));
    }

    /// Oldest → newest, across the current and rotated journal.
    pub fn journal(&self) -> Vec<Event> {
        let mut events = read_jsonl(&self.p("journal.1.jsonl"));
        events.extend(read_jsonl(&self.p("journal.jsonl")));
        events.sort_by_key(|e| e.ts);
        events
    }

    fn rotate_journal(&self) {
        if let Ok(meta) = fs::metadata(self.p("journal.jsonl")) {
            if meta.len() > MAX_JOURNAL_BYTES {
                let _ = fs::remove_file(self.p("journal.1.jsonl"));
                let _ = fs::rename(self.p("journal.jsonl"), self.p("journal.1.jsonl"));
            }
        }
    }

    pub fn log(&self, line: &str) {
        let _ = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.p("guardian.log"))
            .and_then(|mut f| writeln!(f, "{} {}", chrono::Local::now().format("%F %T"), line));
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

fn read_jsonl(path: &Path) -> Vec<Event> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return Vec::new(),
    };
    BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Event>(&line).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_then_read_roundtrip() {
        let dir = std::env::temp_dir().join(format!("guardian-store-{}", now_ms()));
        let store = Store::open(&dir).unwrap();
        let event = Event {
            id: "chromium:abc:1".into(),
            ts: 1_700_000_000_000,
            url: "https://example.com/".into(),
            title: "Example".into(),
            domain: "example.com".into(),
            browser: "chromium".into(),
            blocked: false,
        };
        store.append_events(&[event]).unwrap();
        assert_eq!(store.journal().len(), 1);
        assert_eq!(store.pending().len(), 1);
        assert_eq!(store.state().total_events, 1);
        store.clear_pending();
        assert_eq!(store.pending().len(), 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
