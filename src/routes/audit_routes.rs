use axum::extract::State;
use axum::{Extension, Json};
use serde_json::json;
use std::sync::Arc;

use crate::auth::{require_admin, AuthCtx};
use crate::error::ApiResult;
use crate::App;

pub async fn list(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let chain_ok = crate::audit::verify_chain(&conn).unwrap_or(false);
    let mut stmt = conn.prepare(
        "SELECT id, ts, actor, action, scope, result, details, hash, prev_hash
         FROM audit_events ORDER BY id DESC LIMIT 200",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "ts": r.get::<_, String>(1)?,
                "actor": r.get::<_, String>(2)?,
                "action": r.get::<_, String>(3)?,
                "scope": r.get::<_, String>(4)?,
                "result": r.get::<_, String>(5)?,
                "details": r.get::<_, String>(6)?,
                "hash": r.get::<_, String>(7)?,
                "prev_hash": r.get::<_, String>(8)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"events": rows, "chain_ok": chain_ok})))
}
