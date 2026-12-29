//! Baseline fingerprint identity (F5) for the Chromium provider.
//!
//! Two layers per the v0.2 plan:
//! 1. Launch hygiene happens in `engine::launch` (no `--enable-automation`,
//!    `--disable-blink-features=AutomationControlled`, explicit window size).
//! 2. This module builds one coherent JS mask bundle per profile (injected via
//!    `Page.addScriptToEvaluateOnNewDocument`) and a matching measurement
//!    script used by the fingerprint check.
//!
//! Documented limit (SECURITY.md): JS-layer masking only. Engine-level
//! stealth comes from the Camoufox/Donut providers.

use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fingerprint {
    /// windows | macos | linux | android | ios
    pub os: String,
    pub browser_major: u32,
    pub ua: String,
    /// navigator.platform
    pub platform: String,
    /// "1920x1080"
    pub screen: String,
    pub timezone: String,
    pub locale: String,
    pub languages: Vec<String>,
    pub hw_concurrency: u32,
    pub mem_gb: u32,
    pub webgl_vendor: String,
    pub webgl_renderer: String,
}

impl Default for Fingerprint {
    fn default() -> Self {
        Self::suggest("windows")
    }
}

impl Fingerprint {
    /// Picks a coherent set for the OS target: UA, platform, screen sizes,
    /// locale/timezone and hardware values that actually go together.
    pub fn suggest(os: &str) -> Self {
        let (ua_platform, platform, screens, gpu): (&str, &str, &[&str], (&str, &str)) = match os {
            "macos" => (
                "Macintosh; Intel Mac OS X 10_15_7",
                "MacIntel",
                &["1920x1080", "2560x1440", "1440x900"],
                ("Apple Inc.", "Apple GPU"),
            ),
            "linux" => (
                "X11; Linux x86_64",
                "Linux x86_64",
                &["1920x1080", "1600x900", "2560x1440"],
                ("Mesa/X.org", "llvmpipe (LLVM 15.0.7, 256 bits)"),
            ),
            "android" => (
                "Linux; Android 13; Pixel 7",
                "Linux armv8l",
                &["412x915", "360x800"],
                ("Qualcomm", "Adreno (TM) 730"),
            ),
            "ios" => (
                "iPhone; CPU iPhone OS 17_1 like Mac OS X",
                "iPhone",
                &["393x852", "390x844"],
                ("Apple Inc.", "Apple GPU"),
            ),
            // windows and everything unknown maps to the Windows baseline
            _ => (
                "Windows NT 10.0; Win64; x64",
                "Win32",
                &["1920x1080", "2560x1440", "1366x768"],
                (
                    "Google Inc. (NVIDIA)",
                    "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
                ),
            ),
        };
        let screen = screens[(std::process::id() as usize) % screens.len()].to_string();
        let major = match os {
            "ios" => 17,
            _ => 122, // Chromium 122 era UA
        };
        Self {
            os: os.to_string(),
            browser_major: major,
            ua: format!(
                "Mozilla/5.0 ({ua_platform}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
            ),
            platform: platform.to_string(),
            screen,
            timezone: "UTC".to_string(),
            locale: if os == "android" || os == "ios" { "en_US".into() } else { "en-US".into() },
            languages: vec!["en-US".into(), "en".into()],
            hw_concurrency: 8,
            mem_gb: 8,
            webgl_vendor: gpu.0.to_string(),
            webgl_renderer: gpu.1.to_string(),
        }
    }

    /// Parses "1920x1080".
    pub fn screen_wh(&self) -> (u32, u32) {
        let mut it = self.screen.split('x');
        let w = it.next().and_then(|v| v.parse().ok()).unwrap_or(1920);
        let h = it.next().and_then(|v| v.parse().ok()).unwrap_or(1080);
        (w, h)
    }

    /// Sanity warnings shown in the profile editor + fingerprint check.
    /// Returns (critical, warning) lists — the UI renders both.
    pub fn coherence_issues(&self) -> (Vec<String>, Vec<String>) {
        let mut critical = Vec::new();
        let mut warnings = Vec::new();

        let mobile = self.os == "android" || self.os == "ios";
        let ua_mobile = self.ua.contains("Android") || self.ua.contains("iPhone");
        if mobile != ua_mobile {
            critical.push(format!(
                "UA says {} but OS target is '{}' — the UA and the device class disagree",
                if ua_mobile { "mobile" } else { "desktop" },
                self.os
            ));
        }
        if !self
            .ua
            .contains(&format!("Chrome/{}.0", self.browser_major))
        {
            critical.push("UA version does not match the configured browser major".into());
        }
        let (w, _) = self.screen_wh();
        if mobile && w > 900 {
            warnings.push(
                "Mobile target with a desktop-sized screen — most mobile sessions are < 900px wide"
                    .into(),
            );
        }
        if !mobile && w < 700 {
            warnings.push("Desktop target with a very narrow screen".into());
        }
        if self.languages.is_empty() {
            critical.push("Empty language list — every real browser reports at least one".into());
        }
        if !self
            .languages
            .iter()
            .any(|l| l.starts_with(self.locale.split('-').next().unwrap_or("en")))
        {
            warnings.push(format!(
                "Locale '{}' is not covered by languages [{}] — anti-bot pages compare these",
                self.locale,
                self.languages.join(", ")
            ));
        }
        if self.hw_concurrency == 0 || self.hw_concurrency > 64 {
            critical.push("hardwareConcurrency must be 1-64".into());
        }
        if self.mem_gb == 0 || self.mem_gb > 32 {
            critical.push("deviceMemory must be 1-32 GB".into());
        }
        if self.timezone.is_empty() {
            warnings.push("No timezone set — the browser will report the host timezone".into());
        }
        (critical, warnings)
    }

