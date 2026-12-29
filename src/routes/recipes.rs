use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;

use crate::audit;
use crate::auth::{require_operator, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::App;

const STEP_KINDS: &[&str] = &[
    "navigate",
    "fill",
    "click",
    "select",
    "check",
    "upload",
    "wait",
    "checkpoint",
    "submit",
];

// ---------------------------------------------------------------------------
// Static policy checker (defense in depth — runs at publish time)
// ---------------------------------------------------------------------------

pub struct PolicyOutcome {
    pub ok: bool,
    pub violations: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn normalize_steps(raw: &serde_json::Value) -> ApiResult<Vec<serde_json::Value>> {
    let arr = raw
        .as_array()
        .ok_or_else(|| ApiError::invalid("steps must be an array"))?;
    if arr.len() > 64 {
        return Err(ApiError::invalid("A recipe may contain at most 64 steps"));
    }
    let mut out = Vec::new();
    for (i, s) in arr.iter().enumerate() {
        let obj = s
            .as_object()
            .ok_or_else(|| ApiError::invalid("Each step must be an object"))?;
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let kind = obj
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let ms = obj.get("ms").and_then(|v| v.as_u64()).unwrap_or(400);
        let human_gate = obj
            .get("human_gate")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        // v0.2: selector + value drive live execution (F1) and arrive from
        // the explorer ("use in step") and the recorder converter (F4).
        let selector = obj
            .get("selector")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let value = obj
            .get("value")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.push(json!({
            "name": name,
            "kind": kind,
            "ms": ms,
            "human_gate": human_gate,
            "selector": selector,
            "value": value,
            "position": i,
        }));
    }
    Ok(out)
}

pub fn policy_check(domain: &str, steps: &[serde_json::Value]) -> PolicyOutcome {
    let mut violations = Vec::new();
    let mut warnings = Vec::new();

    if domain.is_empty() {
        violations.push("Target domain is required".into());
    }

    if steps.is_empty() {
        violations.push("Recipe has no steps".into());
    }
    let mut submits = 0;
    for (i, s) in steps.iter().enumerate() {
        let name = s.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let kind = s.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let ms = s.get("ms").and_then(|v| v.as_u64()).unwrap_or(400);
        if name.is_empty() {
            violations.push(format!("Step {i}: name is required"));
        }
        if !STEP_KINDS.contains(&kind) {
            violations.push(format!("Step {i}: unknown kind '{kind}'"));
        }
        if ms > 10_000 {
            violations.push(format!(
                "Step {i}: ms exceeds 10000 (use the wait kind for long waits)"
            ));
        } else if ms > 3000 && kind != "wait" {
            warnings.push(format!(
                "Step {i}: slow for kind '{kind}' — prefer auto-waiting"
            ));
        }
        if kind == "submit" {
            submits += 1;
        }
        let lower = name.to_lowercase();
        if kind == "fill"
            && (lower.contains("password") || lower.contains("token") || lower.contains("secret"))
        {
            warnings.push(format!(
                "Step {i}: sensitive-looking field '{name}' — values must be provided at runtime, never captured"
            ));
        }
    }
    if submits > 1 {
        violations.push("Only one submit step is allowed per recipe".into());
    }
    if submits == 1 {
        let last = steps
            .last()
            .map(|s| s.get("kind").and_then(|v| v.as_str()) == Some("submit"));
        if last != Some(true) {
            violations.push("The submit step must be the final step".into());
        }
    }

    PolicyOutcome {
        ok: violations.is_empty(),
        violations,
        warnings,
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

pub async fn list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, name, domain, description, status, version, created_by, updated_at
         FROM recipes ORDER BY id DESC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "domain": r.get::<_, String>(2)?,
                "description": r.get::<_, String>(3)?,
                "status": r.get::<_, String>(4)?,
                "version": r.get::<_, i64>(5)?,
                "created_by": r.get::<_, String>(6)?,
                "updated_at": r.get::<_, String>(7)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"recipes": rows})))
}

