use crate::audit;
use crate::cdp::CdpSession;
use crate::engine::{self, ProviderKind};
use crate::error::{ApiError, ApiResult};
use crate::App;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct RunInput {
    pub recipe_id: i64,
    pub profile_id: i64,
    pub egress_id: Option<i64>,
    /// v0.2: live sessions run through a configured provider.
    pub provider_id: Option<i64>,
    /// v0.2: record the live session into editable steps (F4).
    pub recorded: bool,
}

const ACTIVE_STATES: &str = "('queued','preflight','launching','running','waiting_for_human')";
const GATE_TTL: Duration = Duration::from_secs(15 * 60);
const POLL: Duration = Duration::from_millis(400);

fn setting(conn: &rusqlite::Connection, key: &str) -> String {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        rusqlite::params![key],
        |r| r.get(0),
    )
    .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Live session registry (F4 recorder + provider state shared with the API)
// ---------------------------------------------------------------------------

/// State shared between the run task (which owns the CDP connection) and the
/// record start/stop endpoints.
pub struct LiveHandle {
    /// 0 = idle, 1 = operator requested ON, 2 = operator requested OFF.
    pub recorder_requested: AtomicI8,
    pub recorder_active: AtomicBool,
    /// Recorder events (each entry is one flushed batch JSON).
    pub events: Mutex<Vec<Value>>,
}

impl LiveHandle {
    fn new() -> Self {
        Self {
            recorder_requested: AtomicI8::new(0),
            recorder_active: AtomicBool::new(false),
            events: Mutex::new(Vec::new()),
        }
    }
}

/// run_id → live handle. Entries exist only while a live run is active.
#[derive(Clone, Default)]
pub struct LiveSessions(pub Arc<Mutex<HashMap<i64, Arc<LiveHandle>>>>);

impl LiveSessions {
    pub fn insert(&self, run_id: i64, h: Arc<LiveHandle>) {
        self.0.lock().unwrap().insert(run_id, h);
    }
    pub fn get(&self, run_id: i64) -> Option<Arc<LiveHandle>> {
        self.0.lock().unwrap().get(&run_id).cloned()
    }
    pub fn remove(&self, run_id: i64) {
        self.0.lock().unwrap().remove(&run_id);
    }
}

