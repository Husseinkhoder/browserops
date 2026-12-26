use crate::audit;
use crate::error::{ApiError, ApiResult};
use crate::App;
use chrono::Utc;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct RunInput {
    pub recipe_id: i64,
    pub profile_id: i64,
    pub egress_id: Option<i64>,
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

/// Validates a run request and spawns the state machine.
/// Guards: published recipe, allowlisted target domain, existing profile,
/// global concurrency cap (max 2 by default) and per-profile mutex.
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

    let allowed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workspace_domains WHERE domain = ?1 COLLATE NOCASE",
        rusqlite::params![domain],
        |r| r.get(0),
    )?;
    if allowed == 0 {
        audit::record(
            &conn,
            actor,
            "run_blocked",
            &format!("recipe:{recipe_name}"),
            "blocked",
            &format!("target domain '{domain}' is not in any workspace allowlist"),
        )?;
        return Err(ApiError::denied(
            "DOMAIN_NOT_AUTHORIZED",
            format!("Domain '{domain}' is not authorized in any workspace allowlist"),
        ));
    }

    let profile_label: String = conn
        .query_row(
            "SELECT label FROM browser_profiles WHERE id = ?1",
            rusqlite::params![input.profile_id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Browser profile not found"))?;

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
                          status, mode, gate_required, started_by, started_at)
         VALUES(?1, ?2, ?3, ?4, ?5, 'queued', 'simulation', ?6, ?7, ?8)",
        rusqlite::params![
            input.recipe_id,
            recipe_name,
            input.profile_id,
            profile_label,
            input.egress_id,
            gate_required as i64,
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
            "Simulation session startup".to_string(),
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
        &format!("run #{run_id}; gate_required={gate_required}; mode=simulation"),
    )?;
    drop(conn);

    tokio::spawn(execute(app.clone(), run_id, steps, gate_required));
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
}

/// The full flow. Every failure path terminates the run with a typed error
/// code; the run never falls back to skipping checks. `finish` is ONLY called
/// with no DB guard live (std Mutex is not reentrant).
async fn execute(app: Arc<App>, run_id: i64, steps: Vec<Value>, gate_required: bool) {
    // ---- PREFLIGHT ---------------------------------------------------------
    let preflight = preflight(&app, run_id);
    let (recipe_name, _domain) = match preflight {
        Ok(v) => v,
        Err(f) => {
            finish(&app, run_id, &f.recipe_name, f.status, Some(f.code));
            return;
        }
    };

    // ---- LAUNCHING (simulated) ---------------------------------------------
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

struct PreflightFail {
    recipe_name: String,
    status: &'static str,
    code: &'static str,
}

/// Runs every preflight check under short-lived locks and returns either the
/// (recipe name, domain) pair or a terminal failure. NEVER calls finish().
fn preflight(app: &Arc<App>, run_id: i64) -> Result<(String, String), PreflightFail> {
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

    // Authorization guard: target domain must be allowlisted somewhere.
    let allowed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM workspace_domains WHERE domain = ?1 COLLATE NOCASE",
            rusqlite::params![domain],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if allowed == 0 {
        return Err(fail(
            &name,
            "blocked",
            "DOMAIN_NOT_AUTHORIZED",
            "target domain not allowlisted",
        ));
    }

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
    let detail = if captcha_mode == "auto" {
        "allowlist, seal, profile, egress: OK (captcha auto: provider adapters pending — challenges fall back to human)"
    } else {
        "allowlist, seal, profile, egress: OK"
    };
    mark_step(&conn, run_id, 0, "done", Some(detail));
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
