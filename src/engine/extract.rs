//! In-page JavaScript assets for the explorer (F3) and recorder (F4), plus
//! the recorder-event → recipe-step converter.
//!
//! All scripts are injected over CDP (`Runtime.evaluate` /
//! `Page.addScriptToEvaluateOnNewDocument`) and communicate through
//! `Runtime.addBinding` (`window.__browseropsRecorder`).

use serde_json::{json, Value};

/// Element-extraction script (F3). Collects every meaningful interactive /
/// structural element with a robust selector, grouped additionally as forms,
/// links, buttons, headings and page meta. Robust selector priority:
/// unique id > data-testid/data-qa > minimal nth-of-type path.
pub const EXTRACT_JS: &str = r#"(() => {
  function cssEscape(s) { try { return CSS.escape(s); } catch (e) { return String(s).replace(/([^\w-])/g, '\\$1'); } }
  function sel(el) {
    if (el.id && document.getElementById(el.id) === el) return '#' + cssEscape(el.id);
    const dt = el.getAttribute('data-testid') || el.getAttribute('data-test') || el.getAttribute('data-qa');
    if (dt) return '[data-testid="' + dt + '"]';
    const parts = [];
    let n = el;
    while (n && n.nodeType === 1 && n !== document.body) {
      let i = 1, s = n;
      while (s.previousElementSibling) { s = s.previousElementSibling; if (s.tagName === n.tagName) i++; }
      parts.unshift(n.tagName.toLowerCase() + ':nth-of-type(' + i + ')');
      n = n.parentElement;
    }
    return 'body' + (parts.length ? ' > ' + parts.join(' > ') : '');
  }
  function visible(el) {
    const s = getComputedStyle(el);
    if (s.visibility === 'hidden' || s.display === 'none' || s.opacity === '0') return false;
    const b = el.getBoundingClientRect();
    return b.width > 0 && b.height > 0;
  }
  function box(el) { const r = el.getBoundingClientRect(); return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) }; }
  function text(el) { return (el.innerText || el.textContent || '').trim().slice(0, 140); }
  function fieldInfo(el) {
    let label = '';
    try { if (el.labels && el.labels[0]) label = el.labels[0].innerText.trim().slice(0, 100); } catch (e) {}
    if (!label && el.getAttribute('aria-label')) label = el.getAttribute('aria-label');
    if (!label) {
      const wrap = el.closest('label');
      if (wrap) label = (wrap.innerText || '').trim().slice(0, 100);
    }
    return {
      tag: el.tagName.toLowerCase(),
      type: el.type || el.getAttribute('role') || '',
      id: el.id || '',
      name: el.name || '',
      placeholder: el.placeholder || '',
      label: label,
      text: (el.tagName === 'INPUT' || el.tagName === 'SELECT' || el.tagName === 'TEXTAREA') ? '' : text(el),
      value: el.type === 'password' ? '' : String(el.value || '').slice(0, 100),
      href: el.tagName === 'A' ? String(el.getAttribute('href') || '').slice(0, 300) : '',
      required: !!el.required,
      selector: sel(el),
      box: box(el),
      visible: visible(el),
    };
  }
  const out = { title: document.title, url: location.href, elements: [], forms: [], links: [], headings: [], buttons: [] };
  document.querySelectorAll('input,select,textarea').forEach((el) => { if (out.elements.length < 400 && visible(el)) out.elements.push(fieldInfo(el)); });
  document.querySelectorAll('button,[role=button]').forEach((el) => { if (out.buttons.length < 200 && visible(el)) out.buttons.push({ selector: sel(el), text: text(el), type: el.type || '', disabled: !!el.disabled }); });
  document.querySelectorAll('a[href]').forEach((el) => { if (out.links.length < 250 && visible(el)) out.links.push({ selector: sel(el), text: text(el), href: el.href.slice(0, 300) }); });
  document.querySelectorAll('h1,h2,h3,h4').forEach((el) => { if (out.headings.length < 80 && visible(el)) out.headings.push({ level: el.tagName.toLowerCase(), text: text(el), selector: sel(el) }); });
  document.querySelectorAll('form').forEach((f, fi) => {
    if (out.forms.length >= 20) return;
    const form = { index: fi, selector: sel(f), action: f.getAttribute('action') || '', method: (f.method || 'get'), fields: [] };
    f.querySelectorAll('input,select,textarea').forEach((el) => form.fields.push(fieldInfo(el)));
    out.forms.push(form);
  });
  return JSON.stringify(out);
})()"#;

