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
    };
    let run_id = runner::start_run(&app, &ctx.username, &input)?;
    Ok(Json(json!({"id": run_id})))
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
