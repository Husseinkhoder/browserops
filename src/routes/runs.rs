use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::auth::{require_operator, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::runner;
use crate::App;

/// Shared with routes/mod.rs for the overview counts.
pub const ACTIVE_STATES_SQL: &str =
    "('queued','preflight','launching','running','waiting_for_human')";

pub async fn list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, recipe_id, recipe_name, profile_label, status, mode, error_code,
                gate_required, started_by, started_at, finished_at
         FROM runs ORDER BY id DESC LIMIT 100",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "recipe_id": r.get::<_, i64>(1)?,
                "recipe": r.get::<_, String>(2)?,
                "profile": r.get::<_, String>(3)?,
                "status": r.get::<_, String>(4)?,
                "mode": r.get::<_, String>(5)?,
                "error_code": r.get::<_, Option<String>>(6)?,
                "gate_required": r.get::<_, i64>(7)? == 1,
                "started_by": r.get::<_, String>(8)?,
                "started_at": r.get::<_, String>(9)?,
                "finished_at": r.get::<_, Option<String>>(10)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"runs": rows})))
}

pub async fn get_one(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let run: serde_json::Value = conn
        .query_row(
            "SELECT id, recipe_id, recipe_name, profile_label, status, mode, error_code,
                    gate_required, started_by, started_at, finished_at
             FROM runs WHERE id=?1",
            rusqlite::params![id],
            |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "recipe_id": r.get::<_, i64>(1)?,
                    "recipe": r.get::<_, String>(2)?,
                    "profile": r.get::<_, String>(3)?,
                    "status": r.get::<_, String>(4)?,
                    "mode": r.get::<_, String>(5)?,
                    "error_code": r.get::<_, Option<String>>(6)?,
                    "gate_required": r.get::<_, i64>(7)? == 1,
                    "started_by": r.get::<_, String>(8)?,
                    "started_at": r.get::<_, String>(9)?,
                    "finished_at": r.get::<_, Option<String>>(10)?,
                }))
            },
        )
        .map_err(|_| ApiError::not_found("Run not found"))?;
    let mut stmt = conn.prepare(
        "SELECT idx, name, kind, status, detail, started_at, finished_at
         FROM run_steps WHERE run_id=?1 ORDER BY idx",
    )?;
    let steps = stmt
        .query_map(rusqlite::params![id], |r| {
            Ok(json!({
                "idx": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "kind": r.get::<_, String>(2)?,
                "status": r.get::<_, String>(3)?,
                "detail": r.get::<_, String>(4)?,
                "started_at": r.get::<_, Option<String>>(5)?,
                "finished_at": r.get::<_, Option<String>>(6)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"run": run, "steps": steps})))
}

#[derive(Deserialize)]
pub struct CreateRun {
    pub recipe_id: i64,
    pub profile_id: i64,
    pub egress_id: Option<i64>,
    /// v0.2: live mode runs through a configured provider; None = simulation.
    pub provider_id: Option<i64>,
    /// v0.2 F4: start recording as soon as the live session is ready.
    pub recorded: Option<bool>,
}

pub async fn create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<CreateRun>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let input = runner::RunInput {
        recipe_id: body.recipe_id,
        profile_id: body.profile_id,
        egress_id: body.egress_id,
        provider_id: body.provider_id,
        recorded: body.recorded.unwrap_or(false),
    };
    let run_id = runner::start_run(&app, &ctx.username, &input)?;
    Ok(Json(json!({"id": run_id})))
}

// ---------------------------------------------------------------------------
// v0.2 F4 — recorder switch + convert
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct RecordAction {
    /// "start" | "stop"
    pub action: String,
}

pub async fn record(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(body): Json<RecordAction>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    match body.action.as_str() {
        "start" => runner::start_recording(&app, &ctx.username, id)?,
        "stop" => runner::stop_recording(&app, &ctx.username, id)?,
        other => {
            return Err(ApiError::invalid(format!(
                "action must be 'start' or 'stop', got '{other}'"
            )))
        }
    }
    Ok(Json(json!({"ok": true, "action": body.action})))
}

/// Stop & convert: turns the captured recording into an editable step
/// preview the UI can drop/reorder and then save as a recipe.
pub async fn convert(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let preview = runner::convert_recording(&app, id)?;
    Ok(Json(preview))
}

// ---------------------------------------------------------------------------
// v0.2 F3 — element explorer
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct ExploreBody {
    pub url: String,
    pub provider_id: i64,
    pub profile_id: Option<i64>,
}

pub async fn explore(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<ExploreBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let url = body.url.trim().to_string();
    if url.len() > 2000 {
        return Err(ApiError::invalid("URL too long"));
    }
    let id =
        runner::run_explore(&app, &ctx.username, &url, body.provider_id, body.profile_id).await?;
    let conn = app.db.0.lock().unwrap();
    let payload: String = conn
        .query_row(
            "SELECT payload_json FROM explore_snapshots WHERE id = ?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Snapshot not found"))?;
    let payload: serde_json::Value = serde_json::from_str(&payload).unwrap_or(json!({}));
    Ok(Json(json!({"id": id, "payload": payload})))
}

#[derive(Deserialize)]
pub struct ListQuery {
    limit: Option<i64>,
}

pub async fn explore_list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    axum::extract::Query(q): axum::extract::Query<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let conn = app.db.0.lock().unwrap();
    let sql = format!(
        "SELECT id, url, host, created_by, created_at FROM explore_snapshots ORDER BY id DESC LIMIT {limit}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "url": r.get::<_, String>(1)?,
                "host": r.get::<_, String>(2)?,
                "created_by": r.get::<_, String>(3)?,
                "created_at": r.get::<_, String>(4)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"snapshots": rows})))
}

pub async fn explore_get(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let (url, payload): (String, String) = conn
        .query_row(
            "SELECT url, payload_json FROM explore_snapshots WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| ApiError::not_found("Snapshot not found"))?;
    let payload: serde_json::Value = serde_json::from_str(&payload).unwrap_or(json!({}));
    Ok(Json(json!({"id": id, "url": url, "payload": payload})))
}

pub async fn approve(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    runner::approve_gate(&app, &ctx.username, id)?;
    Ok(Json(json!({"ok": true})))
}

pub async fn cancel(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    runner::cancel_run(&app, &ctx.username, id)?;
    Ok(Json(json!({"ok": true})))
}
