//! Provider engine layer (F1): launches real browser sessions.
//!
//! Three kinds, per docs/PROVIDER_MATRIX.md:
//! - `chromium` — drives a locally installed Chromium-family browser
//!   (Chromium/Chrome/Edge/Brave) over CDP. Implemented.
//! - `donut` — talks to Donut Browser's local REST API and hands off to its
//!   CDP endpoint. Implemented; plan-gated responses (402) surface as
//!   explicit user-facing errors, never silent fallbacks.
//! - `camoufox` — anti-detect Firefox adapter. Probe implemented
//!   (checks the launcher exists); interactive driving lands after the
//!   camoufox-cli spike and is reported as unsupported, never faked.

pub mod extract;

use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;
use tokio::process::{Child, Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    LocalChromium,
    Donut,
    Camoufox,
}

impl ProviderKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "chromium" => Some(Self::LocalChromium),
            "donut" => Some(Self::Donut),
            "camoufox" => Some(Self::Camoufox),
            _ => None,
        }
    }

    /// Short capability line shown in the Providers page.
    pub fn capability(self) -> &'static str {
        match self {
            Self::LocalChromium => "CDP driving · fingerprint mask (JS layer)",
            Self::Donut => "profile management · CDP driving (plan-gated)",
            Self::Camoufox => "launcher probe · engine-level stealth",
        }
    }
}

/// Per-provider connection settings (stored in the `providers` table).
/// Secrets live in the vault, not here.
#[derive(Debug, Clone, Default)]
pub struct ProviderConfig {
    /// Chromium executable override; empty = auto-detect.
    pub executable_path: String,
    /// Donut local REST base, e.g. `http://127.0.0.1:10108`.
    pub base_url: String,
    /// Donut profile id to launch for CDP sessions.
    pub profile_ref: String,
    pub headless: bool,
}

/// A live browser session owned by the engine.
pub struct LaunchedSession {
    /// DevTools HTTP port (also derives the CDP ws endpoints).
    pub http_port: u16,
    /// The browser process — `Some` only when we spawned it ourselves.
    pub child: Option<Child>,
    /// Temp user-data-dir we created and must clean up.
    pub user_data_dir: Option<PathBuf>,
    /// Human-readable provenance for run logs ("local chromium", "donut …").
    pub label: String,
}

/// Resolves the Chromium-family executable for a provider config.
pub fn resolve_executable(cfg: &ProviderConfig) -> Option<PathBuf> {
    if !cfg.executable_path.trim().is_empty() {
        let p = PathBuf::from(cfg.executable_path.trim());
        return if p.exists() { Some(p) } else { None };
    }
    detect_executable()
}

/// Auto-detects an installed Chromium-family browser.
pub fn detect_executable() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("BROWSEROPS_CHROMIUM_PATH") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    candidates().into_iter().find(|c| c.exists())
}

fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        for base in [
            std::env::var("PROGRAMFILES").unwrap_or_else(|_| r"C:\Program Files".into()),
            std::env::var("PROGRAMFILES(X86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into()),
            std::env::var("LOCALAPPDATA").unwrap_or_else(|_| r"C:\Users\user\AppData\Local".into()),
        ] {
            let b = PathBuf::from(&base);
            v.push(b.join(r"Chromium\Application\chrome.exe"));
            v.push(b.join(r"Google\Chrome\Application\chrome.exe"));
            v.push(b.join(r"Microsoft\Edge\Application\msedge.exe"));
            v.push(b.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"));
        }
    } else if cfg!(target_os = "macos") {
        for p in [
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ] {
            v.push(PathBuf::from(p));
        }
    } else {
        for p in [
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/microsoft-edge",
            "/usr/bin/microsoft-edge-stable",
            "/usr/bin/brave-browser",
            "/snap/bin/chromium",
        ] {
            v.push(PathBuf::from(p));
        }
    }
    v
}

fn find_free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    drop(l);
    Ok(port)
}

/// Launches a real browser session for the provider kind. `api_key` is the
/// Donut token (already decrypted from the vault by the caller).
pub async fn launch(
    kind: ProviderKind,
    cfg: &ProviderConfig,
    api_key: Option<&str>,
) -> Result<LaunchedSession, String> {
    match kind {
        ProviderKind::LocalChromium => launch_chromium(cfg).await,
        ProviderKind::Donut => launch_donut(cfg, api_key).await,
        ProviderKind::Camoufox => Err(
            "Camoufox interactive driving is not implemented in this build — the explorer, recorder and recipe steps need CDP. Use a local Chromium or Donut provider (see docs/PROVIDER_MATRIX.md)."
                .into(),
        ),
    }
}