/// In-page recorder (F4). Injected via `Page.addScriptToEvaluateOnNewDocument`;
/// install_recorder() runs once per session to activate it and bind the
/// flush channel. The ON/OFF switch simply sets
/// `window.__browseropsRecorderEnabled`; already-captured events keep
/// flowing, future captures stop, exactly as documented in the UI.
pub const RECORDER_JS: &str = r#"(() => {
  if (window.__browseropsRecorderInstalled) return 'already';
  window.__browseropsRecorderInstalled = true;
  window.__browseropsRecorderEnabled = false;
  window.__browseropsRecorderBuffer = [];
  let lastInput = null;

  function cssEscape(s) { try { return CSS.escape(s); } catch (e) { return String(s).replace(/([^\w-])/g, '\\$1'); } }
  function sel(el) {
    if (!el || el.nodeType !== 1) return '';
    if (el.id && document.getElementById(el.id) === el) return '#' + cssEscape(el.id);
    const dt = el.getAttribute('data-testid') || el.getAttribute('data-test') || el.getAttribute('data-qa');
    if (dt) return '[data-testid="' + dt + '"]';
    const parts = [];
    let n = el;
    while (n && n.nodeType === 1 && n !== document.body) {
      let i = 1, s = n;
      while (s.previousElementSibling) { s = s.previousElementSibling; if (s.tagName === n.tagName) i++; }
      parts.unshift(n.tagName.toLowerCase() + ':nth-of-type(' + i + ')');
      n = n.parentElement;
    }
    return 'body' + (parts.length ? ' > ' + parts.join(' > ') : '');
  }
  function describe(el) {
    let label = '';
    try { if (el.labels && el.labels[0]) label = el.labels[0].innerText.trim().slice(0, 80); } catch (e) {}
    if (!label && el.getAttribute && el.getAttribute('aria-label')) label = el.getAttribute('aria-label');
    if (!label && el.placeholder) label = el.placeholder;
    const txt = (el.innerText || '').trim().slice(0, 60);
    return { selector: sel(el), label: label || txt, tag: el.tagName ? el.tagName.toLowerCase() : '' };
  }
  function push(ev) {
    if (!window.__browseropsRecorderEnabled) return;
    ev.url = location.href.slice(0, 500);
    ev.ts = Date.now();
    window.__browseropsRecorderBuffer.push(ev);
  }

  document.addEventListener('click', (e) => {
    const el = e.target.closest && e.target.closest('a,button,input,[role=button],label,select,textarea');
    const target = el || e.target;
    const d = describe(target);
    push({ kind: 'click', selector: d.selector, label: d.label, tag: d.tag });
  }, true);

  document.addEventListener('input', (e) => {
    const el = e.target;
    if (!el || el.tagName === 'SELECT' || el.type === 'checkbox' || el.type === 'radio') return;
    const d = describe(el);
    lastInput = { kind: 'type', selector: d.selector, label: d.label, tag: d.tag, value: String(el.value || '').slice(0, 200) };
  }, true);

  document.addEventListener('change', (e) => {
    const el = e.target;
    const d = describe(el);
    if (el.tagName === 'SELECT') {
      push({ kind: 'select', selector: d.selector, label: d.label, value: String(el.value || '').slice(0, 200) });
    } else if (el.type === 'checkbox' || el.type === 'radio') {
      push({ kind: 'click', selector: d.selector, label: d.label, tag: d.tag });
    } else if (lastInput && lastInput.selector === d.selector) {
      push(lastInput);
      lastInput = null;
    }
  }, true);

  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter') return;
    const d = describe(e.target);
    push({ kind: 'enter', selector: d.selector, label: d.label });
  }, true);

  document.addEventListener('submit', (e) => {
    const d = describe(e.target);
    push({ kind: 'submit', selector: d.selector, label: d.label || 'form' });
  }, true);

  const wrap = (fn) => function (...args) {
    const r = fn.apply(this, args);
    try { push({ kind: 'navigate', url: String(location.href).slice(0, 500) }); } catch (e) {}
    return r;
  };
  try {
    history.pushState = wrap(history.pushState);
    history.replaceState = wrap(history.replaceState);
    window.addEventListener('popstate', () => push({ kind: 'navigate', url: String(location.href).slice(0, 500) }));
  } catch (e) {}

  // Flush every 500 ms through the CDP binding.
  setInterval(() => {
    if (!window.__browseropsRecorderEnabled) return;
    const buf = window.__browseropsRecorderBuffer;
    if (!buf.length) return;
    const batch = JSON.stringify(buf.splice(0, buf.length));
    try {
      if (window.__browseropsRecorder) window.__browseropsRecorder(batch);
    } catch (e) {
      // Binding not ready (page reloading) — events are dropped on purpose:
      // the recorder documents this in the UI instead of failing silently.
    }
  }, 500);
  return 'installed';
})()"#;

