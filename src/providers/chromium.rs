use super::{ProbeOutcome, ProviderConfig};
use std::path::PathBuf;

/// Local Chromium-family provider: drives the browser the user already has
/// installed (Chromium, Chrome, Edge, Brave) over CDP.
pub fn detect_executable() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("BROWSEROPS_CHROMIUM_PATH") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    candidates().into_iter().find(|c| c.exists())
}

pub fn resolve_executable(cfg: &ProviderConfig) -> Option<PathBuf> {
    if !cfg.executable_path.trim().is_empty() {
        let p = PathBuf::from(cfg.executable_path.trim());
        if p.exists() {
            return Some(p);
        }
        return None;
    }
    detect_executable()
}

fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        for base in [
            std::env::var("PROGRAMFILES").unwrap_or_else(|_| "C:\\Program Files".into()),
            std::env::var("PROGRAMFILES(X86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into()),
            std::env::var("LOCALAPPDATA")
                .unwrap_or_else(|_| "C:\\Users\\user\\AppData\\Local".into()),
        ] {
            let b = PathBuf::from(&base);
            v.push(b.join("Chromium\\Application\\chrome.exe"));
            v.push(b.join("Google\\Chrome\\Application\\chrome.exe"));
            v.push(b.join("Microsoft\\Edge\\Application\\msedge.exe"));
            v.push(b.join("BraveSoftware\\Brave-Browser\\Application\\brave.exe"));
        }
    } else if cfg!(target_os = "macos") {
        v.push(PathBuf::from(
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ));
        v.push(PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ));
        v.push(PathBuf::from(
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ));
        v.push(PathBuf::from(
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ));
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

pub fn probe(cfg: &ProviderConfig) -> ProbeOutcome {
    match resolve_executable(cfg) {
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
    }
}
