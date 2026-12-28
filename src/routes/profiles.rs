use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::audit;
use crate::auth::{require_operator, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::App;

const ENGINES: &[&str] = &["fixture", "donut", "camoufox"];
const OS_TARGETS: &[&str] = &["windows", "macos", "linux", "android", "ios"];

pub async fn list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT p.id, p.label, p.engine, p.os_target, p.workspace_id, w.name, p.notes, p.status,
                p.provider_id, p.fingerprint_json, p.created_at
         FROM browser_profiles p LEFT JOIN workspaces w ON w.id = p.workspace_id
         ORDER BY p.id DESC",
    )?;
    let profiles = stmt
        .query_map([], |r| {
            let fp_json: String = r.get(9)?;
            let fp: Option<serde_json::Value> = serde_json::from_str(&fp_json).unwrap_or(None);
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "label": r.get::<_, String>(1)?,
                "engine": r.get::<_, String>(2)?,
                "os_target": r.get::<_, String>(3)?,
                "workspace_id": r.get::<_, Option<i64>>(4)?,
                "workspace": r.get::<_, Option<String>>(5)?,
                "notes": r.get::<_, String>(6)?,
                "status": r.get::<_, String>(7)?,
                "provider_id": r.get::<_, Option<i64>>(8)?,
                "fingerprint": fp,
                "created_at": r.get::<_, String>(10)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"profiles": profiles})))
}

#[derive(Deserialize)]
pub struct ProfileBody {
    pub label: String,
    pub engine: String,
    pub os_target: Option<String>,
    pub workspace_id: Option<i64>,
    pub notes: Option<String>,
    /// v0.2 F5: per-profile fingerprint identity (manual or suggested).
    pub fingerprint: Option<crate::fingerprint::Fingerprint>,
    /// v02 F1: provider used for live runs of this profile.
    pub provider_id: Option<i64>,
}

pub async fn create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<ProfileBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let label = body.label.trim();
    if label.is_empty() || label.len() > 80 {
        return Err(ApiError::invalid("Profile label must be 1-80 characters"));
    }
    if !ENGINES.contains(&body.engine.as_str()) {
        return Err(ApiError::invalid(
            "Engine must be fixture, donut or camoufox",
        ));
    }
    let os = body.os_target.unwrap_or_else(|| "windows".to_string());
    if !OS_TARGETS.contains(&os.as_str()) {
        return Err(ApiError::invalid(
            "OS target must be windows, macos, linux, android or ios",
        ));
    }
    // Capability honesty: only the local fixture engine is implemented in this
    // build; Donut/Camoufox adapters are pending (see PROVIDER_MATRIX.md).
    let status = match body.engine.as_str() {
        "fixture" => "ready (simulation)",
        _ => "adapter pending",
    };

    let conn = app.db.0.lock().unwrap();
    if let Some(ws) = body.workspace_id {
        let ok: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM workspaces WHERE id=?1",
                rusqlite::params![ws],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if ok == 0 {
            return Err(ApiError::invalid("Workspace does not exist"));
        }
    }
    let fp: crate::fingerprint::Fingerprint = body
        .fingerprint
        .unwrap_or_else(|| crate::fingerprint::Fingerprint::suggest(&os));
    let (critical, _) = fp.coherence_issues();
    if !critical.is_empty() {
        return Err(ApiError::invalid(format!(
            "Fingerprint is not coherent: {}",
            critical.join("; ")
        )));
    }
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
    conn.execute(
        "INSERT INTO browser_profiles(label, engine, os_target, workspace_id, notes, status, provider_id, fingerprint_json, created_by, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        rusqlite::params![
            label,
            body.engine,
            os,
            body.workspace_id,
            body.notes.unwrap_or_default(),
            status,
            body.provider_id,
            serde_json::to_string(&fp).unwrap(),
            ctx.username,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let id = conn.last_insert_rowid();
    audit::record(
        &conn,
        &ctx.username,
        "profile_created",
        &format!("profile:{label}"),
        "ok",
        &format!(
            "engine={} os={os} provider={} fp={}/{}",
            body.engine,
            body.provider_id
                .map(|p| p.to_string())
                .unwrap_or_else(|| "none".into()),
            fp.os,
            fp.timezone
        ),
    )?;
    Ok(Json(json!({"id": id, "label": label, "status": status})))
}

#[derive(Deserialize)]
pub struct UpdateProfile {
    pub label: Option<String>,
    pub os_target: Option<String>,
    pub workspace_id: Option<i64>,
    pub notes: Option<String>,
    pub fingerprint: Option<crate::fingerprint::Fingerprint>,
    pub provider_id: Option<i64>,
}