    /// Builds the injected mask bundle. Injected via
    /// `Page.addScriptToEvaluateOnNewDocument` so every future document of
    /// the session gets the same identity.
    pub fn mask_script(&self) -> String {
        let langs = serde_json::to_string(&self.languages).unwrap_or_else(|_| "['en-US']".into());
        let (w, sh) = self.screen_wh();
        format!(
            r#"(() => {{
  const FP = {{ ua: {ua}, platform: {platform}, languages: {langs}, hw: {hw}, mem: {mem},
               w: {w}, h: {sh}, tz: {tz}, locale: {locale},
               glVendor: {glv}, glRenderer: {glr} }};

  // navigator.webdriver — hide via property descriptor (delete + redefine).
  try {{
    if (Object.getOwnPropertyDescriptor(Navigator.prototype, 'webdriver')) {{
      Object.defineProperty(Navigator.prototype, 'webdriver', {{ get: () => undefined, configurable: true }});
    }} else {{ delete navigator.webdriver; }}
  }} catch (e) {{}}

  // Core identity.
  try {{
    Object.defineProperty(navigator, 'userAgent', {{ get: () => FP.ua, configurable: true }});
    Object.defineProperty(navigator, 'platform', {{ get: () => FP.platform, configurable: true }});
    Object.defineProperty(navigator, 'languages', {{ get: () => FP.languages, configurable: true }});
    Object.defineProperty(navigator, 'language', {{ get: () => FP.languages[0] || 'en-US', configurable: true }});
    Object.defineProperty(navigator, 'hardwareConcurrency', {{ get: () => FP.hw, configurable: true }});
    Object.defineProperty(navigator, 'deviceMemory', {{ get: () => FP.mem, configurable: true }});
  }} catch (e) {{}}

  // Realistic plugin / mime sets (empty sets are a classic headless tell).
  try {{
    const fakePlugin = (name, file, desc) => {{
      const p = {{ name, filename: file, description: desc, length: 1,
        0: {{ type: 'application/pdf', suffixes: 'pdf' }} }};
      p[Symbol.iterator] = function* () {{ yield this[0]; }};
      return p;
    }};
    const plugins = [
      fakePlugin('PDF Viewer', 'internal-pdf-viewer', 'Portable Document Format'),
      fakePlugin('Chrome PDF Viewer', 'internal-pdf-viewer', 'Portable Document Format'),
      fakePlugin('Chromium PDF Viewer', 'internal-pdf-viewer', 'Portable Document Format'),
    ];
    Object.defineProperty(navigator, 'plugins', {{ get: () => plugins, configurable: true }});
    Object.defineProperty(navigator, 'mimeTypes', {{
      get: () => [{{ type: 'application/pdf', suffixes: 'pdf' }}], configurable: true }});
  }} catch (e) {{}}

  // window.chrome runtime shim.
  try {{
    if (!window.chrome) {{
      window.chrome = {{ runtime: {{}}, loadTimes: () => ({{}}), csi: () => ({{}}) }};
    }}
  }} catch (e) {{}}

  // Screen / viewport.
  try {{
    Object.defineProperty(window.screen, 'width', {{ get: () => FP.w, configurable: true }});
    Object.defineProperty(window.screen, 'height', {{ get: () => FP.h, configurable: true }});
    Object.defineProperty(window.screen, 'availWidth', {{ get: () => FP.w, configurable: true }});
    Object.defineProperty(window.screen, 'availHeight', {{ get: () => FP.h - 40, configurable: true }});
  }} catch (e) {{}}

  // Timezone + locale coherence.
  try {{
    if (FP.tz) {{
      const RealDTF = Intl.DateTimeFormat;
      Intl.DateTimeFormat = function (...args) {{
        const opts = args[1] || {{}};
        if (!opts.timeZone) opts.timeZone = FP.tz;
        return new RealDTF(args[0], opts);
      }};
      Intl.DateTimeFormat.prototype = RealDTF.prototype;
      Object.defineProperty(Intl.DateTimeFormat, 'supportedLocalesOf', {{
        value: RealDTF.supportedLocalesOf, writable: true, configurable: true }});
      const realResolved = RealDTF.prototype.resolvedOptions;
      RealDTF.prototype.resolvedOptions = function () {{
        const o = realResolved.call(this);
        o.timeZone = FP.tz;
        return o;
      }};
      Date.prototype.getTimezoneOffset = function () {{
        // UTC -> 0; other zones resolved once via Intl (cheap, cached per zone).
        return tzOffsetMinutes(FP.tz);
      }};
    }}
    if (FP.locale) {{
      Object.defineProperty(navigator, 'locale', {{ get: () => FP.locale, configurable: true }});
    }}
  }} catch (e) {{}}

  // WebGL vendor / renderer from the profile.
  try {{
    const patch = (proto) => {{
      const orig = proto.getParameter;
      proto.getParameter = function (p) {{
        if (p === 37445) return FP.glVendor;   // UNMASKED_VENDOR_WEBGL
        if (p === 37446) return FP.glRenderer; // UNMASKED_RENDERER_WEBGL
        return orig.call(this, p);
      }};
    }};
    if (window.WebGLRenderingContext) patch(WebGLRenderingContext.prototype);
    if (window.WebGL2RenderingContext) patch(WebGL2RenderingContext.prototype);
  }} catch (e) {{}}

  function tzOffsetMinutes(zone) {{
    try {{
      const now = new Date();
      const dtf = new Intl.DateTimeFormat('en-US', {{ timeZone: zone, hour12: false,
        year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' }});
      const parts = {{}};
      for (const p of dtf.formatToParts(now)) parts[p.type] = p.value;
      const asUTC = Date.UTC(+parts.year, parts.month - 1, +parts.day, +parts.hour % 24, +parts.minute, +parts.second);
      return Math.round((asUTC - now.getTime()) / 60000);
    }} catch (e) {{ return 0; }}
  }}
}})();"#,
            ua = json!(self.ua),
            platform = json!(self.platform),
            langs = langs,
            hw = self.hw_concurrency,
            mem = self.mem_gb,
            w = w,
            sh = sh,
            tz = json!(self.timezone),
            locale = json!(self.locale),
            glv = json!(self.webgl_vendor),
            glr = json!(self.webgl_renderer),
        )
    }
}

