use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, WebSocketStream};

pub struct CdpSession {
    ws: WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    next_id: u64,
    events: Vec<(String, Value)>,
}

impl CdpSession {
    pub async fn connect(ws_url: &str) -> Result<Self, String> {
        let (ws, _resp) = connect_async(ws_url)
            .await
            .map_err(|e| format!("CDP websocket connect failed: {e}"))?;
        Ok(Self {
            ws,
            next_id: 1,
            events: Vec::new(),
        })
    }

    async fn read_msg(&mut self, timeout: Duration) -> Result<Message, String> {
        match tokio::time::timeout(timeout, self.ws.next()).await {
            Ok(Some(Ok(m))) => Ok(m),
            Ok(Some(Err(e))) => Err(format!("CDP websocket error: {e}")),
            Ok(None) => Err("CDP websocket closed by browser".into()),
            Err(_) => Err("CDP websocket read timed out".into()),
        }
    }

    fn parse_event(text: &str) -> Option<(String, Value)> {
        let v: Value = serde_json::from_str(text).ok()?;
        let method = v.get("method")?.as_str()?.to_string();
        let params = v.get("params").cloned().unwrap_or(Value::Null);
        Some((method, params))
    }

    /// Sends a command and waits for the matching response. Events observed
    /// along the way are buffered for `wait_event`.
    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let text = serde_json::to_string(&json!({ "id": id, "method": method, "params": params }))
            .map_err(|e| e.to_string())?;
        self.ws
            .send(Message::Text(text))
            .await
            .map_err(|e| format!("CDP send failed: {e}"))?;
        loop {
            let m = self.read_msg(Duration::from_secs(30)).await?;
            match m {
                Message::Text(t) => {
                    let v: Value =
                        serde_json::from_str(&t).map_err(|e| format!("bad CDP frame: {e}"))?;
                    if v.get("id").and_then(|i| i.as_u64()) == Some(id) {
                        if let Some(err) = v.get("error") {
                            return Err(format!("CDP error for {method}: {err}"));
                        }
                        return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                    }
                    if let Some(ev) = Self::parse_event(&t) {
                        self.events.push(ev);
                    }
                }
                Message::Ping(_) => {
                    let _ = self.ws.send(Message::Pong(vec![])).await;
                }
                Message::Close(_) => return Err("CDP websocket closed by browser".into()),
                _ => {}
            }
        }
    }

    /// Waits up to `dur` for the next event with the given method name
    /// (buffered events first, then live from the socket).
    pub async fn wait_event(&mut self, method: &str, dur: Duration) -> Result<Value, String> {
        let deadline = tokio::time::Instant::now() + dur;
        loop {
            if let Some(pos) = self.events.iter().position(|(m, _)| m == method) {
                let (_, v) = self.events.remove(pos);
                return Ok(v);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(format!("timed out waiting for CDP event '{method}'"));
            }
            let slice = (deadline - now).min(Duration::from_secs(10));
            match self.read_msg(slice).await {
                Ok(Message::Text(t)) => {
                    if let Some((m, params)) = Self::parse_event(&t) {
                        if m == method {
                            return Ok(params);
                        }
                        self.events.push((m, params));
                    }
                }
                Ok(Message::Ping(_)) => {
                    let _ = self.ws.send(Message::Pong(vec![])).await;
                }
                Ok(_) => {}
                Err(e) => {
                    // A read timeout just means "keep polling until deadline".
                    if e.contains("timed out") {
                        continue;
                    }
                    return Err(e);
                }
            }
        }
    }

    /// Drains buffered events whose method name starts with `prefix`
    /// (e.g. `Runtime.bindingCalled` recorder flushes).
    pub fn drain_events(&mut self, method: &str) -> Vec<Value> {
        let mut out = Vec::new();
        self.events.retain(|(m, v)| {
            if m == method {
                out.push(v.clone());
                false
            } else {
                true
            }
        });
        out
    }

    /// Evaluates a JavaScript expression in the page and returns its JSON
    /// value. `awaitPromise` is on, so async IIFEs work.
    pub async fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        let res = self
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
            )
            .await?;
        if let Some(exc) = res.get("exceptionDetails") {
            return Err(format!("JS evaluation failed: {exc}"));
        }
        Ok(res
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// Registers a script that runs on every future document (navigations).
    pub async fn add_script_on_new_document(&mut self, source: &str) -> Result<(), String> {
        self.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": source }),
        )
        .await
        .map(|_| ())
    }

    /// Exposes `window.<name>()` inside the page; calls arrive as
    /// `Runtime.bindingCalled` events.
    pub async fn add_binding(&mut self, name: &str) -> Result<(), String> {
        self.call("Runtime.addBinding", json!({ "name": name }))
            .await
            .map(|_| ())
    }

    /// Navigates the page and waits for it to finish loading.
    pub async fn navigate(&mut self, url: &str) -> Result<(), String> {
        self.call("Page.enable", json!({})).await?;
        let _ = self
            .call("Page.navigate", json!({ "url": url }))
            .await
            .map_err(|e| format!("navigate failed: {e}"))?;
        // Loader fires for the primary frame; SPA redirects may add more.
        let _ = self
            .wait_event("Page.loadEventFired", Duration::from_secs(30))
            .await;
        // Give SPA hydration a short grace window, then continue regardless.
        self.wait_document_complete(Duration::from_secs(15)).await;
        Ok(())
    }

    /// Polls document.readyState until `complete` or the deadline passes
    /// (best-effort: a timeout is not an error — extraction runs anyway).
    pub async fn wait_document_complete(&mut self, dur: Duration) {
        let deadline = tokio::time::Instant::now() + dur;
        loop {
            let state = self
                .evaluate("document.readyState")
                .await
                .unwrap_or_else(|_| "loading".into())
                .as_str()
                .unwrap_or("loading")
                .to_string();
            if state == "complete" {
                return;
            }
            if tokio::time::Instant::now() > deadline {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}
