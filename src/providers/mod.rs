pub mod camoufox;
pub mod chromium;
pub mod donut;

use serde::{Deserialize, Serialize};

/// Provider kinds. `chromium` drives a locally installed Chromium-family
/// executable over CDP; `donut` talks to Donut Browser's local REST API and
/// hands off to its CDP endpoint; `camoufox` is the anti-detect Firefox
/// adapter (probe + goto-only in this build; interactive driving lands after
/// the camoufox-cli spike — see docs/PROVIDER_MATRIX.md).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProviderKind {
    Chromium,
    Donut,
    Camoufox,
}

impl ProviderKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "chromium" => Some(Self::Chromium),
            "donut" => Some(Self::Donut),
            "camoufox" => Some(Self::Camoufox),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chromium => "chromium",
            Self::Donut => "donut",
            Self::Camoufox => "camoufox",
        }
    }
}

/// Per-provider configuration. Persisted AES-256-GCM-sealed in the vault
/// envelope (AAD `provider:{id}`); the API key never leaves the seal.
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct ProviderConfig {
    /// Chromium/Camoufox executable. Empty = auto-detect (Chromium only).
    #[serde(default)]
    pub executable_path: String,
    /// Donut local REST base, e.g. http://127.0.0.1:10108
    #[serde(default)]
    pub base_url: String,
    /// Donut API token (optional on free plan).
    #[serde(default)]
    pub api_key: String,
    /// Donut profile id to launch for CDP sessions.
    #[serde(default)]
    pub profile_ref: String,
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub extra_args: Vec<String>,
}

impl ProviderConfig {
    pub fn parse(v: &serde_json::Value) -> Result<Self, String> {
        serde_json::from_value(v.clone()).map_err(|e| e.to_string())
    }

    pub fn hint(&self, kind: ProviderKind) -> String {
        match kind {
            ProviderKind::Chromium => {
                let p = chromium::detect_executable()
                    .map(|x| x.display().to_string())
                    .unwrap_or_else(|| "auto-detect failed".into());
                if self.executable_path.is_empty() {
                    format!("auto-detect: {p}")
                } else {
                    self.executable_path.clone()
                }
            }
            ProviderKind::Donut => {
                let base = if self.base_url.is_empty() {
                    donut::DEFAULT_BASE
                } else {
                    &self.base_url
                };
                format!(
                    "{} · profile {}",
                    base.trim_end_matches('/'),
                    if self.profile_ref.is_empty() {
                        "—"
                    } else {
                        &self.profile_ref
                    }
                )
            }
            ProviderKind::Camoufox => {
                if self.executable_path.is_empty() {
                    "camoufox on PATH".to_string()
                } else {
                    self.executable_path.clone()
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProbeOutcome {
    /// ready | missing | unreachable | auth_failed | plan_gated | rate_limited | unavailable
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

pub async fn probe(kind: ProviderKind, cfg: &ProviderConfig) -> ProbeOutcome {
    match kind {
        ProviderKind::Chromium => chromium::probe(cfg),
        ProviderKind::Donut => donut::probe(cfg).await,
        ProviderKind::Camoufox => camoufox::probe(cfg),
    }
}

/// Launches a real browser over CDP for explorer/recorder/fingerprint-check
/// sessions. Returns the browser process handle plus the HTTP debugging port.
pub async fn launch_cdp(
    kind: ProviderKind,
    cfg: &ProviderConfig,
) -> Result<crate::browser::LaunchedBrowser, String> {
    match kind {
        ProviderKind::Chromium => {
            let exec = chromium::resolve_executable(cfg).ok_or_else(|| {
                "No Chromium-family executable found — set the path on the provider or install Chromium/Chrome/Edge/Brave"
                    .to_string()
            })?;
            crate::browser::launch(
                &exec.display().to_string(),
                cfg.headless,
                None,
                &cfg.extra_args,
            )
            .await
        }
        ProviderKind::Donut => donut::launch_cdp(cfg).await,
        ProviderKind::Camoufox => Err("Camoufox sessions are goto-only in this build — the explorer, recorder and fingerprint check need CDP. Use a Chromium or Donut provider (see docs/PROVIDER_MATRIX.md).".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_hint() {
        let cfg = ProviderConfig {
            base_url: "http://127.0.0.1:10108".into(),
            profile_ref: "abc-123".into(),
            ..Default::default()
        };
        let v = serde_json::to_value(&cfg).unwrap();
        let back = ProviderConfig::parse(&v).unwrap();
        assert_eq!(back.profile_ref, "abc-123");
        assert!(back.api_key.is_empty());
        let hint = back.hint(ProviderKind::Donut);
        assert!(hint.contains("10108"));
        assert!(hint.contains("abc-123"));
        assert!(!hint.contains("api_key"));
    }

    #[test]
    fn kinds_parse() {
        assert_eq!(
            ProviderKind::parse("chromium"),
            Some(ProviderKind::Chromium)
        );
        assert_eq!(ProviderKind::parse("nope"), None);
        assert_eq!(ProviderKind::Chromium.as_str(), "chromium");
    }
}