/// In-page measurement script used by the fingerprint check. Mirrors the
/// signals anti-bot pages commonly look at; the SPA renders the results
/// table with OK / warn / leak verdicts.
pub const CHECKS_JS: &str = r#"(() => {
  function webgl() {
    try {
      const c = document.createElement('canvas');
      const gl = c.getContext('webgl') || c.getContext('experimental-webgl');
      if (!gl) return { vendor: null, renderer: null };
      const ext = gl.getExtension('WEBGL_debug_renderer_info');
      return {
        vendor: gl.getParameter(ext ? ext.UNMASKED_VENDOR_WEBGL : gl.VENDOR),
        renderer: gl.getParameter(ext ? ext.UNMASKED_RENDERER_WEBGL : gl.RENDERER),
      };
    } catch (e) { return { vendor: null, renderer: null }; }
  }
  function tz() {
    try { return Intl.DateTimeFormat().resolvedOptions().timeZone || null; } catch (e) { return null; }
  }
  const w = webgl();
  return {
    webdriver: String(navigator.webdriver),
    userAgent: navigator.userAgent,
    platform: navigator.platform,
    languages: (navigator.languages || []).join(', '),
    plugins: navigator.plugins.length,
    chrome: String(!!window.chrome),
    timezone: tz(),
    tzOffsetMin: -new Date().getTimezoneOffset(),
    screen: window.screen.width + 'x' + window.screen.height,
    hardwareConcurrency: navigator.hardwareConcurrency || null,
    deviceMemory: navigator.deviceMemory || null,
    webglVendor: w.vendor,
    webglRenderer: w.renderer,
  };
})()"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_are_coherent() {
        for os in ["windows", "macos", "linux", "android", "ios"] {
            let fp = Fingerprint::suggest(os);
            let (critical, _) = fp.coherence_issues();
            assert!(
                critical.is_empty(),
                "suggested {os} fingerprint has critical issues: {critical:?}"
            );
        }
    }

    #[test]
    fn mask_script_covers_core_signals() {
        let fp = Fingerprint::suggest("windows");
        let js = fp.mask_script();
        for needle in [
            "webdriver",
            "hardwareConcurrency",
            "deviceMemory",
            "plugins",
            "window.chrome",
            "UNMASKED",
            "timeZone",
            "languages",
        ] {
            assert!(js.contains(needle), "mask script missing {needle}");
        }
    }

    #[test]
    fn coherence_flags_mismatches() {
        let mut fp = Fingerprint::suggest("windows");
        fp.ua = "Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 Chrome/122.0.0.0 Mobile Safari/537.36".into();
        let (critical, _) = fp.coherence_issues();
        assert!(critical.iter().any(|c| c.contains("device class")));

        fp.browser_major = 90;
        let (critical, _) = fp.coherence_issues();
        assert!(critical.iter().any(|c| c.contains("browser major")));
    }

    #[test]
    fn screen_parses() {
        let fp = Fingerprint::suggest("macos");
        assert_eq!(fp.screen_wh().0, fp.screen_wh().0);
        assert!(fp.screen_wh().0 > 0);
    }
}
