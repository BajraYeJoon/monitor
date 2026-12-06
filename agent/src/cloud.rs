use crate::config::Config;
use crate::store::Event;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

/// Tiny HTTP client for the Convex HTTP actions. No SDK, no websocket, no async runtime.
pub struct Client {
    agent: ureq::Agent,
    base: String,
    key: String,
    device_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteControl {
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub paused: bool,
    /// `None` means the parent never saved a list: keep the local config.
    #[serde(default)]
    pub blocked_domains: Option<Vec<String>>,
    #[serde(default)]
    pub collect_seconds: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSession {
    pub id: String,
    pub minutes: u64,
    pub status: String,
    #[serde(default)]
    pub note: String,
}

impl Client {
    pub fn new(cfg: &Config, device_id: &str) -> Option<Self> {
        if !cfg.sync || cfg.convex_url.trim().is_empty() {
            return None;
        }
        let base = cfg
            .convex_url
            .trim()
            .trim_end_matches('/')
            .replace(".convex.cloud", ".convex.site");
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(10))
            .build();
        Some(Self {
            agent,
            base,
            key: cfg.convex_key.clone(),
            device_id: device_id.to_string(),
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.base
    }

    fn post(&self, path: &str, body: serde_json::Value) -> Result<String, String> {
        let url = format!("{}{}", self.base, path);
        match self
            .agent
            .post(&url)
            .set("x-guardian-key", &self.key)
            .send_json(body)
        {
            Ok(response) => response.into_string().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(code, response)) => Err(format!(
                "HTTP {}: {}",
                code,
                response.into_string().unwrap_or_default()
            )),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn ingest(&self, events: &[Event]) -> Result<usize, String> {
        let body = json!({ "deviceId": self.device_id, "events": events });
        self.post("/ingest", body)?;
        Ok(events.len())
    }

    pub fn heartbeat(&self, payload: serde_json::Value) -> Result<(), String> {
        self.post("/heartbeat", payload).map(|_| ())
    }

    /// Live parent controls. The agent polls this; Convex only hands back the current row, and
    /// `revision` tells the agent whether anything actually changed.
    pub fn control(&self) -> Result<RemoteControl, String> {
        let url = format!(
            "{}/control?deviceId={}",
            self.base,
            urlencode(&self.device_id)
        );
        match self
            .agent
            .get(&url)
            .set("x-guardian-key", &self.key)
            .call()
        {
            Ok(response) => {
                let text = response.into_string().map_err(|e| e.to_string())?;
                serde_json::from_str::<RemoteControl>(text.trim())
                    .map_err(|e| format!("bad control payload: {}", e))
            }
            Err(ureq::Error::Status(code, response)) => Err(format!(
                "HTTP {}: {}",
                code,
                response.into_string().unwrap_or_default()
            )),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn pending_session(&self) -> Result<Option<RemoteSession>, String> {
        let url = format!(
            "{}/session?deviceId={}",
            self.base,
            urlencode(&self.device_id)
        );
        match self
            .agent
            .get(&url)
            .set("x-guardian-key", &self.key)
            .call()
        {
            Ok(response) => {
                let text = response.into_string().map_err(|e| e.to_string())?;
                let trimmed = text.trim();
                if trimmed.is_empty() || trimmed == "null" {
                    return Ok(None);
                }
                serde_json::from_str::<RemoteSession>(trimmed)
                    .map(Some)
                    .map_err(|e| format!("bad session payload: {}", e))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(ureq::Error::Status(code, response)) => Err(format!(
                "HTTP {}: {}",
                code,
                response.into_string().unwrap_or_default()
            )),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn ack_session(&self, id: &str, accepted: bool) -> Result<(), String> {
        let body = json!({
            "deviceId": self.device_id,
            "sessionId": id,
            "accepted": accepted,
        });
        self.post("/session/ack", body).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_payload_accepts_nulls_and_partial_rows() {
        let empty: RemoteControl = serde_json::from_str(
            r#"{"revision":3,"paused":true,"blockedDomains":null,"collectSeconds":null}"#,
        )
        .unwrap();
        assert_eq!(empty.revision, 3);
        assert!(empty.paused);
        assert!(empty.blocked_domains.is_none());
        assert!(empty.collect_seconds.is_none());

        let set: RemoteControl = serde_json::from_str(
            r#"{"blockedDomains":["roblox.com"],"collectSeconds":30}"#,
        )
        .unwrap();
        assert_eq!(set.blocked_domains.unwrap(), vec!["roblox.com".to_string()]);
        assert_eq!(set.collect_seconds, Some(30));
    }
}

fn urlencode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}
