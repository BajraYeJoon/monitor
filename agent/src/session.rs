use crate::store::now_ms;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const PENDING: &str = "pending";
pub const ACTIVE: &str = "active";
pub const ENDED: &str = "ended";

/// A time-boxed visibility window. Nothing streams outside one of these: that is the
/// "we don't want it 24/7" control, modelled on AnyDesk's accept prompt.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub status: String,
    pub minutes: u64,
    pub note: String,
    pub requested_at: i64,
    pub accepted_at: i64,
    pub ends_at: i64,
}

fn path(dir: &Path) -> PathBuf {
    dir.join("session.json")
}

pub fn load(dir: &Path) -> Session {
    fs::read_to_string(path(dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, session: &Session) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path(dir).with_extension("tmp");
    let bytes = serde_json::to_vec(session).map_err(|e| e.to_string())?;
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path(dir)).map_err(|e| e.to_string())
}

pub fn request(dir: &Path, minutes: u64, note: &str) -> Result<Session, String> {
    if minutes == 0 || minutes > 24 * 60 {
        return Err("minutes must be between 1 and 1440".into());
    }
    let now = now_ms();
    let session = Session {
        id: now.to_string(),
        status: PENDING.to_string(),
        minutes,
        note: note.to_string(),
        requested_at: now,
        accepted_at: 0,
        ends_at: 0,
    };
    save(dir, &session)?;
    Ok(session)
}

/// The child-side equivalent of clicking "Accept" in AnyDesk.
pub fn accept(dir: &Path) -> Result<Session, String> {
    let mut session = load(dir);
    if session.status != PENDING {
        return Err("no pending session to accept".into());
    }
    let now = now_ms();
    session.status = ACTIVE.to_string();
    session.accepted_at = now;
    session.ends_at = now + (session.minutes as i64) * 60_000;
    save(dir, &session)?;
    Ok(session)
}

pub fn end(dir: &Path) -> Result<Session, String> {
    let mut session = load(dir);
    if session.status == ENDED || session.status.is_empty() {
        return Ok(session);
    }
    session.status = ENDED.to_string();
    if session.ends_at == 0 {
        session.ends_at = now_ms();
    }
    save(dir, &session)?;
    Ok(session)
}

/// Expiry is implicit: an ended-on-paper session never keeps collecting.
pub fn is_active(dir: &Path) -> bool {
    let mut session = load(dir);
    if session.status != ACTIVE {
        return false;
    }
    if now_ms() >= session.ends_at {
        session.status = ENDED.to_string();
        let _ = save(dir, &session);
        return false;
    }
    true
}

pub fn remaining_ms(dir: &Path) -> i64 {
    let session = load(dir);
    if session.status != ACTIVE {
        return 0;
    }
    (session.ends_at - now_ms()).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("guardian-session-{}-{}", tag, now_ms()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pending_is_not_active_and_expiry_closes_it() {
        let dir = tmp("lifecycle");
        let requested = request(&dir, 30, "homework").unwrap();
        assert_eq!(requested.status, PENDING);
        assert!(!is_active(&dir));

        let accepted = accept(&dir).unwrap();
        assert_eq!(accepted.status, ACTIVE);
        assert!(is_active(&dir));
        assert!(remaining_ms(&dir) > 0);

        let mut expired = load(&dir);
        expired.ends_at = now_ms() - 1000;
        save(&dir, &expired).unwrap();
        assert!(!is_active(&dir));
        assert_eq!(load(&dir).status, ENDED);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reject_bad_duration() {
        let dir = tmp("bad");
        assert!(request(&dir, 0, "").is_err());
        assert!(request(&dir, 1441, "").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
