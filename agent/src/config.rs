use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Everything the agent needs. One small JSON file, no database, no daemon config language.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    /// Human label shown to the parent, e.g. "ayush-laptop".
    pub device_name: String,
    /// Where the local journal/session state lives.
    pub data_dir: String,
    /// Convex deployment base URL. Either https://xxx.convex.site or https://xxx.convex.cloud
    /// (the .cloud form is rewritten to .site, which is where HTTP actions live).
    pub convex_url: String,
    /// Shared secret set with `npx convex env set GUARDIAN_KEY ...`.
    pub convex_key: String,
    /// Off by default: the agent must be useful with zero cloud.
    pub sync: bool,
    pub heartbeat_seconds: u64,
    pub collect_seconds: u64,
    pub session_collect_seconds: u64,
    pub session_poll_seconds: u64,
    /// Parent-editable blocklist. Bare domains only.
    pub blocked_domains: Vec<String>,
    /// Noise we never record (banks, kid's school portal, etc.).
    pub ignore_domains: Vec<String>,
    pub hosts_path: String,
    pub notify: bool,
    /// Root service: which user's browser profiles to read. Empty = current user.
    pub home_dir: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            device_name: hostname(),
            data_dir: default_data_dir(),
            convex_url: String::new(),
            convex_key: String::new(),
            sync: false,
            heartbeat_seconds: 300,
            collect_seconds: 60,
            session_collect_seconds: 10,
            session_poll_seconds: 15,
            blocked_domains: vec![
                "pornhub.com".into(),
                "xvideos.com".into(),
                "xnxx.com".into(),
                "redtube.com".into(),
                "onlyfans.com".into(),
                "roblox.com".into(),
                "miniclip.com".into(),
            ],
            ignore_domains: Vec::new(),
            hosts_path: default_hosts_path(),
            notify: true,
            home_dir: String::new(),
        }
    }
}

impl Config {
    /// Resolution order: explicit path, $GUARDIAN_CONFIG, ./guardian.json, OS config dir.
    /// A missing file is not an error: defaults are usable.
    pub fn load(explicit: Option<&Path>) -> (Config, Option<PathBuf>) {
        let candidates: Vec<PathBuf> = if let Some(p) = explicit {
            vec![p.to_path_buf()]
        } else if let Ok(p) = std::env::var("GUARDIAN_CONFIG") {
            vec![PathBuf::from(p)]
        } else {
            vec![
                PathBuf::from("guardian.json"),
                config_dir().join("guardian.json"),
            ]
        };

        let mut found = None;
        let mut cfg = Config::default();
        for path in candidates {
            if let Ok(text) = std::fs::read_to_string(&path) {
                match serde_json::from_str::<Config>(&text) {
                    Ok(parsed) => {
                        cfg = parsed;
                        found = Some(path);
                        break;
                    }
                    Err(e) => eprintln!("guardian: ignoring {}: {}", path.display(), e),
                }
            }
        }

        if let Ok(v) = std::env::var("GUARDIAN_CONVEX_URL") {
            cfg.convex_url = v;
        }
        if let Ok(v) = std::env::var("GUARDIAN_CONVEX_KEY") {
            cfg.convex_key = v;
        }
        cfg.data_dir = expand(&cfg.data_dir);
        cfg.home_dir = expand(&cfg.home_dir);
        (cfg, found)
    }

    pub fn resolved_home(&self) -> PathBuf {
        if self.home_dir.is_empty() {
            home_dir()
        } else {
            PathBuf::from(&self.home_dir)
        }
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(v) = std::env::var_os("APPDATA") {
            return PathBuf::from(v).join("Guardian");
        }
    }
    #[cfg(target_os = "macos")]
    {
        return home_dir().join("Library/Application Support/Guardian");
    }
    if let Some(v) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(v).join("guardian");
    }
    home_dir().join(".config/guardian")
}

fn default_data_dir() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Some(v) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(v).join("Guardian").display().to_string();
        }
    }
    #[cfg(target_os = "macos")]
    {
        return home_dir()
            .join("Library/Application Support/Guardian")
            .display()
            .to_string();
    }
    if let Some(v) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(v).join("guardian").display().to_string();
    }
    home_dir().join(".local/share/guardian").display().to_string()
}

fn default_hosts_path() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Some(v) = std::env::var_os("SystemRoot") {
            return PathBuf::from(v)
                .join("System32/drivers/etc/hosts")
                .display()
                .to_string();
        }
    }
    "/etc/hosts".to_string()
}

fn hostname() -> String {
    for key in ["GUARDIAN_DEVICE", "COMPUTERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(key) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    if let Ok(s) = std::fs::read_to_string("/etc/hostname") {
        let s = s.trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    "guardian-device".to_string()
}

/// Expand `~` and `$HOME` so the same config file works under systemd and a shell.
fn expand(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let home = home_dir();
    let mut out = raw.replace("${HOME}", &home.display().to_string());
    if let Some(rest) = out.strip_prefix("~/") {
        out = home.join(rest).display().to_string();
    } else if out == "~" {
        out = home.display().to_string();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_tilde() {
        let e = expand("~/x");
        assert!(e.ends_with("/x"));
        assert!(!e.starts_with('~'));
    }

    #[test]
    fn defaults_are_sane() {
        let c = Config::default();
        assert!(c.collect_seconds >= 1);
        assert!(!c.hosts_path.is_empty());
        assert!(!c.blocked_domains.is_empty());
    }
}
