use axum::extract::State;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::audit;
use crate::auth::{require_admin, require_operator, AuthCtx};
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
    let ai_cap: i64 = conn
        .query_row("SELECT daily_cap FROM ai_settings WHERE id = 1", [], |r| {
            r.get(0)
        })
        .unwrap_or(100);
    Ok(Json(json!({
        "captcha_mode": get("captcha_mode"),
        "ai_daily_cap": ai_cap,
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

// ---------------------------------------------------------------------------
// v0.2 F1 — browser providers (chromium / donut / camoufox)
// ---------------------------------------------------------------------------

const PROVIDER_KINDS: &[&str] = &["chromium", "donut", "camoufox"];

pub async fn providers_list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, kind, name, executable_path, base_url, profile_ref, headless, enabled,
                (api_key_sealed != '') AS has_key, created_at
         FROM providers ORDER BY id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "kind": r.get::<_, String>(1)?,
                "name": r.get::<_, String>(2)?,
                "executable_path": r.get::<_, String>(3)?,
                "base_url": r.get::<_, String>(4)?,
                "profile_ref": r.get::<_, String>(5)?,
                "headless": r.get::<_, i64>(6)? == 1,
                "enabled": r.get::<_, i64>(7)? == 1,
                "has_api_key": r.get::<_, i64>(8)? == 1,
                "created_at": r.get::<_, String>(9)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"providers": rows})))
}

#[derive(Deserialize)]
pub struct ProviderBody {
    pub kind: String,
    pub name: String,
    pub executable_path: Option<String>,
    pub base_url: Option<String>,
    pub profile_ref: Option<String>,
    pub headless: Option<bool>,
    pub enabled: Option<bool>,
    /// Write-only: sealed into the vault with AAD provider:{id}; never
    /// returned by any API afterwards.
    pub api_key: Option<String>,
}

pub async fn providers_create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<ProviderBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let kind = body.kind.trim();
    if !PROVIDER_KINDS.contains(&kind) {
        return Err(ApiError::invalid(
            "Provider kind must be chromium, donut or camoufox",
        ));
    }
    let name = body.name.trim().to_string();
    if name.is_empty() || name.len() > 80 {
        return Err(ApiError::invalid("Provider name must be 1-80 characters"));
    }
    let conn = app.db.0.lock().unwrap();
    conn.execute(
        "INSERT INTO providers(kind, name, executable_path, base_url, profile_ref, headless, enabled, created_by, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            kind,
            name,
            body.executable_path.unwrap_or_default().trim(),
            body.base_url.unwrap_or_default().trim(),
            body.profile_ref.unwrap_or_default().trim(),
            body.headless.unwrap_or(false) as i64,
            body.enabled.unwrap_or(true) as i64,
            ctx.username,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let id = conn.last_insert_rowid();
    if let Some(key) = body
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    {
        let sealed = app
            .vault
            .seal(key.as_bytes(), format!("provider:{id}").as_bytes());
        conn.execute(
            "UPDATE providers SET api_key_sealed = ?2 WHERE id = ?1",
            rusqlite::params![id, hex::encode(&sealed)],
        )?;
    }
    audit::record(
        &conn,
        &ctx.username,
        "provider_created",
        &format!("provider:{name}"),
        "ok",
        &format!("kind={kind}"),
    )?;
    Ok(Json(json!({"id": id, "kind": kind, "name": name})))
}

pub async fn providers_update(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Json(body): Json<ProviderBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let name: String = conn
        .query_row(
            "SELECT name FROM providers WHERE id = ?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Provider not found"))?;
    {
        let n = body.name.trim();
        if n.is_empty() || n.len() > 80 {
            return Err(ApiError::invalid("Provider name must be 1-80 characters"));
        }
        conn.execute(
            "UPDATE providers SET name = ?2 WHERE id = ?1",
            rusqlite::params![id, n],
        )?;
    }
    if let Some(v) = &body.executable_path {
        conn.execute(
            "UPDATE providers SET executable_path = ?2 WHERE id = ?1",
            rusqlite::params![id, v.trim()],
        )?;
    }
    if let Some(v) = &body.base_url {
        conn.execute(
            "UPDATE providers SET base_url = ?2 WHERE id = ?1",
            rusqlite::params![id, v.trim()],
        )?;
    }
    if let Some(v) = &body.profile_ref {
        conn.execute(
            "UPDATE providers SET profile_ref = ?2 WHERE id = ?1",
            rusqlite::params![id, v.trim()],
        )?;
    }
    if let Some(v) = body.headless {
        conn.execute(
            "UPDATE providers SET headless = ?2 WHERE id = ?1",
            rusqlite::params![id, v as i64],
        )?;
    }
    if let Some(v) = body.enabled {
        conn.execute(
            "UPDATE providers SET enabled = ?2 WHERE id = ?1",
            rusqlite::params![id, v as i64],
        )?;
    }
    if let Some(key) = body.api_key.as_deref().map(str::trim) {
        if key.is_empty() {
            conn.execute(
                "UPDATE providers SET api_key_sealed = '' WHERE id = ?1",
                rusqlite::params![id],
            )?;
        } else {
            let sealed = app
                .vault
                .seal(key.as_bytes(), format!("provider:{id}").as_bytes());
            conn.execute(
                "UPDATE providers SET api_key_sealed = ?2 WHERE id = ?1",
                rusqlite::params![id, hex::encode(&sealed)],
            )?;
        }
    }
    audit::record(
        &conn,
        &ctx.username,
        "provider_updated",
        &format!("provider:{name}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}

pub async fn providers_remove(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let name: String = conn
        .query_row(
            "SELECT name FROM providers WHERE id = ?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Provider not found"))?;
    conn.execute("DELETE FROM providers WHERE id = ?1", rusqlite::params![id])?;
    audit::record(
        &conn,
        &ctx.username,
        "provider_deleted",
        &format!("provider:{name}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}

/// Health probe: resolves executables / reaches the Donut API / finds the
/// camoufox launcher. Result shown as the status dot in Providers.
pub async fn providers_probe(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let (kind, cfg, key, _name) = crate::runner::load_provider(&app, id)?;
    let outcome = crate::engine::probe(kind, &cfg, key.as_deref()).await;
    let conn = app.db.0.lock().unwrap();
    audit::record(
        &conn,
        &ctx.username,
        "provider_probed",
        &format!("provider:{_name}"),
        &outcome.status,
        &outcome.detail,
    )?;
    Ok(Json(json!({
        "id": id,
        "status": outcome.status,
        "detail": outcome.detail,
        "capability": kind.capability(),
    })))
}
