use super::{ProbeOutcome, ProviderConfig};
use std::time::Duration;

/// Donut Browser local REST adapter.
///
/// Contract (docs/PROVIDER_MATRIX.md): REST profile management works on every
/// plan; CDP *driving* returns HTTP 402 on plans that do not include it.
/// The adapter never blind-retries plan-gated calls — 401/402/409/429 are
/// mapped to explicit user-facing statuses.
pub const DEFAULT_BASE: &str = "http://127.0.0.1:10108";

fn base(cfg: &ProviderConfig) -> String {
    let b = if cfg.base_url.trim().is_empty() {
        DEFAULT_BASE.to_string()
    } else {
        cfg.base_url.trim().trim_end_matches('/').to_string()
    };
    if b.starts_with("http://") || b.starts_with("https://") {
        b
    } else {
        format!("http://{b}")
    }
}

fn auth_header(cfg: &ProviderConfig) -> Option<(String, String)> {
    if cfg.api_key.trim().is_empty() {
        None
    } else {
        Some((
            "Authorization".into(),
            format!("Bearer {}", cfg.api_key.trim()),
        ))
    }
}

fn client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .no_proxy()
        .build()
        .expect("donut client")
}

pub async fn probe(cfg: &ProviderConfig) -> ProbeOutcome {
    let url = format!("{}/v1/profiles", base(cfg));
    let mut req = client(Duration::from_secs(4)).get(&url);
    if let Some(h) = auth_header(cfg) {
        req = req.header(h.0, h.1);
    }
    match req.send().await {
        Ok(resp) => match resp.status().as_u16() {
            200 => ProbeOutcome::ready("Donut API reachable — profile management available"),
            401 => ProbeOutcome::failed(
                "auth_failed",
                "Donut rejected the API key — check the token on this provider",
            ),
            402 => ProbeOutcome::failed(
                "plan_gated",
                "Plan-gated: profile management may still work, but driving requires Donut Pro",
            ),
            429 => ProbeOutcome::failed(
                "rate_limited",
                "Donut rate limit hit — slow down or restart Donut",
            ),
            code => ProbeOutcome::failed(
                "unreachable",
                format!("Unexpected HTTP {code} from {url} — verify the base URL and port"),
            ),
        },
        Err(e) => ProbeOutcome::failed(
            "unreachable",
            format!("Cannot reach Donut at {url} ({e}) — is Donut Browser running?"),
        ),
    }
}

/// Launches the configured Donut profile for CDP driving and returns a
/// browser handle wrapping the DevTools HTTP port (Donut owns the process;
/// we never kill it — teardown only detaches).
pub async fn launch_cdp(cfg: &ProviderConfig) -> Result<crate::browser::LaunchedBrowser, String> {
    let profile = if cfg.profile_ref.trim().is_empty() {
        return Err(
            "Set the Donut profile id on this provider (Providers → edit) before launching sessions"
                .into(),
        );
    } else {
        cfg.profile_ref.trim().to_string()
    };
    let url = format!("{}/v1/profiles/{profile}/run", base(cfg));
    let mut req = client(Duration::from_secs(30))
        .post(&url)
        .json(&serde_json::json!({ "headless": cfg.headless }));
    if let Some(h) = auth_header(cfg) {
        req = req.header(h.0, h.1);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Donut launch call failed: {e}"))?;
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    match status {
        200 | 201 => {}
        401 => {
            return Err(
                "Donut rejected the API key (401) — fix the token on this provider".into()
            )
        }
        402 => return Err("Donut driving requires the Donut Pro plan (402). Profile management still works on free plans — the console shows this as a capability badge, never a silent fallback.".into()),
        409 => return Err("Donut reports this profile is already running (409). Stop it in Donut first, then retry.".into()),
        429 => return Err("Donut rate limit (429) — wait and retry".into()),
        code => {
            return Err(format!(
                "Donut launch returned HTTP {code}: {}",
                truncate(&body, 300)
            ))
        }
    }
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| {
        format!(
            "Donut launch returned non-JSON body: {}",
            truncate(&body, 300)
        )
    })?;
    let port = v
        .get("remote_debugging_port")
        .and_then(|p| p.as_u64())
        .ok_or_else(|| {
            "Donut launch response has no remote_debugging_port — the API shape changed; update the adapter"
                .to_string()
        })? as u16;
    Ok(crate::browser::LaunchedBrowser {
        child: None,
        http_port: port,
        user_data_dir: None,
    })
}

fn truncate(s: &str, n: usize) -> String {
    if s.len() <= n {
        s.to_string()
    } else {
        format!("{}…", &s[..n])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_normalization() {
        let mut cfg = ProviderConfig::default();
        assert_eq!(base(&cfg), DEFAULT_BASE);
        cfg.base_url = "127.0.0.1:1234/".into();
        assert_eq!(base(&cfg), "http://127.0.0.1:1234");
        cfg.base_url = "https://donut.local".into();
        assert_eq!(base(&cfg), "https://donut.local");
    }
}