pub async fn update(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateProfile>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let label: String = conn
        .query_row(
            "SELECT label FROM browser_profiles WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Profile not found"))?;
    if let Some(l) = &body.label {
        let l = l.trim();
        if l.is_empty() || l.len() > 80 {
            return Err(ApiError::invalid("Profile label must be 1-80 characters"));
        }
        conn.execute(
            "UPDATE browser_profiles SET label=?2 WHERE id=?1",
            rusqlite::params![id, l],
        )?;
    }
    if let Some(os) = &body.os_target {
        if !OS_TARGETS.contains(&os.as_str()) {
            return Err(ApiError::invalid("Unknown OS target"));
        }
        conn.execute(
            "UPDATE browser_profiles SET os_target=?2 WHERE id=?1",
            rusqlite::params![id, os],
        )?;
    }
    if let Some(ws) = body.workspace_id {
        conn.execute(
            "UPDATE browser_profiles SET workspace_id=?2 WHERE id=?1",
            rusqlite::params![id, ws],
        )?;
    }
    if let Some(n) = &body.notes {
        conn.execute(
            "UPDATE browser_profiles SET notes=?2 WHERE id=?1",
            rusqlite::params![id, n],
        )?;
    }
    if let Some(pid) = body.provider_id {
        conn.execute(
            "UPDATE browser_profiles SET provider_id=?2 WHERE id=?1",
            rusqlite::params![id, pid],
        )?;
    }
    if let Some(fp) = body.fingerprint {
        let (critical, _) = fp.coherence_issues();
        if !critical.is_empty() {
            return Err(ApiError::invalid(format!(
                "Fingerprint is not coherent: {}",
                critical.join("; ")
            )));
        }
        conn.execute(
            "UPDATE browser_profiles SET fingerprint_json=?2 WHERE id=?1",
            rusqlite::params![id, serde_json::to_string(&fp).unwrap()],
        )?;
    }
    audit::record(
        &conn,
        &ctx.username,
        "profile_updated",
        &format!("profile:{label}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}

pub async fn remove(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let label: String = conn
        .query_row(
            "SELECT label FROM browser_profiles WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Profile not found"))?;
    conn.execute(
        "DELETE FROM browser_profiles WHERE id=?1",
        rusqlite::params![id],
    )?;
    audit::record(
        &conn,
        &ctx.username,
        "profile_deleted",
        &format!("profile:{label}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// v0.2 F5 — fingerprint suggestion + live check
// ---------------------------------------------------------------------------

/// Picks a coherent fingerprint set for the profile's OS target. Does not
/// save — the profile editor shows it and the operator saves deliberately.
pub async fn fingerprint_suggest(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let os: String = conn
        .query_row(
            "SELECT os_target FROM browser_profiles WHERE id = ?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Profile not found"))?;
    drop(conn);
    let fp = crate::fingerprint::Fingerprint::suggest(&os);
    let (critical, warnings) = fp.coherence_issues();
    Ok(Json(json!({
        "suggested": serde_json::to_value(&fp).unwrap_or(json!({})),
        "critical": critical,
        "warnings": warnings,
    })))
}

/// Runs the profile's fingerprint against a real browser (F5 verification):
/// launches through a provider, injects the mask, measures, compares.
/// `provider_id` in the query string overrides the profile's provider.
pub async fn fingerprint_check(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<FpCheckQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let provider_id = match q.provider_id {
        Some(p) => p,
        None => {
            let conn = app.db.0.lock().unwrap();
            conn.query_row(
                "SELECT provider_id FROM browser_profiles WHERE id = ?1",
                rusqlite::params![id],
                |r| r.get::<_, Option<i64>>(0),
            )
            .map_err(|_| ApiError::not_found("Profile not found"))?
            .ok_or_else(|| {
                ApiError::invalid(
                    "No provider set on this profile — pass ?provider_id= or set one in Profiles",
                )
            })?
        }
    };
    let result = crate::runner::fingerprint_check(&app, id, provider_id).await?;
    let conn = app.db.0.lock().unwrap();
    audit::record(
        &conn,
        &ctx.username,
        "fingerprint_checked",
        &format!("profile:#{id}"),
        "ok",
        &format!(
            "provider={provider_id} critical={}",
            result["critical"].as_array().map(|a| a.len()).unwrap_or(0)
        ),
    )?;
    Ok(Json(result))
}

#[derive(Deserialize)]
pub struct FpCheckQuery {
    pub provider_id: Option<i64>,
}

/// OS-targeted suggestion for the create-profile modal (no profile needed).
pub async fn fingerprint_suggest_os(
    axum::extract::Query(q): axum::extract::Query<SuggestQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let os = q.os.unwrap_or_else(|| "windows".into());
    let fp = crate::fingerprint::Fingerprint::suggest(&os);
    let (critical, warnings) = fp.coherence_issues();
    Ok(Json(json!({
        "suggested": serde_json::to_value(&fp).unwrap_or(json!({})),
        "critical": critical,
        "warnings": warnings,
    })))
}

#[derive(Deserialize)]
pub struct SuggestQuery {
    pub os: Option<String>,
}
