use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::audit;
use crate::auth::{require_admin, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::App;

/// Workspaces own the authorization allowlist. Reads are open to any signed-in
/// user; writes are admin-only because allowlist changes change what the tool
/// is allowed to touch.
pub async fn list(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, name, description, confirm_before_submit, created_at FROM workspaces ORDER BY id",
    )?;
    let mut workspaces = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "description": r.get::<_, String>(2)?,
                "confirm_before_submit": r.get::<_, i64>(3)? == 1,
                "created_at": r.get::<_, String>(4)?,
                "domains": [],
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut dstmt = conn.prepare(
        "SELECT id, domain, acknowledged_by, created_at FROM workspace_domains
         WHERE workspace_id = ?1 ORDER BY id",
    )?;
    for ws in &mut workspaces {
        let id = ws["id"].as_i64().unwrap_or(0);
        let domains = dstmt
            .query_map(rusqlite::params![id], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "domain": r.get::<_, String>(1)?,
                    "acknowledged_by": r.get::<_, String>(2)?,
                    "created_at": r.get::<_, String>(3)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        ws["domains"] = serde_json::Value::Array(domains);
    }
    Ok(Json(json!({"workspaces": workspaces})))
}

#[derive(Deserialize)]
pub struct WorkspaceBody {
    pub name: String,
    pub description: Option<String>,
}

pub async fn create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<WorkspaceBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let name = body.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(ApiError::invalid("Workspace name must be 1-64 characters"));
    }
    let conn = app.db.0.lock().unwrap();
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workspaces WHERE name = ?1",
        rusqlite::params![name],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Err(ApiError::conflict(
            "NAME_TAKEN",
            "A workspace with that name exists",
        ));
    }
    conn.execute(
        "INSERT INTO workspaces(name, description, created_at) VALUES(?1, ?2, ?3)",
        rusqlite::params![
            name,
            body.description.unwrap_or_default(),
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let id = conn.last_insert_rowid();
    audit::record(
        &conn,
        &ctx.username,
        "workspace_created",
        &format!("workspace:{name}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"id": id, "name": name})))
}

#[derive(Deserialize)]
pub struct UpdateWorkspace {
    pub name: Option<String>,
    pub description: Option<String>,
    pub confirm_before_submit: Option<bool>,
}

pub async fn update(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateWorkspace>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let name: String = conn
        .query_row(
            "SELECT name FROM workspaces WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Workspace not found"))?;
    if let Some(n) = &body.name {
        let n = n.trim();
        if n.is_empty() || n.len() > 64 {
            return Err(ApiError::invalid("Workspace name must be 1-64 characters"));
        }
        conn.execute(
            "UPDATE workspaces SET name=?2 WHERE id=?1",
            rusqlite::params![id, n],
        )?;
    }
    if let Some(d) = &body.description {
        conn.execute(
            "UPDATE workspaces SET description=?2 WHERE id=?1",
            rusqlite::params![id, d],
        )?;
    }
    if let Some(c) = body.confirm_before_submit {
        conn.execute(
            "UPDATE workspaces SET confirm_before_submit=?2 WHERE id=?1",
            rusqlite::params![id, c as i64],
        )?;
    }
    audit::record(
        &conn,
        &ctx.username,
        "workspace_updated",
        &format!("workspace:{name}"),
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
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let name: String = conn
        .query_row(
            "SELECT name FROM workspaces WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Workspace not found"))?;
    conn.execute("DELETE FROM workspaces WHERE id=?1", rusqlite::params![id])?;
    audit::record(
        &conn,
        &ctx.username,
        "workspace_deleted",
        &format!("workspace:{name}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct AddDomain {
    pub domain: String,
    /// Must be explicitly true: adding a domain is an authorization act and is
    /// recorded in the audit log with the acknowledging user.
    pub acknowledge: bool,
}

pub async fn add_domain(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(body): Json<AddDomain>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let domain = normalize_domain(&body.domain)?;
    if !body.acknowledge {
        return Err(ApiError::invalid(
            "You must acknowledge that this domain is authorized for testing before adding it",
        ));
    }
    let conn = app.db.0.lock().unwrap();
    let ws_name: String = conn
        .query_row(
            "SELECT name FROM workspaces WHERE id=?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Workspace not found"))?;
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workspace_domains WHERE workspace_id=?1 AND domain=?2 COLLATE NOCASE",
        rusqlite::params![id, domain],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Err(ApiError::conflict(
            "DOMAIN_EXISTS",
            "Domain already in this allowlist",
        ));
    }
    conn.execute(
        "INSERT INTO workspace_domains(workspace_id, domain, acknowledged_by, created_at)
         VALUES(?1, ?2, ?3, ?4)",
        rusqlite::params![id, domain, ctx.username, chrono::Utc::now().to_rfc3339()],
    )?;
    let did = conn.last_insert_rowid();
    audit::record(
        &conn,
        &ctx.username,
        "domain_added",
        &format!("workspace:{ws_name}"),
        "ok",
        &format!("domain='{domain}' acknowledged=true"),
    )?;
    Ok(Json(json!({"id": did, "domain": domain})))
}

pub async fn remove_domain(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path((id, domain_id)): Path<(i64, i64)>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let domain: String = conn
        .query_row(
            "SELECT domain FROM workspace_domains WHERE id=?1 AND workspace_id=?2",
            rusqlite::params![domain_id, id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("Domain not found"))?;
    conn.execute(
        "DELETE FROM workspace_domains WHERE id=?1",
        rusqlite::params![domain_id],
    )?;
    audit::record(
        &conn,
        &ctx.username,
        "domain_removed",
        "workspaces",
        "ok",
        &format!("domain='{domain}'"),
    )?;
    Ok(Json(json!({"ok": true})))
}

pub fn normalize_domain(raw: &str) -> ApiResult<String> {
    let mut d = raw.trim().to_lowercase();
    if let Some(rest) = d.strip_prefix("https://") {
        d = rest.to_string();
    } else if let Some(rest) = d.strip_prefix("http://") {
        d = rest.to_string();
    }
    let d = d.trim_end_matches('/').to_string();
    if d.is_empty() || d.len() > 253 {
        return Err(ApiError::invalid("Invalid domain"));
    }
    if !d.split('.').all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }) && d != "localhost"
        && !d.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return Err(ApiError::invalid(
            "Enter a bare hostname like example.com (no scheme, no path)",
        ));
    }
    Ok(d)
}
