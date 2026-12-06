use crate::config::Config;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

pub const BEGIN: &str = "# >>> guardian-blocklist >>>";
pub const END: &str = "# <<< guardian-blocklist <<<";

/// Everything outside our marked block, with trailing blank lines trimmed.
fn outside_block(existing: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in existing.lines() {
        if line.trim() == BEGIN {
            inside = true;
            continue;
        }
        if line.trim() == END {
            inside = false;
            continue;
        }
        if !inside {
            kept.push(line);
        }
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    kept.join("\n")
}

/// Rewrite the hosts file, replacing only our marked block. Idempotent by construction.
pub fn render(existing: &str, domains: &[String]) -> String {
    let mut unique = BTreeSet::new();
    for raw in domains {
        if let Some(domain) = normalize(raw) {
            unique.insert(domain);
        }
    }

    let mut out = outside_block(existing);
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(BEGIN);
    out.push('\n');
    for domain in unique {
        out.push_str(&format!("0.0.0.0 {}\n", domain));
        // `hosts` has no wildcards, so cover the common `www.` entry explicitly.
        out.push_str(&format!("0.0.0.0 www.{}\n", domain));
    }
    out.push_str(END);
    out.push('\n');
    out
}

/// Suffix match: `pornhub.com` blocks `m.pornhub.com` but not `notpornhub.com`.
pub fn is_blocked(host: &str, domains: &[String]) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    domains.iter().any(|raw| match normalize(raw) {
        Some(domain) => host == domain || host.ends_with(&format!(".{}", domain)),
        None => false,
    })
}

/// Accepts `https://www.Example.com/watch?x=1`, `example.com:443`, ` sub.example.com `.
pub fn normalize(raw: &str) -> Option<String> {
    let mut value = raw.trim().to_ascii_lowercase();
    if value.is_empty() || value.starts_with('#') {
        return None;
    }
    if let Some(idx) = value.find("://") {
        value = value[idx + 3..].to_string();
    }
    let host = value
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim_matches('.')
        .to_string();
    if host.is_empty() || host.contains(' ') || !host.contains('.') {
        return None;
    }
    Some(host)
}

/// Writes the hosts file and flushes the DNS cache. Needs root/admin by design: a standard
/// child account must not be able to undo it.
pub fn apply(cfg: &Config, domains: &[String]) -> Result<String, String> {
    let path = Path::new(&cfg.hosts_path);
    let existing = fs::read_to_string(path).unwrap_or_default();
    let rendered = render(&existing, domains);

    if existing == rendered {
        return Ok(format!("hosts unchanged ({} domains)", domains.len()));
    }

    write_in_place(path, &rendered, &existing)?;
    flush_dns();
    Ok(format!(
        "blocked {} domains in {}",
        domains.len(),
        path.display()
    ))
}

/// Parent switch-off: remove our block entirely and restore normal resolution.
pub fn clear(cfg: &Config) -> Result<String, String> {
    let path = Path::new(&cfg.hosts_path);
    let existing = fs::read_to_string(path).unwrap_or_default();
    if !existing.contains(BEGIN) {
        return Ok(format!("no guardian block in {}", path.display()));
    }

    let mut stripped = outside_block(&existing);
    if !stripped.is_empty() {
        stripped.push('\n');
    }
    write_in_place(path, &stripped, &existing)?;
    flush_dns();
    Ok(format!("blocklist removed from {}", path.display()))
}

/// Write in place instead of tmp+rename: under systemd the hosts file is mounted read-write as
/// a single file, and renaming would need write access to /etc itself. The old text is kept so a
/// failed write can be rolled back.
fn write_in_place(path: &Path, text: &str, original: &str) -> Result<(), String> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|e| {
            format!(
                "cannot write {}: {} (run as root / Administrator)",
                path.display(),
                e
            )
        })?;
    if let Err(e) = file.write_all(text.as_bytes()).and_then(|_| file.flush()) {
        drop(file);
        let _ = fs::write(path, original.as_bytes());
        return Err(format!(
            "cannot write {}: {} (run as root / Administrator)",
            path.display(),
            e
        ));
    }
    Ok(())
}

fn flush_dns() {
    #[cfg(target_os = "windows")]
    let cmds: &[(&str, &[&str])] = &[("ipconfig", &["/flushdns"])];
    #[cfg(not(target_os = "windows"))]
    let cmds: &[(&str, &[&str])] = &[
        ("resolvectl", &["flush-caches"]),
        ("systemd-resolve", &["--flush-caches"]),
    ];

    for (program, args) in cmds {
        let Ok(mut child) = Command::new(program)
            .args(*args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        // Never block startup on a resolver helper that may be waiting for polkit/auth.
        let mut finished = false;
        for _ in 0..10 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                finished = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if !finished {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_is_idempotent_and_replaces_old_block() {
        let domains = vec!["pornhub.com".to_string(), "https://www.Roblox.com/games".to_string()];
        let first = render("127.0.0.1 localhost\n", &domains);
        let second = render(&first, &domains);
        assert_eq!(first, second);
        assert!(first.contains("0.0.0.0 pornhub.com"));
        assert!(first.contains("0.0.0.0 www.roblox.com"));
        assert_eq!(first.matches(BEGIN).count(), 1);

        let narrower = render(&first, &["roblox.com".to_string()]);
        assert!(!narrower.contains("pornhub.com"));
        assert!(narrower.contains("0.0.0.0 roblox.com"));
    }

    #[test]
    fn removing_the_block_restores_the_original_hosts() {
        let original = "127.0.0.1 localhost\n";
        let blocked = render(original, &["roblox.com".to_string()]);
        assert!(blocked.contains("0.0.0.0 roblox.com"));
        assert_eq!(outside_block(&blocked), "127.0.0.1 localhost");
        assert_eq!(outside_block(original), "127.0.0.1 localhost");
    }

    #[test]
    fn suffix_matching_does_not_overmatch() {
        let domains = vec!["pornhub.com".to_string()];
        assert!(is_blocked("pornhub.com", &domains));
        assert!(is_blocked("m.pornhub.com", &domains));
        assert!(!is_blocked("notpornhub.com", &domains));
    }

    #[test]
    fn normalize_rejects_junk() {
        assert_eq!(normalize("https://www.Example.com/a").as_deref(), Some("www.example.com"));
        assert_eq!(normalize("example.com:443"), Some("example.com".to_string()));
        assert_eq!(normalize("localhost"), None);
        assert_eq!(normalize(""), None);
    }
}