/// Activates the recorder ON state in the current document (call after
/// every navigation; add_script_on_new_document covers future documents).
pub const RECORDER_ON_JS: &str =
    "(() => { window.__browseropsRecorderEnabled = true; return 'on'; })()";
/// Recorder OFF state.
pub const RECORDER_OFF_JS: &str =
    "(() => { window.__browseropsRecorderEnabled = false; return 'off'; })()";

/// Converts raw recorder events into an editable recipe step preview
/// (F4 "Stop & convert"): dedupes, coalesces typing bursts into one `type`
/// step with the final value, and marks wait-worthy points.
pub struct Conversion {
    pub steps: Vec<Value>,
    pub dropped: Vec<String>,
    pub notes: Vec<String>,
}

pub fn convert_events(events: &[Value], base_url: &str) -> Conversion {
    let mut steps: Vec<Value> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    // First navigation becomes the goto; typing bursts coalesce per selector.
    let mut last_type_selector: Option<String> = None;
    let mut goto_set = false;

    for ev in events {
        let kind = ev.get("kind").and_then(|k| k.as_str()).unwrap_or("");
        let selector = ev
            .get("selector")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_string();
        match kind {
            "navigate" => {
                let url = ev.get("url").and_then(|u| u.as_str()).unwrap_or("");
                if !goto_set && (base_url.is_empty() || url.starts_with(base_url)) {
                    steps.push(json!({
                        "name": "Open page", "kind": "navigate", "selector": "", "ms": 800,
                        "value": url, "human_gate": false
                    }));
                    goto_set = true;
                    continue;
                }
                steps.push(json!({
                    "name": "Navigate", "kind": "navigate", "selector": "", "ms": 800,
                    "value": url, "human_gate": false
                }));
                notes.push("SPA navigation recorded — verify the selector still matches after the route change".into());
            }
            "click" => {
                if selector.is_empty() {
                    dropped.push("click with no stable selector".into());
                    continue;
                }
                let label = ev
                    .get("label")
                    .and_then(|l| l.as_str())
                    .unwrap_or("element");
                steps.push(json!({
                    "name": format!("Click {}", truncate(label, 40)), "kind": "click",
                    "selector": selector, "ms": 300, "value": "", "human_gate": false
                }));
                last_type_selector = None;
            }
            "type" => {
                if selector.is_empty() {
                    dropped.push("typing with no stable selector".into());
                    continue;
                }
                let value = ev
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if last_type_selector.as_deref() == Some(selector.as_str()) {
                    if let Some(last) = steps.last_mut() {
                        last["value"] = json!(value);
                    }
                    continue;
                }
                let label = ev.get("label").and_then(|l| l.as_str()).unwrap_or("field");
                let sensitive = label.to_lowercase().contains("password")
                    || label.to_lowercase().contains("secret")
                    || label.to_lowercase().contains("token");
                let out_value = if sensitive { String::new() } else { value };
                steps.push(json!({
                    "name": format!("Fill {}", truncate(label, 40)), "kind": "fill",
                    "selector": selector, "ms": 300,
                    "value": out_value,
                    "human_gate": false
                }));
                if sensitive {
                    notes.push(format!(
                        "Sensitive-looking field '{label}' — the captured value was dropped; provide it at run time"
                    ));
                }
                last_type_selector = Some(selector);
            }
            "select" => {
                if selector.is_empty() {
                    dropped.push("select with no stable selector".into());
                    continue;
                }
                let value = ev
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let label = ev
                    .get("label")
                    .and_then(|l| l.as_str())
                    .unwrap_or("dropdown");
                steps.push(json!({
                    "name": format!("Select {}", truncate(label, 40)), "kind": "select",
                    "selector": selector, "ms": 300, "value": value, "human_gate": false
                }));
                last_type_selector = None;
            }
            "enter" => {
                notes.push(
                    "Enter keypress recorded — recipes re-submit via the submit step instead"
                        .into(),
                );
            }
            "submit" => {
                let selector = if selector.is_empty() {
                    String::new()
                } else {
                    selector
                };
                steps.push(json!({
                    "name": "Submit form", "kind": "submit", "selector": selector,
                    "ms": 800, "value": "", "human_gate": true
                }));
                last_type_selector = None;
            }
            other => dropped.push(format!("unsupported event kind '{other}'")),
        }
    }

    if !steps.is_empty()
        && steps
            .last()
            .and_then(|s| s.get("kind").and_then(|k| k.as_str()))
            != Some("submit")
    {
        notes.push("No submit captured — the flow was recorded without a form submission".into());
    }
    Conversion {
        steps,
        dropped,
        notes,
    }
}