pub async fn get_one(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let (name, domain, description, steps_json, status, version, package_hash, policy, provider_id): (
        String, String, String, String, String, i64, String, String, Option<i64>,
    ) = conn
        .query_row(
            "SELECT name, domain, description, steps_json, status, version, package_hash, policy_result, provider_id
             FROM recipes WHERE id=?1",
            rusqlite::params![id],
            |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?,
                ))
            },
        )
        .map_err(|_| ApiError::not_found("Recipe not found"))?;
    let steps: serde_json::Value = serde_json::from_str(&steps_json).unwrap_or_else(|_| json!([]));
    Ok(Json(json!({
        "id": id, "name": name, "domain": domain, "description": description,
        "steps": steps, "status": status, "version": version,
        "package_hash": package_hash, "policy_result": policy,
        "provider_id": provider_id,
    })))
}

#[derive(Deserialize)]
pub struct RecipeBody {
    pub name: String,
    pub domain: String,
    pub description: Option<String>,
    pub steps: serde_json::Value,
    /// v0.2 F1: provider used for live runs (None = simulation runner).
    pub provider_id: Option<i64>,
}

pub async fn create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<RecipeBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let name = body.name.trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return Err(ApiError::invalid("Recipe name must be 1-80 characters"));
    }
    let domain = super::workspaces::normalize_domain(&body.domain)?;
    let steps = normalize_steps(&body.steps)?;

    let conn = app.db.0.lock().unwrap();
    if let Some(pid) = body.provider_id {
        let ok: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM providers WHERE id = ?1",
                rusqlite::params![pid],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if ok == 0 {
            return Err(ApiError::invalid("Provider does not exist"));
        }
    }
    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO recipes(name, domain, description, steps_json, status, provider_id, created_by, created_at, updated_at)
         VALUES(?1, ?2, ?3, ?4, 'draft', ?5, ?6, ?7, ?7)",
        rusqlite::params![
            name,
            domain,
            body.description.unwrap_or_default(),
            serde_json::to_string(&steps).unwrap(),
            body.provider_id,
            ctx.username,
            now
        ],
    )?;
    let id = conn.last_insert_rowid();
    audit::record(
        &conn,
        &ctx.username,
        "recipe_created",
        &format!("recipe:{name}"),
        "ok",
        &format!("domain={domain}"),
    )?;
    Ok(Json(
        json!({"id": id, "name": name, "domain": domain, "status": "draft"}),
    ))
}

