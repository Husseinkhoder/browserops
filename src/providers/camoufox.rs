use super::{ProbeOutcome, ProviderConfig};

/// Camoufox adapter (anti-detect Firefox).
///
/// Probe verifies the `camoufox` launcher binary is installed. Driving is
/// goto-only in this build: interactive snapshot/click translation lands
/// after the camoufox-cli spike (docs/PLAN-v0.2.md §M7). Camoufox handles
/// fingerprints at the engine level — the Chromium JS mask never applies.
pub fn probe(cfg: &ProviderConfig) -> ProbeOutcome {
    let bin = if cfg.executable_path.trim().is_empty() {
        "camoufox".to_string()
    } else {
        cfg.executable_path.trim().to_string()
    };
    for args in [["--version"], ["version"]] {
        match std::process::Command::new(&bin).args(args).output() {
            Ok(out) if out.status.success() => {
                let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let detail = if v.is_empty() {
                    format!("launcher found: {bin}")
                } else {
                    format!("launcher found: {bin} ({v})")
                };
                return ProbeOutcome::ready(detail);
            }
            _ => continue,
        }
    }
    ProbeOutcome::failed(
        "missing",
        format!(
            "Camoufox launcher '{bin}' not found or not runnable — install it once (pip install camoufox / npm i camoufox) or set the path on this provider"
        ),
    )
}