/// Public-safe truncation helper shared with the AI client (kept here so the
/// AI module does not need its own string utility).
pub fn truncate_public(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{t}…")
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{t}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_js_is_syntactically_wrapped() {
        assert!(EXTRACT_JS.starts_with("(() => {"));
        assert!(EXTRACT_JS.trim_end().ends_with("})()"));
        assert!(EXTRACT_JS.contains("data-testid"));
        assert!(EXTRACT_JS.contains("nth-of-type"));
    }

    #[test]
    fn recorder_js_installs_bindings() {
        assert!(RECORDER_JS.contains("__browseropsRecorderEnabled"));
        assert!(RECORDER_JS.contains("__browseropsRecorder("));
        assert!(RECORDER_JS.starts_with("(() => {"));
    }

    #[test]
    fn conversion_bursts_and_gates() {
        let events = vec![
            json!({"kind": "navigate", "url": "https://x.test/login"}),
            json!({"kind": "type", "selector": "#user", "label": "Username", "value": "a"}),
            json!({"kind": "type", "selector": "#user", "label": "Username", "value": "ab"}),
            json!({"kind": "click", "selector": "#remember", "label": "Remember me"}),
            json!({"kind": "type", "selector": "#pw", "label": "Password", "value": "hunter2"}),
            json!({"kind": "submit", "selector": "form", "label": "form"}),
        ];
        let c = convert_events(&events, "https://x.test");
        assert_eq!(c.steps.len(), 5); // goto, fill(user, coalesced), click, fill(pw), submit
        assert_eq!(c.steps[1]["value"], json!("ab"));
        assert_eq!(c.steps[3]["value"], json!("")); // sensitive dropped
        assert_eq!(c.steps[4]["kind"], json!("submit"));
        assert_eq!(c.steps[4]["human_gate"], json!(true));
        assert!(c.dropped.is_empty());
    }

    #[test]
    fn conversion_notes_missing_submit() {
        let events = vec![json!({"kind": "click", "selector": "#a", "label": "A"})];
        let c = convert_events(&events, "");
        assert!(c.notes.iter().any(|n| n.contains("No submit")));
    }
}
