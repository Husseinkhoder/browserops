use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::audit;
use crate::auth::{require_operator, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::App;

const KINDS: &[&str] = &["proxy", "wireguard", "proton", "expressvpn"];

/// Egress metadata registry. Secrets are NEVER stored here — only a
/// `secret_ref` alias pointing at the OS keychain (Windows Credential
/// Manager on Windows). Every row starts `unverified`; probing adapters and
/// tunnel bring-up are provider-specific and pending in this build.
pub async fn list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, label, kind, scope, host, port, secret_ref, status, created_at
         FROM egress_profiles ORDER BY id DESC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "label": r.get::<_, String>(1)?,
                "kind": r.get::<_, String>(2)?,
                "scope": r.get::<_, String>(3)?,
                "host": r.get::<_, String>(4)?,
                "port": r.get::<_, Option<i64>>(5)?,
                "secret_ref": r.get::<_, String>(6)?,
                "status": r.get::<_, String>(7)?,
                "created_at": r.get::<_, String>(8)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"egress": rows})))
}

#[derive(Deserialize)]
pub struct EgressBody {
    pub label: String,
    pub kind: String,
    pub scope: Option<String>,
    pub host: Option<String>,
    pub port: Option<i64>,
    pub secret_ref: Option<String>,
}

pub async fn create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<EgressBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let label = body.label.trim();
    if label.is_empty() || label.len() > 80 {
        return Err(ApiError::invalid("Label must be 1-80 characters"));
    }
    if !KINDS.contains(&body.kind.as_str()) {
        return Err(ApiError::invalid(
            "Kind must be proxy, wireguard, proton or expressvpn",
        ));
    }
    let scope = body.scope.unwrap_or_else(|| "profile".to_string());
    if scope != "profile" && scope != "host" {
        return Err(ApiError::invalid("Scope must be profile or host"));
    }
    if let Some(p) = body.port {
        if !(1..=65535).contains(&p) {
            return Err(ApiError::invalid("Port must be 1-65535"));
        }
    }
    if body
        .secret_ref
        .as_deref()
        .map(|s| s.len() > 120)
        .unwrap_or(false)
    {
        return Err(ApiError::invalid("Secret reference alias too long"));
    }

    let conn = app.db.0.lock().unwrap();
    conn.execute(
        "INSERT INTO egress_profiles(label, kind, scope, host, port, secret_ref, status, created_by, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, 'unverified', ?7, ?8)",
        rusqlite::params![
            label,
            body.kind,
            scope,
            body.host.unwrap_or_default(),
            body.port,
            body.secret_ref.unwrap_or_default(),
            ctx.username,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let id = conn.last_insert_rowid();
    audit::record(
        &conn,
        &ctx.username,
        "egress_created",
        &format!("egress:{label}"),
        "ok",
        &format!("kind={} scope={scope}", body.kind),
    )?;
    Ok(Json(
        json!({"id": id, "label": label, "status": "unverified"}),
    ))
}

#[derive(Deserialize)]
pub struct UpdateEgress {
    pub label: Option<String>,
    pub scope: Option<String>,
    pub host: Option<String>,
    pub port: Option<i64>,
    pub secret_ref: Option<String>,
}

pub async fn update(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateEgress>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let label: String = conn
        .query_row(
            "SELECT label FROM egress_profiles WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Egress profile not found"))?;
    if let Some(l) = &body.label {
        conn.execute(
            "UPDATE egress_profiles SET label=?2 WHERE id=?1",
            rusqlite::params![id, l.trim()],
        )?;
    }
    if let Some(s) = &body.scope {
        if s != "profile" && s != "host" {
            return Err(ApiError::invalid("Scope must be profile or host"));
        }
        conn.execute(
            "UPDATE egress_profiles SET scope=?2 WHERE id=?1",
            rusqlite::params![id, s],
        )?;
    }
    if let Some(h) = &body.host {
        conn.execute(
            "UPDATE egress_profiles SET host=?2 WHERE id=?1",
            rusqlite::params![id, h],
        )?;
    }
    if let Some(p) = body.port {
        if !(1..=65535).contains(&p) {
            return Err(ApiError::invalid("Port must be 1-65535"));
        }
        conn.execute(
            "UPDATE egress_profiles SET port=?2 WHERE id=?1",
            rusqlite::params![id, p],
        )?;
    }
    if let Some(sr) = &body.secret_ref {
        conn.execute(
            "UPDATE egress_profiles SET secret_ref=?2, status='unverified' WHERE id=?1",
            rusqlite::params![id, sr],
        )?;
    }
    audit::record(
        &conn,
        &ctx.username,
        "egress_updated",
        &format!("egress:{label}"),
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
            "SELECT label FROM egress_profiles WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Egress profile not found"))?;
    conn.execute(
        "DELETE FROM egress_profiles WHERE id=?1",
        rusqlite::params![id],
    )?;
    audit::record(
        &conn,
        &ctx.username,
        "egress_deleted",
        &format!("egress:{label}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}