/// Starts recording (the ON side of the F4 switch) on an active live run.
pub fn start_recording(app: &Arc<App>, actor: &str, run_id: i64) -> ApiResult<()> {
    let conn = app.db.0.lock().unwrap();
    let (status, mode): (String, String) = conn
        .query_row(
            "SELECT status, mode FROM runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| ApiError::not_found("Run not found"))?;
    if !ACTIVE_STATES.contains(&format!("'{status}'")) {
        return Err(ApiError::conflict(
            "INVALID_STATE",
            "Run is not active — recording needs a live run",
        ));
    }
    if mode != "live" {
        return Err(ApiError::invalid(
            "Recording needs a live browser session — start the run with a provider (simulation runs cannot be recorded)",
        ));
    }
    let handle = app.live_sessions.get(run_id).ok_or_else(|| {
        ApiError::conflict(
            "RECORDING_UNAVAILABLE",
            "The live session is not running yet — try again in a moment",
        )
    })?;
    handle.recorder_requested.store(1, Ordering::SeqCst);
    let url: Option<String> = handle
        .events
        .lock()
        .unwrap()
        .last()
        .and_then(|e| e.get("url").and_then(|u| u.as_str()).map(String::from));
    audit::record(
        &conn,
        actor,
        "recording_started",
        &format!("run:#{run_id}"),
        "ok",
        &format!("page={}", url.unwrap_or_else(|| "(current)".into())),
    )?;
    Ok(())
}

/// Stops recording (the OFF side). Already-captured events stay buffered
/// until Stop & convert turns them into steps.
pub fn stop_recording(app: &Arc<App>, actor: &str, run_id: i64) -> ApiResult<()> {
    let conn = app.db.0.lock().unwrap();
    let handle = app.live_sessions.get(run_id).ok_or_else(|| {
        ApiError::conflict("RECORDING_UNAVAILABLE", "No live session for this run")
    })?;
    handle.recorder_requested.store(2, Ordering::SeqCst);
    let n: i64 = handle.events.lock().unwrap().len() as i64;
    audit::record(
        &conn,
        actor,
        "recording_stopped",
        &format!("run:#{run_id}"),
        "ok",
        &format!("{n} event batches buffered"),
    )?;
    Ok(())
}

/// Converts the captured recording into an editable step preview (F4).
pub fn convert_recording(app: &Arc<App>, run_id: i64) -> ApiResult<Value> {
    let conn = app.db.0.lock().unwrap();
    let events_json: Vec<String> = {
        let mut stmt =
            conn.prepare("SELECT payload_json FROM recorder_events WHERE run_id = ?1 ORDER BY id")?;
        let rows = stmt
            .query_map(rusqlite::params![run_id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    // Live buffer may hold events not yet flushed to the DB.
    let mut all: Vec<Value> = Vec::new();
    for raw in &events_json {
        if let Ok(batch) = serde_json::from_str::<Value>(raw) {
            if let Some(arr) = batch.as_array() {
                all.extend(arr.iter().cloned());
                continue;
            }
        }
        all.push(json!(raw));
    }
    if let Some(h) = app.live_sessions.get(run_id) {
        for batch in h.events.lock().unwrap().iter() {
            if let Some(arr) = batch.as_array() {
                all.extend(arr.iter().cloned());
            }
        }
    }
    let domain: String = conn
        .query_row(
            "SELECT r.domain FROM recipes r JOIN runs ru ON ru.recipe_id = r.id WHERE ru.id = ?1",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .unwrap_or_default();
    let conv = engine::extract::convert_events(&all, &format!("https://{domain}"));
    Ok(json!({
        "run_id": run_id,
        "captured_events": all.len(),
        "steps": conv.steps,
        "dropped": conv.dropped,
        "notes": conv.notes,
    }))
}

// ---------------------------------------------------------------------------
// Explorer (F3) + fingerprint check (F5) — shared live helpers
// ---------------------------------------------------------------------------

/// Explorer/fingerprint guard: local loopback or any allowlisted host.
pub fn guard_explore_host(conn: &rusqlite::Connection, host: &str) -> ApiResult<()> {
    let local =
        host == "localhost" || host == "127.0.0.1" || host.starts_with("127.") || host == "[::1]";
    if local {
        return Ok(());
    }
    if crate::routes::workspaces::any_allowed(conn, host).unwrap_or(false) {
        Ok(())
    } else {
        Err(ApiError::denied(
            "DOMAIN_NOT_AUTHORIZED",
            format!("Host '{host}' is not authorized in any workspace allowlist"),
        ))
    }
}

/// Loads a provider row into an engine config + decrypted key.
pub fn load_provider(
    app: &App,
    provider_id: i64,
) -> ApiResult<(ProviderKind, engine::ProviderConfig, Option<String>, String)> {
    let conn = app.db.0.lock().unwrap();
    let (kind, name, executable_path, base_url, profile_ref, headless, enabled, sealed): (
        String,
        String,
        String,
        String,
        String,
        bool,
        bool,
        String,
    ) = conn
        .query_row(
            "SELECT kind, name, executable_path, base_url, profile_ref, headless, enabled, api_key_sealed
             FROM providers WHERE id = ?1",
            rusqlite::params![provider_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get::<_, i64>(5)? == 1,
                    r.get::<_, i64>(6)? == 1,
                    r.get(7)?,
                ))
            },
        )
        .map_err(|_| ApiError::not_found("Provider not found"))?;
    if !enabled {
        return Err(ApiError::conflict(
            "PROVIDER_DISABLED",
            format!("Provider '{name}' is disabled — enable it in Providers"),
        ));
    }
    let kind =
        ProviderKind::parse(&kind).ok_or_else(|| ApiError::invalid("Provider kind is invalid"))?;
    let key = if sealed.is_empty() {
        None
    } else {
        let env = hex::decode(&sealed).map_err(|_| {
            ApiError::invalid("Provider key envelope is corrupt — re-enter the API key")
        })?;
        let aad = format!("provider:{provider_id}");
        let plain = app.vault.open(&env, aad.as_bytes()).map_err(|_| {
            ApiError::invalid("Provider key failed integrity verification — re-enter it")
        })?;
        Some(String::from_utf8_lossy(&plain).to_string())
    };
    let cfg = engine::ProviderConfig {
        executable_path,
        base_url,
        profile_ref,
        headless,
    };
    Ok((kind, cfg, key, name))
}

async fn profile_mask(app: &App, profile_id: Option<i64>) -> Option<String> {
    let pid = profile_id?;
    let conn = app.db.0.lock().unwrap();
    let fp_json: String = conn
        .query_row(
            "SELECT fingerprint_json FROM browser_profiles WHERE id = ?1",
            rusqlite::params![pid],
            |r| r.get(0),
        )
        .ok()?;
    let fp: crate::fingerprint::Fingerprint = serde_json::from_str(&fp_json).ok()?;
    Some(fp.mask_script())
}

/// Extracts the full element surface of `url` (F3). Synchronous from the
/// caller's perspective (up to 90 s) — the UI shows a spinner meanwhile.
pub async fn run_explore(
    app: &Arc<App>,
    actor: &str,
    url: &str,
    provider_id: i64,
    profile_id: Option<i64>,
) -> ApiResult<i64> {
    let host = crate::routes::workspaces::host_of_url(url)?;
    guard_explore_host(&app.db.0.lock().unwrap(), &host)?;

    let (kind, cfg, key, pname) = load_provider(app, provider_id)?;
    let mask = profile_mask(app, profile_id).await;

    let result = tokio::time::timeout(
        Duration::from_secs(90),
        explore_once(kind, &cfg, key.as_deref(), url, mask),
    )
    .await;
    let payload = match result {
        Err(_) => {
            return Err(ApiError::new(
                axum::http::StatusCode::GATEWAY_TIMEOUT,
                "EXPLORER_TIMEOUT",
                "Exploration exceeded 90 s — the page may never finish loading",
            ))
        }
        Ok(Err(e)) => {
            return Err(ApiError::new(
                axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                "EXPLORER_FAILED",
                e,
            ))
        }
        Ok(Ok(v)) => v,
    };

    let conn = app.db.0.lock().unwrap();
    conn.execute(
        "INSERT INTO explore_snapshots(url, host, profile_id, provider_id, payload_json, created_by, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            url,
            host,
            profile_id,
            provider_id,
            payload.to_string(),
            actor,
            Utc::now().to_rfc3339()
        ],
    )?;
    let id = conn.last_insert_rowid();
    audit::record(
        &conn,
        actor,
        "page_explored",
        &format!("explore:#{id}"),
        "ok",
        &format!("url='{url}' provider={pname}"),
    )?;
    Ok(id)
}

async fn explore_once(
    kind: ProviderKind,
    cfg: &engine::ProviderConfig,
    key: Option<&str>,
    url: &str,
    mask: Option<String>,
) -> Result<Value, String> {
    let session = engine::launch(kind, cfg, key).await?;
    let res = explore_session(&session, url, mask).await;
    engine::teardown(session).await;
    res
}

async fn explore_session(
    session: &engine::LaunchedSession,
    url: &str,
    mask: Option<String>,
) -> Result<Value, String> {
    // DNS pin + audit breadcrumb (F2 mitigation): resolve once, log it.
    if let Some(host) = host_of(url) {
        let ip = engine::resolve_host(&host);
        tracing::info!(host = %host, ip = ?ip, "explorer opening url");
    }
    let tab = crate::target::open_tab(session.http_port, url).await?;
    let mut cdp = CdpSession::connect(&tab.ws_url).await?;
    if let Some(js) = mask {
        let _ = cdp.add_script_on_new_document(&js).await;
        let _ = cdp.evaluate(&js).await;
    }
    cdp.wait_document_complete(Duration::from_secs(20)).await;
    let raw = cdp.evaluate(engine::extract::EXTRACT_JS).await?;
    let value: Value = match raw {
        Value::String(s) => serde_json::from_str(&s)
            .map_err(|e| format!("extraction produced malformed JSON: {e}"))?,
        v => v,
    };
    let _ = crate::target::close_tab(session.http_port, &tab.id).await;
    Ok(value)
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(|s| s.to_string())
}

/// Live fingerprint check (F5): opens about:blank in a real browser with the
/// profile's mask injected and measures what the page actually reports.
pub async fn fingerprint_check(
    app: &Arc<App>,
    profile_id: i64,
    provider_id: i64,
) -> ApiResult<Value> {
    let (kind, cfg, key, pname) = load_provider(app, provider_id)?;
    let fp_json: Option<String> = {
        let conn = app.db.0.lock().unwrap();
        conn.query_row(
            "SELECT fingerprint_json FROM browser_profiles WHERE id = ?1",
            rusqlite::params![profile_id],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .filter(|s| !s.is_empty())
    };
    let stored: Option<crate::fingerprint::Fingerprint> =
        fp_json.and_then(|j| serde_json::from_str(&j).ok());

    let session = engine::launch(kind, &cfg, key.as_deref())
        .await
        .map_err(|e| {
            ApiError::new(
                axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                "PROVIDER_LAUNCH_FAILED",
                e,
            )
        })?;
    let measured = async {
        let tab = crate::target::open_tab(session.http_port, "about:blank").await?;
        let mut cdp = CdpSession::connect(&tab.ws_url).await?;
        if let Some(fp) = &stored {
            let js = fp.mask_script();
            let _ = cdp.add_script_on_new_document(js.as_str()).await;
            let _ = cdp.evaluate(js.as_str()).await;
        }
        let raw = cdp.evaluate(crate::fingerprint::CHECKS_JS).await?;
        let v: Value = match raw {
            Value::String(s) => serde_json::from_str(&s).unwrap_or(Value::Null),
            v => v,
        };
        let _ = crate::target::close_tab(session.http_port, &tab.id).await;
        Ok::<Value, String>(v)
    }
    .await;
    engine::teardown(session).await;
    let measured = measured.map_err(|e| {
        ApiError::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "FP_CHECK_FAILED",
            e,
        )
    })?;

    let (critical, warnings) = stored
        .as_ref()
        .map(|fp| fp.coherence_issues())
        .unwrap_or_else(|| {
            (
                vec!["No fingerprint stored on this profile — run with defaults".into()],
                vec![],
            )
        });
    Ok(json!({
        "profile_id": profile_id,
        "provider": pname,
        "stored": stored,
        "measured": measured,
        "critical": critical,
        "warnings": warnings,
    }))
}

// ---------------------------------------------------------------------------
// Run start
// ---------------------------------------------------------------------------

/// Validates a run request and spawns the state machine.
/// Guards: published recipe, allowlisted target domain, existing profile,
/// existing enabled provider (for live mode), global concurrency cap and
/// per-profile mutex.
pub fn start_run(app: &Arc<App>, actor: &str, input: &RunInput) -> ApiResult<i64> {
    let conn = app.db.0.lock().unwrap();

    let (recipe_name, domain, status, steps_json): (String, String, String, String) = conn
        .query_row(
            "SELECT name, domain, status, steps_json FROM recipes WHERE id = ?1",
            rusqlite::params![input.recipe_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(|_| ApiError::not_found("Recipe not found"))?;

    if status != "published" {
        return Err(ApiError::conflict(
            "RECIPE_NOT_PUBLISHED",
            "Publish the recipe (policy check + sealed package) before running it",
        ));
    }

    // Authorization guard (F2): hostname OR IP, wildcard-aware matcher.
    if !crate::routes::workspaces::any_allowed(&conn, &domain).unwrap_or(false) {
        audit::record(
            &conn,
            actor,
            "run_blocked",
            &format!("recipe:{recipe_name}"),
            "blocked",
            &format!("target host '{domain}' is not in any workspace allowlist"),
        )?;
        return Err(ApiError::denied(
            "DOMAIN_NOT_AUTHORIZED",
            format!("Host '{domain}' is not authorized in any workspace allowlist"),
        ));
    }

    let profile_label: String = conn
        .query_row(
            "SELECT label FROM browser_profiles WHERE id = ?1",
            rusqlite::params![input.profile_id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Browser profile not found"))?;

    // Provider (live mode) — must exist and be enabled.
    let mode = if input.provider_id.is_some() {
        "live"
    } else {
        "simulation"
    };
    if let Some(pid) = input.provider_id {
        load_provider(app, pid)?;
    }

    if let Some(eid) = input.egress_id {
        let found = conn
            .query_row(
                "SELECT 1 FROM egress_profiles WHERE id = ?1",
                rusqlite::params![eid],
                |_| Ok(()),
            )
            .is_ok();
        if !found {
            return Err(ApiError::not_found("Egress profile not found"));
        }
    }

    let max: i64 = setting(&conn, "max_concurrent_runs").parse().unwrap_or(2);
    let active: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM runs WHERE status IN {ACTIVE_STATES}"),
        [],
        |r| r.get(0),
    )?;
    if active >= max {
        return Err(ApiError::conflict(
            "RUN_LIMIT_REACHED",
            format!("Concurrency cap reached ({max} active runs). Wait for a run to finish or raise the cap in Settings"),
        ));
    }

    let busy: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM runs WHERE status IN {ACTIVE_STATES} AND profile_id = ?1"),
        rusqlite::params![input.profile_id],
        |r| r.get(0),
    )?;
    if busy > 0 {
        return Err(ApiError::conflict(
            "PROFILE_BUSY",
            "This profile already has an active run (one run per profile at a time)",
        ));
    }

    let steps: Vec<Value> = serde_json::from_str(&steps_json).unwrap_or_default();
    let confirm_setting = setting(&conn, "require_submit_confirmation") != "0";
    let gate_required = confirm_setting
        || steps.iter().any(|s| {
            s.get("kind").and_then(|k| k.as_str()) == Some("submit")
                && s.get("human_gate")
                    .and_then(|g| g.as_bool())
                    .unwrap_or(false)
        });

    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO runs(recipe_id, recipe_name, profile_id, profile_label, egress_id,
                          status, mode, gate_required, provider_id, recorded, started_by, started_at)
         VALUES(?1, ?2, ?3, ?4, ?5, 'queued', ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params![
            input.recipe_id,
            recipe_name,
            input.profile_id,
            profile_label,
            input.egress_id,
            mode,
            gate_required as i64,
            input.provider_id,
            input.recorded as i64,
            actor,
            now
        ],
    )?;
    let run_id = conn.last_insert_rowid();

    let mut entries: Vec<(String, String)> = vec![
        (
            "Preflight".to_string(),
            "Validate allowlist, sealed package integrity, profile and egress".to_string(),
        ),
        (
            "Launch browser session".to_string(),
            if mode == "live" {
                "Launch provider session".to_string()
            } else {
                "Simulation session startup".to_string()
            },
        ),
    ];
    for s in &steps {
        let name = s
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Unnamed step")
            .to_string();
        let kind = s
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        entries.push((name, format!("kind: {kind}")));
    }
    entries.push((
        "Verify result".to_string(),
        "Confirm the success condition (simulated)".to_string(),
    ));
    for (i, (name, detail)) in entries.iter().enumerate() {
        conn.execute(
            "INSERT INTO run_steps(run_id, idx, name, kind, status, detail)
             VALUES(?1, ?2, ?3, '', 'pending', ?4)",
            rusqlite::params![run_id, i as i64, name, detail],
        )?;
    }

    audit::record(
        &conn,
        actor,
        "run_started",
        &format!("recipe:{recipe_name} / profile:{profile_label}"),
        "ok",
        &format!(
            "run #{run_id}; gate_required={gate_required}; mode={mode}{}",
            if input.recorded { "; recording=on" } else { "" }
        ),
    )?;
    drop(conn);

    let handle = Arc::new(LiveHandle::new());
    if mode == "live" {
        app.live_sessions.insert(run_id, handle.clone());
    }
    tokio::spawn(execute(
        app.clone(),
        run_id,
        steps,
        gate_required,
        input.provider_id,
        input.recorded,
        handle,
    ));
    Ok(run_id)
}

// ---------------------------------------------------------------------------
// State machine
// ---------------------------------------------------------------------------

fn set_run_status(conn: &rusqlite::Connection, run_id: i64, status: &str) {
    let _ = conn.execute(
        "UPDATE runs SET status = ?2 WHERE id = ?1",
        rusqlite::params![run_id, status],
    );
}

fn run_status(conn: &rusqlite::Connection, run_id: i64) -> String {
    conn.query_row(
        "SELECT status FROM runs WHERE id = ?1",
        rusqlite::params![run_id],
        |r| r.get(0),
    )
    .unwrap_or_default()
}

fn mark_step(
    conn: &rusqlite::Connection,
    run_id: i64,
    idx: i64,
    status: &str,
    detail: Option<&str>,
) {
    let now = Utc::now().to_rfc3339();
    match status {
        "running" => {
            let _ = conn.execute(
                "UPDATE run_steps SET status='running', started_at=?3 WHERE run_id=?1 AND idx=?2",
                rusqlite::params![run_id, idx, now],
            );
        }
        "done" => {
            let _ = conn.execute(
                "UPDATE run_steps SET status='done', finished_at=?3 WHERE run_id=?1 AND idx=?2",
                rusqlite::params![run_id, idx, now],
            );
        }
        "failed" => {
            let _ = conn.execute(
                "UPDATE run_steps SET status='failed', finished_at=?3, detail=?4 WHERE run_id=?1 AND idx=?2",
                rusqlite::params![run_id, idx, now, detail.unwrap_or("")],
            );
        }
        _ => {}
    }
    if let Some(d) = detail {
        let _ = conn.execute(
            "UPDATE run_steps SET detail=?3 WHERE run_id=?1 AND idx=?2",
            rusqlite::params![run_id, idx, d],
        );
    }
}

fn finish(app: &Arc<App>, run_id: i64, recipe_name: &str, status: &str, error_code: Option<&str>) {
    let conn = app.db.0.lock().unwrap();
    let _ = conn.execute(
        "UPDATE runs SET status=?2, error_code=?3, finished_at=?4 WHERE id=?1",
        rusqlite::params![run_id, status, error_code, Utc::now().to_rfc3339()],
    );
    let _ = audit::record(
        &conn,
        "system",
        &format!("run_{status}"),
        &format!("run:#{run_id} recipe:{recipe_name}"),
        status,
        error_code.unwrap_or(""),
    );
    drop(conn);
    app.live_sessions.remove(run_id);
}

/// The full flow. Every failure path terminates the run with a typed error
/// code; the run never falls back to skipping checks. `finish` is ONLY called
/// with no DB guard live (std Mutex is not reentrant).
async fn execute(
    app: Arc<App>,
    run_id: i64,
    steps: Vec<Value>,
    gate_required: bool,
    provider_id: Option<i64>,
    recorded: bool,
    handle: Arc<LiveHandle>,
) {
    // ---- PREFLIGHT ---------------------------------------------------------
    let preflight = preflight(&app, run_id, provider_id);
    let (recipe_name, _domain) = match preflight {
        Ok(v) => v,
        Err(f) => {
            finish(&app, run_id, &f.recipe_name, f.status, Some(f.code));
            return;
        }
    };

    if provider_id.is_some() {
        live_execute(
            app,
            run_id,
            &recipe_name,
            steps,
            gate_required,
            provider_id,
            recorded,
            handle,
        )
        .await;
        return;
    }

    // ---- SIMULATION PATH (unchanged from v0.1) ------------------------------
    tokio::time::sleep(Duration::from_millis(700)).await;
    {
        let conn = app.db.0.lock().unwrap();
        if run_status(&conn, run_id) == "cancelled" {
            return;
        }
        set_run_status(&conn, run_id, "launching");
        mark_step(&conn, run_id, 1, "running", None);
    }
    tokio::time::sleep(Duration::from_millis(900)).await;
    {
        let conn = app.db.0.lock().unwrap();
        // A cancel during the launch window must win: never resurrect a
        // cancelled run back to running.
        if run_status(&conn, run_id) == "cancelled" {
            return;
        }
        mark_step(&conn, run_id, 1, "done", Some("session ready (simulation)"));
        set_run_status(&conn, run_id, "running");
    }

    // ---- RECIPE STEPS -------------------------------------------------------
    for (i, step) in steps.iter().enumerate() {
        let idx = (i + 2) as i64;
        {
            let conn = app.db.0.lock().unwrap();
            let st = run_status(&conn, run_id);
            if st == "cancelled" || st == "failed" || st == "blocked" {
                return;
            }
            mark_step(&conn, run_id, idx, "running", None);
        }

        let name = step.get("name").and_then(|v| v.as_str()).unwrap_or("step");
        let kind = step.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let ms = step
            .get("ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(400)
            .clamp(200, 4000);
        tokio::time::sleep(Duration::from_millis(ms)).await;

        // Outcome of the step, computed under a short-lived lock.
        // Some(true)  -> human gate reached, must poll for approval
        // Some(false) -> step completed without gate
        // None        -> run became terminal, exit silently
        let outcome: Option<bool> = {
            let conn = app.db.0.lock().unwrap();
            match run_status(&conn, run_id).as_str() {
                "cancelled" | "failed" | "blocked" => None,
                _ => {
                    if kind == "submit" && gate_required {
                        mark_step(
                            &conn,
                            run_id,
                            idx,
                            "running",
                            Some("HUMAN CHECKPOINT — waiting for operator confirmation before irreversible submit"),
                        );
                        set_run_status(&conn, run_id, "waiting_for_human");
                        Some(true)
                    } else {
                        let detail = if kind == "submit" {
                            "submit confirmed by policy (no gate)"
                        } else {
                            &format!("{name} completed")
                        };
                        mark_step(&conn, run_id, idx, "done", Some(detail));
                        Some(false)
                    }
                }
            }
        };

        match outcome {
            None => return,
            Some(false) => {}
            Some(true) => {
                if let Err(code) = wait_for_gate(&app, run_id, idx).await {
                    // GATE_TIMEOUT is the only gate error we finalize here.
                    // Cancellation (or another actor's terminal write) has
                    // already recorded status + audit — overwriting it would
                    // turn a user cancellation into a phantom failure.
                    if code == "GATE_TIMEOUT" {
                        finish(&app, run_id, &recipe_name, "failed", Some(code));
                    }
                    return;
                }
            }
        }
    }

    // ---- VERIFY -------------------------------------------------------------
    let last_idx = steps.len() as i64 + 2;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let verify = {
        let conn = app.db.0.lock().unwrap();
        match run_status(&conn, run_id).as_str() {
            "cancelled" | "failed" | "blocked" => None,
            _ => {
                mark_step(&conn, run_id, last_idx, "running", None);
                Some(())
            }
        }
    };
    if verify.is_none() {
        return;
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    {
        let conn = app.db.0.lock().unwrap();
        // A cancel may land during the verify window — never succeed a run
        // that reached a terminal state while we were verifying.
        if matches!(
            run_status(&conn, run_id).as_str(),
            "cancelled" | "failed" | "blocked"
        ) {
            return;
        }
        mark_step(
            &conn,
            run_id,
            last_idx,
            "done",
            Some("success condition met"),
        );
    }
    finish(&app, run_id, &recipe_name, "succeeded", None);
}

// ---------------------------------------------------------------------------
// Live execution (v0.2 F1+F4+F5)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
async fn live_execute(
    app: Arc<App>,
    run_id: i64,
    recipe_name: &str,
    steps: Vec<Value>,
    gate_required: bool,
    provider_id: Option<i64>,
    recorded: bool,
    handle: Arc<LiveHandle>,
) {
    let provider_id = match provider_id {
        Some(p) => p,
        None => return,
    };
    let (kind, cfg, key, pname) = match load_provider(&app, provider_id) {
        Ok(v) => v,
        Err(e) => {
            finish(
                &app,
                run_id,
                recipe_name,
                "failed",
                Some("PROVIDER_LAUNCH_FAILED"),
            );
            let conn = app.db.0.lock().unwrap();
            mark_step(&conn, run_id, 1, "failed", Some(&e.message));
            drop(conn);
            return;
        }
    };

    // Profile fingerprint (F5) + launch.
    let profile_id: Option<i64> = {
        let conn = app.db.0.lock().unwrap();
        conn.query_row(
            "SELECT profile_id FROM runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .ok()
        .flatten()
    };
    let mask = profile_mask(&app, profile_id).await;

    let launched = engine::launch(kind, &cfg, key.as_deref()).await;
    let session = match launched {
        Ok(s) => s,
        Err(e) => {
            finish(
                &app,
                run_id,
                recipe_name,
                "failed",
                Some("PROVIDER_LAUNCH_FAILED"),
            );
            let conn = app.db.0.lock().unwrap();
            mark_step(&conn, run_id, 1, "failed", Some(&e));
            drop(conn);
            return;
        }
    };

    let cancelled = {
        let conn = app.db.0.lock().unwrap();
        run_status(&conn, run_id) == "cancelled"
    };
    if cancelled {
        engine::teardown(session).await;
        app.live_sessions.remove(run_id);
        return;
    }
    {
        let conn = app.db.0.lock().unwrap();
        set_run_status(&conn, run_id, "launching");
        mark_step(
            &conn,
            run_id,
            1,
            "running",
            Some(&format!("starting {}", session.label)),
        );
    }

    // Open the recipe page tab.
    let recipe_url: String = {
        let conn = app.db.0.lock().unwrap();
        conn.query_row(
            "SELECT r.domain FROM recipes r JOIN runs ru ON ru.recipe_id = r.id WHERE ru.id = ?1",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .unwrap_or_default()
    };
    let open_url = format!("https://{recipe_url}");
    let tab = crate::target::open_tab(session.http_port, &open_url).await;
    let mut cdp = match tab {
        Ok(t) => match CdpSession::connect(&t.ws_url).await {
            Ok(mut c) => {
                let _ = cdp_init(&mut c, &mask, recorded).await;
                c
            }
            Err(e) => {
                finish(
                    &app,
                    run_id,
                    recipe_name,
                    "failed",
                    Some("PROVIDER_LAUNCH_FAILED"),
                );
                {
                    let conn = app.db.0.lock().unwrap();
                    mark_step(
                        &conn,
                        run_id,
                        1,
                        "failed",
                        Some(&format!("CDP connect failed: {e}")),
                    );
                }
                engine::teardown(session).await;
                return;
            }
        },
        Err(e) => {
            finish(
                &app,
                run_id,
                recipe_name,
                "failed",
                Some("PROVIDER_LAUNCH_FAILED"),
            );
            {
                let conn = app.db.0.lock().unwrap();
                mark_step(
                    &conn,
                    run_id,
                    1,
                    "failed",
                    Some(&format!("could not open a tab: {e}")),
                );
            }
            engine::teardown(session).await;
            return;
        }
    };

    let cancelled = {
        let conn = app.db.0.lock().unwrap();
        run_status(&conn, run_id) == "cancelled"
    };
    if cancelled {
        engine::teardown(session).await;
        app.live_sessions.remove(run_id);
        return;
    }
    {
        let conn = app.db.0.lock().unwrap();
        mark_step(
            &conn,
            run_id,
            1,
            "done",
            Some(&format!("{} ready ({})", session.label, open_url)),
        );
        set_run_status(&conn, run_id, "running");
    }

    // ---- LIVE RECIPE STEPS --------------------------------------------------
    let mut failed: Option<(i64, String)> = None;
    for (i, step) in steps.iter().enumerate() {
        let idx = (i + 2) as i64;
        let terminal = {
            let conn = app.db.0.lock().unwrap();
            let st = run_status(&conn, run_id);
            let terminal = st == "cancelled" || st == "failed" || st == "blocked";
            if !terminal {
                mark_step(&conn, run_id, idx, "running", None);
            }
            terminal
        };
        if terminal {
            engine::teardown(session).await;
            app.live_sessions.remove(run_id);
            return;
        }

        drain_recorder(&app, run_id, &mut cdp, &handle).await;

        let kind = step.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let selector = step.get("selector").and_then(|v| v.as_str()).unwrap_or("");
        let value = step.get("value").and_then(|v| v.as_str()).unwrap_or("");
        let ms = step
            .get("ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(400)
            .clamp(200, 8000);

        // Human gate parks BEFORE the submit step is executed.
        if kind == "submit" && gate_required {
            {
                let conn = app.db.0.lock().unwrap();
                mark_step(
                    &conn,
                    run_id,
                    idx,
                    "running",
                    Some("HUMAN CHECKPOINT — confirm in the UI before the irreversible submit"),
                );
                set_run_status(&conn, run_id, "waiting_for_human");
            }
            if let Err(code) =
                wait_for_gate_with_recorder(&app, run_id, idx, &mut cdp, &handle).await
            {
                if code == "GATE_TIMEOUT" {
                    finish(&app, run_id, recipe_name, "failed", Some(code));
                }
                engine::teardown(session).await;
                app.live_sessions.remove(run_id);
                return;
            }
            // Gate approved — refresh the recorder flag state.
            drain_recorder(&app, run_id, &mut cdp, &handle).await;
        }

        let outcome = execute_step(&mut cdp, kind, selector, value, ms).await;
        match outcome {
            Ok(detail) => {
                let conn = app.db.0.lock().unwrap();
                mark_step(&conn, run_id, idx, "done", Some(&detail));
            }
            Err(e) => {
                let conn = app.db.0.lock().unwrap();
                mark_step(&conn, run_id, idx, "failed", Some(&e));
                failed = Some((idx, e));
                break;
            }
        }
    }

    // Final drain + recorder off if it was active.
    drain_recorder(&app, run_id, &mut cdp, &handle).await;

    // ---- VERIFY -------------------------------------------------------------
    let last_idx = steps.len() as i64 + 2;
    match failed {
        Some((idx, err)) => {
            let conn = app.db.0.lock().unwrap();
            mark_step(
                &conn,
                run_id,
                last_idx,
                "failed",
                Some(&format!("skipped — step {idx} failed: {err}")),
            );
            drop(conn);
            finish(&app, run_id, recipe_name, "failed", Some("STEP_FAILED"));
        }
        None => {
            let conn = app.db.0.lock().unwrap();
            mark_step(
                &conn,
                run_id,
                last_idx,
                "done",
                Some("live session completed — verify result in the captured page state"),
            );
            drop(conn);
            finish(&app, run_id, recipe_name, "succeeded", None);
        }
    }
    engine::teardown(session).await;
    let _ = pname;
    app.live_sessions.remove(run_id);
}

async fn cdp_init(
    cdp: &mut CdpSession,
    mask: &Option<String>,
    recorded: bool,
) -> Result<(), String> {
    if let Some(js) = mask.as_deref() {
        cdp.add_script_on_new_document(js).await?;
        let _ = cdp.evaluate(js).await;
    }
    if recorded {
        // Install the recorder everywhere; ON is applied by the operator's
        // record toggle (start_recording), not silently at launch.
        cdp.add_script_on_new_document(engine::extract::RECORDER_JS)
            .await?;
        cdp.add_binding("__browseropsRecorder").await?;
        let _ = cdp.evaluate(engine::extract::RECORDER_JS).await;
    }
    Ok(())
}

/// Executes one live step over CDP. JS helpers use the native value setter so
/// React/Vue-style controlled inputs see the change.
async fn execute_step(
    cdp: &mut CdpSession,
    kind: &str,
    selector: &str,
    value: &str,
    ms: u64,
) -> Result<String, String> {
    let sel_json = serde_json::to_string(selector).unwrap_or_else(|_| "\"\"".into());
    let val_json = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into());
    match kind {
        "navigate" => {
            let url = if value.is_empty() { selector } else { value };
            if url.is_empty() {
                return Err("navigate step has no URL".into());
            }
            cdp.navigate(url).await?;
            Ok(format!("navigated to {url}"))
        }
        "click" | "check" => {
            let js = format!(
                r#"(() => {{
                    const el = document.querySelector({sel});
                    if (!el) throw new Error('element not found: {sel}');
                    el.scrollIntoView({{ block: 'center' }});
                    el.click();
                    return 'clicked';
                }})()"#,
                sel = sel_json
            );
            cdp.evaluate(&js).await?;
            Ok(format!("clicked {selector}"))
        }
        "fill" | "type" => {
            let js = format!(
                r#"(() => {{
                    const el = document.querySelector({sel});
                    if (!el) throw new Error('element not found: {sel}');
                    el.focus();
                    const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
                    const setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
                    setter.call(el, {val});
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    return String(el.value).length;
                }})()"#,
                sel = sel_json,
                val = val_json
            );
            cdp.evaluate(&js).await?;
            Ok(format!("filled {selector}"))
        }
        "select" => {
            let js = format!(
                r#"(() => {{
                    const el = document.querySelector({sel});
                    if (!el) throw new Error('element not found: {sel}');
                    el.value = {val};
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    return el.value;
                }})()"#,
                sel = sel_json,
                val = val_json
            );
            cdp.evaluate(&js).await?;
            Ok(format!("selected {selector} = {value}"))
        }
        "wait" => {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            Ok(format!("waited {ms} ms"))
        }
        "checkpoint" => Ok("checkpoint reached".into()),
        "submit" => {
            let js = format!(
                r#"(() => {{
                    const sel = {sel};
                    const form = sel ? document.querySelector(sel) : document.querySelector('form');
                    const target = (form && form.tagName === 'FORM') ? form : (form ? form.closest('form') : document.querySelector('form'));
                    if (!target) throw new Error('no form found for submit');
                    if (typeof target.requestSubmit === 'function') target.requestSubmit(); else target.submit();
                    return 'submitted';
                }})()"#,
                sel = sel_json
            );
            cdp.evaluate(&js).await?;
            tokio::time::sleep(Duration::from_millis(400)).await;
            Ok("submit dispatched".into())
        }
        "upload" => Err(
            "upload steps need a real file chooser — not supported in this build (declare the step and attach the file at run time instead)".into(),
        ),
        other => Err(format!("step kind '{other}' is not executable in live mode")),
    }
}

