//! DevTools HTTP target (tab) management.
//!
//! Talks to the local DevTools HTTP endpoint (`http://127.0.0.1:<port>/json/*`)
//! of a launched browser session. Chrome 111+ requires PUT for `/json/new`;
//! older builds accept GET — both are attempted.

use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct Tab {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "webSocketDebuggerUrl")]
    pub ws_url: String,
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .expect("devtools http client")
}

fn base(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// Opens `url` in a new tab and returns its debugger endpoint.
pub async fn open_tab(port: u16, url: &str) -> Result<Tab, String> {
    let endpoint = format!("{}/json/new?{}", base(port), urlencode(url));
    let c = client();
    let resp = match c.put(&endpoint).send().await {
        Ok(r) if r.status().is_success() => r,
        // Fallback for builds that reject PUT on /json/new.
        _ => c
            .get(&endpoint)
            .send()
            .await
            .map_err(|e| format!("cannot open a new tab via DevTools: {e}"))?,
    };
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("DevTools /json/new returned HTTP {status}: {text}"));
    }
    let tab: Tab = serde_json::from_str(&text)
        .map_err(|e| format!("DevTools returned an unexpected tab payload ({e}): {text}"))?;
    if tab.id.is_empty() || tab.ws_url.is_empty() {
        return Err(format!(
            "DevTools did not return a usable tab (id/ws url missing): {text}"
        ));
    }
    Ok(tab)
}

/// Closes a tab (best-effort — an already-closed tab is not an error).
pub async fn close_tab(port: u16, target_id: &str) -> Result<(), String> {
    let _ = client()
        .get(format!("{}/json/close/{target_id}", base(port)))
        .send()
        .await;
    Ok(())
}

/// Waits until the DevTools HTTP endpoint answers /json/version.
pub async fn wait_for_devtools(port: u16) -> Result<(), String> {
    let c = reqwest::Client::builder()
        .timeout(Duration::from_secs(1))
        .no_proxy()
        .build()
        .expect("devtools probe client");
    let url = format!("{}/json/version", base(port));
    for _ in 0..60 {
        if let Ok(resp) = c.get(&url).send().await {
            if resp.status().is_success() {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(
        "Browser started but its DevTools endpoint never became reachable — is this a Chromium-family executable?"
            .into(),
    )
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'/'
            | b':'
            | b'?'
            | b'='
            | b'&' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencode_preserves_url_characters() {
        assert_eq!(
            urlencode("https://example.com/a?b=1&c=2"),
            "https://example.com/a?b=1&c=2"
        );
        assert_eq!(urlencode("a b"), "a%20b");
    }
}