async fn launch_chromium(cfg: &ProviderConfig) -> Result<LaunchedSession, String> {
    let exec = resolve_executable(cfg).ok_or_else(|| {
        "No Chromium-family browser found — install Chromium/Chrome/Edge/Brave or set the executable path on this provider".to_string()
    })?;
    let port = find_free_port()?;
    let user_data_dir = std::env::temp_dir().join(format!(
        "bo-profile-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_millis()
    ));
    std::fs::create_dir_all(&user_data_dir)
        .map_err(|e| format!("cannot create temp profile dir: {e}"))?;

    // Launch hygiene (F5 layer 1): no automation switches, coherent window.
    let mut args: Vec<String> = vec![
        format!("--remote-debugging-port={port}"),
        format!("--user-data-dir={}", user_data_dir.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-blink-features=AutomationControlled".into(),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-sync".into(),
        "--disable-crash-reporter".into(),
        "--no-service-autorun".into(),
        "--password-store=basic".into(),
        "--window-size=1920,1080".into(),
    ];
    if cfg.headless {
        args.push("--headless=new".into());
    }

    let child = Command::new(&exec)
        .args(&args)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("failed to start '{}': {e}", exec.display()))?;

    let session = LaunchedSession {
        http_port: port,
        child: Some(child),
        user_data_dir: Some(user_data_dir),
        label: format!("local chromium ({})", exec.display()),
    };
    crate::target::wait_for_devtools(port).await?;
    Ok(session)
}

fn donut_base(cfg: &ProviderConfig) -> String {
    let b = if cfg.base_url.trim().is_empty() {
        "http://127.0.0.1:10108".to_string()
    } else {
        cfg.base_url.trim().trim_end_matches('/').to_string()
    };
    if b.starts_with("http://") || b.starts_with("https://") {
        b
    } else {
        format!("http://{b}")
    }
}

fn local_client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .no_proxy()
        .build()
        .expect("donut http client")
}