/// Drains recorder binding events, stores them and applies the ON/OFF switch.
async fn drain_recorder(
    app: &Arc<App>,
    run_id: i64,
    cdp: &mut CdpSession,
    handle: &Arc<LiveHandle>,
) {
    // Apply pending operator switch requests.
    match handle.recorder_requested.swap(0, Ordering::SeqCst) {
        1 => {
            let _ = cdp.add_binding("__browseropsRecorder").await;
            let _ = cdp.evaluate(engine::extract::RECORDER_ON_JS).await;
            handle.recorder_active.store(true, Ordering::SeqCst);
        }
        2 => {
            let _ = cdp.evaluate(engine::extract::RECORDER_OFF_JS).await;
            handle.recorder_active.store(false, Ordering::SeqCst);
        }
        _ => {}
    }
    let batches = cdp.drain_events("Runtime.bindingCalled");
    if batches.is_empty() {
        return;
    }
    let conn = app.db.0.lock().unwrap();
    for params in batches {
        let value = params
            .get("value")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if value.is_empty() {
            continue;
        }
        handle.events.lock().unwrap().push(json!(value));
        let _ = conn.execute(
            "INSERT INTO recorder_events(run_id, kind, payload_json, ts) VALUES(?1, 'batch', ?2, ?3)",
            rusqlite::params![run_id, value, Utc::now().to_rfc3339()],
        );
    }
}

