use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

use crate::audit;
use crate::auth::{require_operator, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::explore as explorer;
use crate::routes::workspaces;
use crate::App;

/// Extract the full element surface of a URL before marking steps (F3).
/// The target host must be authorized (allowlist or local loopback).
pub async fn create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<ExploreBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let url = body.url.trim().to_string();
    let host = workspaces::host_of_url(&url)?;
    guard_host(&app, &host)?;

    let provider_id = body.provider_id.ok_or_else(|| {
        ApiError::invalid("Select a provider with a real browser (Chromium or Donut)")
    })?;
    let (kind, cfg, provider_label) = crate::routes::providers::load_provider(&app, provider_id)?;

    let mask = fingerprint_mask(&app, body.profile_id).await;
    let launch = crate::providers::launch_cdp(kind, &cfg)
        .await
        .map_err(launch_err)?;

    let payload = tokio::time::timeout(
        Duration::from_secs(90),
        explorer::capture(launch, &url, mask),
    )
    .await
    .map_err(|_| {
        ApiError::new(
            axum::http::StatusCode::GATEWAY_TIMEOUT,
            "EXPLORER_TIMEOUT",
            "Exploration exceeded 90s",
        )
    })?
    .map_err(|e| {
        ApiError::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "EXPLORER_FAILED",
            e,
        )
    })?;

    let conn = app.db.0.lock().unwrap();
    conn.execute(
        "INSERT INTO explore_snapshots(url, host, profile_id, provider_id, payload_json, created_by, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            url,
            host,
            body.profile_id,
            Some(provider_id),
            payload.to_string(),
            ctx.username,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let id = conn.last_insert_rowid();
    audit::record(
        &conn,
        &ctx.username,
        "page_explored",
        &format!("explore:#{id}"),
        "ok",
        &format!("url='{url}' provider={provider_label}"),
    )?;
    Ok(Json(json!({"id": id, "payload": payload})))
}

pub async fn get_one(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let (url, payload): (String, String) = conn
        .query_row(
            "SELECT url, payload_json FROM explore_snapshots WHERE id=?1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| ApiError::not_found("Snapshot not found"))?;
    let payload: serde_json::Value = serde_json::from_str(&payload).unwrap_or(json!({}));
    Ok(Json(json!({"id": id, "url": url, "payload": payload})))
}

#[derive(Deserialize)]
pub struct ListQuery {
    limit: Option<i64>,
}

pub async fn list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
    Query(q): Query<ListQuery>,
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

pub fn guard_host(app: &Arc<App>, host: &str) -> ApiResult<()> {
    let local = host == "localhost" || host == "127.0.0.1" || host.starts_with("127.");
    if local {
        return Ok(());
    }
    let conn = app.db.0.lock().unwrap();
    if workspaces::any_allowed(&conn, host).unwrap_or(false) {
        Ok(())
    } else {
        Err(ApiError::denied(
            "DOMAIN_NOT_AUTHORIZED",
            format!("Host '{host}' is not authorized in any workspace allowlist"),
        ))
    }
}

/// Builds the fingerprint mask script for a profile (F5 hook into F3/F4).
pub async fn fingerprint_mask(app: &Arc<App>, profile_id: Option<i64>) -> Option<String> {
    let pid = profile_id?;
    let conn = app.db.0.lock().unwrap();
    let fp_json: String = conn
        .query_row(
            "SELECT fp_json FROM browser_profiles WHERE id=?1",
            rusqlite::params![pid],
            |r| r.get(0),
        )
        .ok()?;
    let fp: crate::fingerprint::Fingerprint = serde_json::from_str(&fp_json).ok()?;
    Some(crate::fingerprint::mask_script(&fp))
}

fn launch_err(e: String) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "PROVIDER_LAUNCH_FAILED",
        e,
    )
}

#[derive(Deserialize)]
pub struct ExploreBody {
    pub url: String,
    pub provider_id: Option<i64>,
    pub profile_id: Option<i64>,
}
