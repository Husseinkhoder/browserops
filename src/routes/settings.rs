use axum::extract::State;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::audit;
use crate::auth::{require_admin, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::App;

pub async fn get_one(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let get = |k: &str| -> String {
        conn.query_row(
            "SELECT value FROM settings WHERE key=?1",
            rusqlite::params![k],
            |r| r.get(0),
        )
        .unwrap_or_default()
    };
    Ok(Json(json!({
        "captcha_mode": get("captcha_mode"),
        "require_submit_confirmation": get("require_submit_confirmation") != "0",
        "max_concurrent_runs": get("max_concurrent_runs").parse::<i64>().unwrap_or(2),
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

#[derive(Deserialize)]
pub struct UpdateSettings {
    pub captcha_mode: Option<String>,
    pub require_submit_confirmation: Option<bool>,
    pub max_concurrent_runs: Option<i64>,
}

pub async fn update(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<UpdateSettings>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();

    if let Some(mode) = &body.captcha_mode {
        if mode != "off" && mode != "auto" {
            return Err(ApiError::invalid("CAPTCHA mode must be 'off' or 'auto'"));
        }
        conn.execute(
            "INSERT INTO settings(key, value) VALUES('captcha_mode', ?1)
             ON CONFLICT(key) DO UPDATE SET value=?1",
            rusqlite::params![mode],
        )?;
    }
    if let Some(confirm) = body.require_submit_confirmation {
        conn.execute(
            "INSERT INTO settings(key, value) VALUES('require_submit_confirmation', ?1)
             ON CONFLICT(key) DO UPDATE SET value=?1",
            rusqlite::params![if confirm { "1" } else { "0" }],
        )?;
    }
    if let Some(max) = body.max_concurrent_runs {
        if !(1..=8).contains(&max) {
            return Err(ApiError::invalid("max_concurrent_runs must be 1-8"));
        }
        conn.execute(
            "INSERT INTO settings(key, value) VALUES('max_concurrent_runs', ?1)
             ON CONFLICT(key) DO UPDATE SET value=?1",
            rusqlite::params![max.to_string()],
        )?;
    }

    audit::record(
        &conn,
        &ctx.username,
        "settings_updated",
        "settings",
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}