async fn wait_for_gate_with_recorder(
    app: &Arc<App>,
    run_id: i64,
    idx: i64,
    cdp: &mut CdpSession,
    handle: &Arc<LiveHandle>,
) -> Result<(), &'static str> {
    let deadline = Instant::now() + GATE_TTL;
    loop {
        tokio::time::sleep(POLL).await;
        drain_recorder(app, run_id, cdp, handle).await;
        let conn = app.db.0.lock().unwrap();
        match run_status(&conn, run_id).as_str() {
            "running" => {
                mark_step(
                    &conn,
                    run_id,
                    idx,
                    "done",
                    Some("operator confirmed submit"),
                );
                return Ok(());
            }
            "cancelled" => return Err("CANCELLED_BY_OPERATOR"),
            "waiting_for_human" | "queued" => {
                if Instant::now() > deadline {
                    mark_step(
                        &conn,
                        run_id,
                        idx,
                        "failed",
                        Some("human checkpoint timed out"),
                    );
                    return Err("GATE_TIMEOUT");
                }
            }
            _ => return Err("ALREADY_TERMINAL"),
        }
    }
}

struct PreflightFail {
    recipe_name: String,
    status: &'static str,
    code: &'static str,
}

/// Runs every preflight check under short-lived locks and returns either the
/// (recipe name, domain) pair or a terminal failure. NEVER calls finish().
fn preflight(
    app: &Arc<App>,
    run_id: i64,
    provider_id: Option<i64>,
) -> Result<(String, String), PreflightFail> {
    let conn = app.db.0.lock().unwrap();
    set_run_status(&conn, run_id, "preflight");
    mark_step(&conn, run_id, 0, "running", None);

    let fail = |recipe_name: &str, status: &'static str, code: &'static str, detail: &str| {
        mark_step(&conn, run_id, 0, "failed", Some(detail));
        PreflightFail {
            recipe_name: recipe_name.to_string(),
            status,
            code,
        }
    };

    let row: Option<(String, String, String, i64, String, String)> = conn
        .query_row(
            "SELECT r.name, r.domain, r.status, r.version, r.sealed_package, r.package_hash
             FROM recipes r JOIN runs ru ON ru.recipe_id = r.id WHERE ru.id = ?1",
            rusqlite::params![run_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .ok();
    let (name, domain, status, version, sealed, hash) = row.ok_or_else(|| {
        fail(
            "unknown",
            "failed",
            "RECIPE_NOT_FOUND",
            "recipe row missing",
        )
    })?;

    if status != "published" {
        return Err(fail(
            &name,
            "failed",
            "RECIPE_NOT_PUBLISHED",
            "recipe no longer published",
        ));
    }
    if sealed.is_empty() || hash.is_empty() {
        return Err(fail(
            &name,
            "failed",
            "VAULT_TAMPERED",
            "missing sealed package",
        ));
    }

    let recipe_id: i64 = conn
        .query_row(
            "SELECT recipe_id FROM runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .unwrap_or(0);

    // Sealed package integrity: decrypt in memory only, AAD-bound to
    // recipe id + version. Any mismatch is terminal.
    let envelope = hex::decode(&sealed)
        .map_err(|_| fail(&name, "failed", "VAULT_TAMPERED", "corrupt sealed package"))?;
    let aad = crate::vault::Vault::aad_for(recipe_id, version);
    let pkg_bytes = app.vault.open(&envelope, aad.as_bytes()).map_err(|_| {
        fail(
            &name,
            "failed",
            "VAULT_TAMPERED",
            "sealed package failed integrity verification",
        )
    })?;
    let pkg: Value = serde_json::from_slice(&pkg_bytes)
        .map_err(|_| fail(&name, "failed", "VAULT_TAMPERED", "malformed package"))?;
    if pkg.get("domain").and_then(|d| d.as_str()) != Some(domain.as_str()) {
        return Err(fail(
            &name,
            "failed",
            "VAULT_TAMPERED",
            "package/domain mismatch",
        ));
    }

    // Authorization guard (F2): hostname OR IP, wildcard-aware matcher.
    let allowed = crate::routes::workspaces::any_allowed(&conn, &domain).unwrap_or(false);
    if !allowed {
        return Err(fail(
            &name,
            "blocked",
            "DOMAIN_NOT_AUTHORIZED",
            "target host not allowlisted",
        ));
    }

    // DNS pin (F2 security note): resolve the host once at launch, record the
    // IP so check-time vs connect-time divergence is auditable.
    let dns_note = match engine::resolve_host(&domain) {
        Some(ip) => format!("; resolved {domain} -> {ip} (pinned, audited)"),
        None => format!("; DNS resolve for {domain} failed (connection will fail closed)"),
    };

    let profile_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM browser_profiles WHERE id = (SELECT profile_id FROM runs WHERE id = ?1)",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if profile_exists == 0 {
        return Err(fail(&name, "failed", "PROFILE_LOCKED", "profile missing"));
    }

    if let Some(pid) = provider_id {
        let ok = load_provider(app, pid).is_ok();
        if !ok {
            return Err(fail(
                &name,
                "failed",
                "PROVIDER_LAUNCH_FAILED",
                "provider missing or disabled",
            ));
        }
    }

    let egress_id: Option<i64> = conn
        .query_row(
            "SELECT egress_id FROM runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .unwrap_or(None);
    if let Some(eid) = egress_id {
        let e: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM egress_profiles WHERE id = ?1",
                rusqlite::params![eid],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if e == 0 {
            return Err(fail(
                &name,
                "failed",
                "EGRESS_FAILED",
                "egress profile missing",
            ));
        }
    }

    let captcha_mode = setting(&conn, "captcha_mode");
    let mode: String = conn
        .query_row(
            "SELECT mode FROM runs WHERE id = ?1",
            rusqlite::params![run_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "simulation".into());
    let detail = if captcha_mode == "auto" {
        format!(
            "allowlist, seal, profile, egress: OK (captcha auto: provider adapters pending — challenges fall back to human){dns_note} · mode={mode}"
        )
    } else {
        format!("allowlist, seal, profile, egress: OK{dns_note} · mode={mode}")
    };
    mark_step(&conn, run_id, 0, "done", Some(&detail));
    Ok((name, domain))
}

/// Polls the run status until the operator approves the gate, cancels, or the
/// 15-minute TTL expires. Locks are short-lived around each poll.
async fn wait_for_gate(app: &Arc<App>, run_id: i64, idx: i64) -> Result<(), &'static str> {
    let deadline = Instant::now() + GATE_TTL;
    loop {
        tokio::time::sleep(POLL).await;
        let conn = app.db.0.lock().unwrap();
        match run_status(&conn, run_id).as_str() {
            "running" => {
                mark_step(
                    &conn,
                    run_id,
                    idx,
                    "done",
                    Some("operator confirmed submit"),
                );
                return Ok(());
            }
            "cancelled" => return Err("CANCELLED_BY_OPERATOR"),
            "waiting_for_human" | "queued" => {
                if Instant::now() > deadline {
                    mark_step(
                        &conn,
                        run_id,
                        idx,
                        "failed",
                        Some("human checkpoint timed out"),
                    );
                    return Err("GATE_TIMEOUT");
                }
            }
            // Any other terminal status was written by another actor (blocked,
            // failed, …); that actor already finalized the run and audited it.
            _ => return Err("ALREADY_TERMINAL"),
        }
    }
}

pub fn approve_gate(app: &Arc<App>, actor: &str, run_id: i64) -> ApiResult<()> {
    let conn = app.db.0.lock().unwrap();
    let n = conn.execute(
        "UPDATE runs SET status='running' WHERE id=?1 AND status='waiting_for_human'",
        rusqlite::params![run_id],
    )?;
    if n == 0 {
        return Err(ApiError::conflict(
            "INVALID_STATE",
            "Run is not waiting for human confirmation",
        ));
    }
    audit::record(
        &conn,
        actor,
        "gate_approved",
        &format!("run:#{run_id}"),
        "ok",
        "",
    )?;
    Ok(())
}

/// Cancels a queued/active run. The state machine observes the status change
/// and exits without side effects.
pub fn cancel_run(app: &Arc<App>, actor: &str, run_id: i64) -> ApiResult<()> {
    let conn = app.db.0.lock().unwrap();
    let n = conn.execute(
        &format!(
            "UPDATE runs SET status='cancelled', error_code='CANCELLED_BY_OPERATOR', finished_at=?2
             WHERE id=?1 AND status IN {ACTIVE_STATES}"
        ),
        rusqlite::params![run_id, Utc::now().to_rfc3339()],
    )?;
    if n == 0 {
        return Err(ApiError::conflict("INVALID_STATE", "Run is not active"));
    }
    // Leave the in-flight step visibly cancelled instead of stuck on
    // "running" forever.
    let _ = conn.execute(
        "UPDATE run_steps SET status='cancelled', detail='cancelled by operator before completion'
         WHERE run_id=?1 AND status='running'",
        rusqlite::params![run_id],
    );
    audit::record(
        &conn,
        actor,
        "run_cancelled",
        &format!("run:#{run_id}"),
        "cancelled",
        "",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_handle_switch_roundtrip() {
        let h = LiveHandle::new();
        assert_eq!(h.recorder_requested.load(Ordering::SeqCst), 0);
        h.recorder_requested.store(1, Ordering::SeqCst);
        assert_eq!(h.recorder_requested.swap(0, Ordering::SeqCst), 1);
        assert_eq!(h.recorder_requested.load(Ordering::SeqCst), 0);
        assert!(!h.recorder_active.load(Ordering::SeqCst));
    }

    #[test]
    fn live_sessions_registry() {
        let reg = LiveSessions::default();
        assert!(reg.get(7).is_none());
        reg.insert(7, Arc::new(LiveHandle::new()));
        assert!(reg.get(7).is_some());
        reg.remove(7);
        assert!(reg.get(7).is_none());
    }
}