pub async fn update(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(body): Json<RecipeBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let name = body.name.trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return Err(ApiError::invalid("Recipe name must be 1-80 characters"));
    }
    let domain = super::workspaces::normalize_domain(&body.domain)?;
    let steps = normalize_steps(&body.steps)?;

    let conn = app.db.0.lock().unwrap();
    let old: (String, String) = conn
        .query_row(
            "SELECT name, status FROM recipes WHERE id=?1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| ApiError::not_found("Recipe not found"))?;
    // Editing a published recipe returns it to draft: the sealed published
    // version stays intact and runnable until it is explicitly republished.
    conn.execute(
        "UPDATE recipes SET name=?2, domain=?3, description=?4, steps_json=?5,
             status='draft', provider_id=?6, updated_at=?7 WHERE id=?1",
        rusqlite::params![
            id,
            name,
            domain,
            body.description.unwrap_or_default(),
            serde_json::to_string(&steps).unwrap(),
            body.provider_id,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    audit::record(
        &conn,
        &ctx.username,
        "recipe_updated",
        &format!("recipe:{name}"),
        "ok",
        &format!("was '{}' ({})", old.0, old.1),
    )?;
    Ok(Json(json!({"ok": true, "status": "draft"})))
}

pub async fn remove(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let name: String = conn
        .query_row(
            "SELECT name FROM recipes WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Recipe not found"))?;
    conn.execute("DELETE FROM recipes WHERE id=?1", rusqlite::params![id])?;
    audit::record(
        &conn,
        &ctx.username,
        "recipe_deleted",
        &format!("recipe:{name}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}

/// Publish: run the static policy check, then seal the package (AES-256-GCM,
/// AAD-bound to recipe id + version) into the immutable version history.
/// The plaintext never leaves memory; SQLite only ever stores the envelope.
pub async fn publish(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let (name, domain, steps_json): (String, String, String) = conn
        .query_row(
            "SELECT name, domain, steps_json FROM recipes WHERE id=?1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| ApiError::not_found("Recipe not found"))?;

    // Guard: the target domain must be authorized somewhere.
    let allowed: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workspace_domains WHERE domain=?1 COLLATE NOCASE",
        rusqlite::params![domain],
        |r| r.get(0),
    )?;

    let steps: Vec<serde_json::Value> = serde_json::from_str(&steps_json).unwrap_or_default();
    let mut outcome = policy_check(&domain, &steps);
    if allowed == 0 {
        outcome.violations.push(format!(
            "Domain '{domain}' is not in any workspace allowlist"
        ));
        outcome.ok = false;
    }

    if !outcome.ok {
        let result =
            json!({"ok": false, "violations": outcome.violations, "warnings": outcome.warnings});
        conn.execute(
            "UPDATE recipes SET policy_result=?2, updated_at=?3 WHERE id=?1",
            rusqlite::params![id, result.to_string(), chrono::Utc::now().to_rfc3339()],
        )?;
        audit::record(
            &conn,
            &ctx.username,
            "recipe_publish_rejected",
            &format!("recipe:{name}"),
            "policy_violation",
            &outcome.violations.join("; "),
        )?;
        return Err(ApiError::invalid(
            serde_json::to_string(&result).unwrap_or_else(|_| "policy check failed".to_string()),
        ));
    }

    let version: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version),0)+1 FROM recipe_versions WHERE recipe_id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .unwrap_or(1);

    let package = json!({
        "recipe_id": id,
        "version": version,
        "name": name,
        "domain": domain,
        "steps": steps,
        "mode": "simulation",
        "generated_at": chrono::Utc::now().to_rfc3339(),
        "engine_requirements": "playwright-python (roadmap); executed as simulation in this build",
    });
    let plaintext = serde_json::to_vec(&package).unwrap();
    let aad = crate::vault::Vault::aad_for(id, version);
    let envelope = app.vault.seal(&plaintext, aad.as_bytes());
    let envelope_hex = hex::encode(&envelope);
    let package_hash = hex::encode(Sha256::digest(&envelope));

    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO recipe_versions(recipe_id, version, sealed_package, package_hash, created_by, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![id, version, envelope_hex, package_hash, ctx.username, now],
    )?;
    let policy_result = json!({"ok": true, "violations": [], "warnings": outcome.warnings});
    conn.execute(
        "UPDATE recipes SET status='published', version=?2, sealed_package=?3, package_hash=?4,
             policy_result=?5, updated_at=?6 WHERE id=?1",
        rusqlite::params![
            id,
            version,
            envelope_hex,
            package_hash,
            policy_result.to_string(),
            now
        ],
    )?;
    audit::record(
        &conn,
        &ctx.username,
        "recipe_published",
        &format!("recipe:{name}"),
        "ok",
        &format!("v{version} sealed (AES-256-GCM), hash={package_hash}"),
    )?;
    Ok(Json(json!({
        "ok": true, "version": version, "package_hash": package_hash,
        "warnings": outcome.warnings,
    })))
}

pub async fn versions(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT version, package_hash, created_by, created_at FROM recipe_versions
         WHERE recipe_id=?1 ORDER BY version DESC",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![id], |r| {
            Ok(json!({
                "version": r.get::<_, i64>(0)?,
                "package_hash": r.get::<_, String>(1)?,
                "created_by": r.get::<_, String>(2)?,
                "created_at": r.get::<_, String>(3)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"versions": rows})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_rejects_bad_recipes() {
        let steps = vec![
            json!({"name": "open", "kind": "navigate", "ms": 500}),
            json!({"name": "submit", "kind": "submit", "ms": 300}),
            json!({"name": "oops", "kind": "click", "ms": 300}),
        ];
        let out = policy_check("example.com", &steps);
        assert!(!out.ok);
        assert!(out.violations.iter().any(|v| v.contains("final step")));

        let mut bad = steps.clone();
        bad[1]["kind"] = json!("shell_exec");
        let out = policy_check("example.com", &bad);
        assert!(out.violations.iter().any(|v| v.contains("unknown kind")));
    }

    #[test]
    fn policy_warns_on_sensitive_fields() {
        let steps = vec![
            json!({"name": "Fill password", "kind": "fill", "ms": 300}),
            json!({"name": "Submit", "kind": "submit", "ms": 300}),
        ];
        let out = policy_check("example.com", &steps);
        assert!(out.ok);
        assert!(out.warnings.iter().any(|w| w.contains("sensitive")));
    }
}