async fn launch_donut(
    cfg: &ProviderConfig,
    api_key: Option<&str>,
) -> Result<LaunchedSession, String> {
    let profile = if cfg.profile_ref.trim().is_empty() {
        return Err(
            "Set the Donut profile id on this provider (Providers → edit) before launching sessions"
                .into(),
        );
    } else {
        cfg.profile_ref.trim().to_string()
    };
    let base = donut_base(cfg);
    let url = format!("{base}/v1/profiles/{profile}/run");
    let mut req = local_client(Duration::from_secs(30))
        .post(&url)
        .json(&json!({ "headless": cfg.headless }));
    if let Some(k) = api_key.filter(|k| !k.trim().is_empty()) {
        req = req.header("Authorization", format!("Bearer {k}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Donut launch call failed: {e}"))?;
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    match status {
        200 | 201 => {}
        401 => return Err("Donut rejected the API key (401) — fix the token on this provider".into()),
        402 => return Err("Donut driving requires the Donut Pro plan (402). Profile management still works on free plans — the console shows this as a capability badge, never a silent fallback.".into()),
        409 => return Err("Donut reports this profile is already running (409). Stop it in Donut first, then retry.".into()),
        429 => return Err("Donut rate limit (429) — wait and retry".into()),
        code => return Err(format!("Donut launch returned HTTP {code}: {}", truncate(&body, 300))),
    }
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| {
        format!(
            "Donut launch returned a non-JSON body: {}",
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
    crate::target::wait_for_devtools(port).await?;
    Ok(LaunchedSession {
        http_port: port,
        child: None, // Donut owns the process; we only detach.
        user_data_dir: None,
        label: format!("donut profile {profile}"),
    })
}

fn truncate(s: &str, n: usize) -> String {
    if s.len() <= n {
        s.to_string()
    } else {
        format!("{}…", &s[..n])
    }
}

/// Tears a session down. For sessions we spawned, the process is killed and
/// the temp profile dir removed. For Donut sessions we only detach — the
/// process belongs to Donut.
pub async fn teardown(session: LaunchedSession) {
    if let Some(mut c) = session.child {
        let _ = c.kill().await;
    }
    if let Some(dir) = session.user_data_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Health probe shown as the status dot in the Providers page.
pub struct ProbeOutcome {
    /// ready | missing | unreachable | auth_failed | plan_gated | rate_limited | unsupported
    pub status: String,
    pub detail: String,
}

impl ProbeOutcome {
    fn ready(detail: impl Into<String>) -> Self {
        Self {
            status: "ready".into(),
            detail: detail.into(),
        }
    }
    fn failed(status: &str, detail: impl Into<String>) -> Self {
        Self {
            status: status.into(),
            detail: detail.into(),
        }
    }
}

pub async fn probe(
    kind: ProviderKind,
    cfg: &ProviderConfig,
    api_key: Option<&str>,
) -> ProbeOutcome {
    match kind {
        ProviderKind::LocalChromium => match resolve_executable(cfg) {
            Some(path) => ProbeOutcome::ready(format!("executable found: {}", path.display())),
            None => {
                if cfg.executable_path.trim().is_empty() {
                    ProbeOutcome::failed(
                        "missing",
                        "No Chromium-family executable found — install Chromium/Chrome/Edge/Brave or set the path on this provider",
                    )
                } else {
                    ProbeOutcome::failed(
                        "missing",
                        format!("Configured path does not exist: {}", cfg.executable_path),
                    )
                }
            }
        },
        ProviderKind::Donut => probe_donut(cfg, api_key).await,
        ProviderKind::Camoufox => probe_camoufox(cfg),
    }
}

async fn probe_donut(cfg: &ProviderConfig, api_key: Option<&str>) -> ProbeOutcome {
    let url = format!("{}/v1/profiles", donut_base(cfg));
    let mut req = local_client(Duration::from_secs(4)).get(&url);
    if let Some(k) = api_key.filter(|k| !k.trim().is_empty()) {
        req = req.header("Authorization", format!("Bearer {}", k.trim()));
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

fn probe_camoufox(cfg: &ProviderConfig) -> ProbeOutcome {
    let bin = if cfg.executable_path.trim().is_empty() {
        "camoufox".to_string()
    } else {
        cfg.executable_path.trim().to_string()
    };
    for args in [["--version"], ["version"]] {
        if let Ok(out) = std::process::Command::new(&bin).args(args).output() {
            if out.status.success() {
                let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let detail = if v.is_empty() {
                    format!("launcher found: {bin} (driving pending camoufox-cli spike)")
                } else {
                    format!("launcher found: {bin} ({v}) — driving pending camoufox-cli spike")
                };
                return ProbeOutcome::ready(detail);
            }
        }
    }
    ProbeOutcome::failed(
        "missing",
        format!(
            "Camoufox launcher '{bin}' not found or not runnable — install it once (pip install camoufox / npm i camoufox) or set the path on this provider"
        ),
    )
}

/// Resolves a hostname once at launch time — the DNS-rebinding mitigation
/// from the v0.2 plan (F2): the resolved IP is pinned and written to the run
/// log so check-time and connect-time addresses can be compared in the audit.
pub fn resolve_host(host: &str) -> Option<String> {
    use std::net::ToSocketAddrs;
    let host_port = format!("{host}:443");
    host_port
        .to_socket_addrs()
        .ok()?
        .next()
        .map(|sa| sa.ip().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_parse() {
        assert_eq!(
            ProviderKind::parse("chromium"),
            Some(ProviderKind::LocalChromium)
        );
        assert_eq!(ProviderKind::parse("donut"), Some(ProviderKind::Donut));
        assert_eq!(
            ProviderKind::parse("camoufox"),
            Some(ProviderKind::Camoufox)
        );
        assert_eq!(ProviderKind::parse("nope"), None);
    }

    #[test]
    fn donut_base_normalizes() {
        let mut cfg = ProviderConfig::default();
        assert_eq!(donut_base(&cfg), "http://127.0.0.1:10108");
        cfg.base_url = "127.0.0.1:1234/".into();
        assert_eq!(donut_base(&cfg), "http://127.0.0.1:1234");
        cfg.base_url = "https://donut.local".into();
        assert_eq!(donut_base(&cfg), "https://donut.local");
    }

    #[test]
    fn resolve_host_localhost() {
        assert!(resolve_host("localhost").is_some());
    }
}
