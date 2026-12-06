use std::process::{Command, Stdio};

/// Best-effort desktop notice. Never fails the agent.
pub fn send(enabled: bool, title: &str, body: &str) {
    if !enabled {
        return;
    }

    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("msg")
            .arg("*")
            .arg(format!("{}\n\n{}", title, body))
            .status();
    }

    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            body.replace('"', "'"),
            title.replace('"', "'")
        );
        let _ = Command::new("osascript").arg("-e").arg(script).status();
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let ok = Command::new("notify-send")
            .arg("-a")
            .arg("Guardian")
            .arg(title)
            .arg(body)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            let _ = Command::new("zenity")
                .args(["--info", "--title", title, "--text", body])
                .status();
        }
    }
}

/// The Accept / Decline dialog. `None` means no dialog tool exists, so the caller should leave
/// the request pending and tell the child to run `guardian session accept`.
pub fn ask(title: &str, body: &str) -> Option<bool> {
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        if let Ok(status) = Command::new("zenity")
            .args([
                "--question",
                "--title",
                title,
                "--text",
                body,
                "--ok-label",
                "Accept",
                "--cancel-label",
                "Decline",
                "--timeout",
                "45",
            ])
            .status()
        {
            return Some(status.success());
        }
        if let Ok(status) = Command::new("kdialog")
            .args(["--title", title, "--yesno", body])
            .status()
        {
            return Some(status.success());
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(status) = Command::new("osascript")
            .arg("-e")
            .arg(format!(
                "button returned of (display dialog \"{}\" with title \"{}\" buttons {{\"Decline\",\"Accept\"}} default button \"Accept\")",
                body.replace('"', "'"),
                title.replace('"', "'")
            ))
            .status()
        {
            return Some(status.success());
        }
    }

    let _ = title;
    let _ = body;
    None
}
