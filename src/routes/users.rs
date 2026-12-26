use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::audit;
use crate::auth::{
    hash_password, require_admin, validate_password, validate_username, AuthCtx, Role,
};
use crate::error::{ApiError, ApiResult};
use crate::App;

/// USERS — creation is reserved to administrators, forever.
pub async fn list(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT id, username, role, active, created_by, created_at FROM users ORDER BY id",
    )?;
    let users = stmt
        .query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "username": r.get::<_, String>(1)?,
                "role": r.get::<_, String>(2)?,
                "active": r.get::<_, i64>(3)? == 1,
                "created_by": r.get::<_, String>(4)?,
                "created_at": r.get::<_, String>(5)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"users": users})))
}

#[derive(Deserialize)]
pub struct CreateUser {
    pub username: String,
    pub password: String,
    pub role: String,
}

pub async fn create(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<CreateUser>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    validate_username(&body.username)?;
    validate_password(&body.password)?;
    let role = Role::parse(&body.role)
        .ok_or_else(|| ApiError::invalid("Role must be admin, operator or viewer"))?;

    let conn = app.db.0.lock().unwrap();
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM users WHERE username = ?1",
        rusqlite::params![body.username],
        |r| r.get(0),
    )?;
    if exists > 0 {
        return Err(ApiError::conflict(
            "USERNAME_TAKEN",
            "That username already exists",
        ));
    }
    let hash = hash_password(&body.password).map_err(ApiError::internal)?;
    conn.execute(
        "INSERT INTO users(username, password_hash, role, active, created_by, created_at)
         VALUES(?1, ?2, ?3, 1, ?4, ?5)",
        rusqlite::params![
            body.username,
            hash,
            role.as_str(),
            ctx.username,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    let id = conn.last_insert_rowid();
    audit::record(
        &conn,
        &ctx.username,
        "user_created",
        "users",
        "ok",
        &format!("user='{}' role={}", body.username, role.as_str()),
    )?;
    Ok(Json(json!({
        "id": id, "username": body.username, "role": role.as_str(), "active": true,
    })))
}

#[derive(Deserialize)]
pub struct UpdateUser {
    pub role: Option<String>,
    pub active: Option<bool>,
    pub password: Option<String>,
}

pub async fn update(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
    Json(body): Json<UpdateUser>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();

    let (username, current_role, active_now): (String, String, i64) = conn
        .query_row(
            "SELECT username, role, active FROM users WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| ApiError::not_found("User not found"))?;

    let mut changes: Vec<String> = Vec::new();

    if let Some(role_s) = &body.role {
        let new_role = Role::parse(role_s).ok_or_else(|| ApiError::invalid("Unknown role"))?;
        if Role::parse(&current_role) == Some(Role::Admin) && new_role != Role::Admin {
            let admins: i64 = conn.query_row(
                "SELECT COUNT(*) FROM users WHERE role='admin' AND active=1",
                [],
                |r| r.get(0),
            )?;
            if admins <= 1 {
                return Err(ApiError::conflict(
                    "LAST_ADMIN",
                    "Cannot demote the last active administrator",
                ));
            }
        }
        if Role::parse(&current_role) != Some(new_role) {
            conn.execute(
                "UPDATE users SET role = ?2 WHERE id = ?1",
                rusqlite::params![id, new_role.as_str()],
            )?;
            changes.push(format!("role\u{2192}{}", new_role.as_str()));
        }
    }

    if let Some(new_active) = body.active {
        if !new_active && id == ctx.user_id {
            return Err(ApiError::conflict(
                "SELF_DEACTIVATE",
                "You cannot deactivate your own account",
            ));
        }
        if !new_active && active_now == 1 && current_role == "admin" {
            let admins: i64 = conn.query_row(
                "SELECT COUNT(*) FROM users WHERE role='admin' AND active=1",
                [],
                |r| r.get(0),
            )?;
            if admins <= 1 {
                return Err(ApiError::conflict(
                    "LAST_ADMIN",
                    "Cannot deactivate the last active administrator",
                ));
            }
        }
        conn.execute(
            "UPDATE users SET active = ?2 WHERE id = ?1",
            rusqlite::params![id, new_active as i64],
        )?;
        if !new_active {
            conn.execute(
                "DELETE FROM sessions WHERE user_id = ?1",
                rusqlite::params![id],
            )?;
        }
        changes.push(
            if new_active {
                "activated"
            } else {
                "deactivated"
            }
            .to_string(),
        );
    }

    if let Some(pw) = &body.password {
        validate_password(pw)?;
        let hash = hash_password(pw).map_err(ApiError::internal)?;
        conn.execute(
            "UPDATE users SET password_hash = ?2 WHERE id = ?1",
            rusqlite::params![id, hash],
        )?;
        conn.execute(
            "DELETE FROM sessions WHERE user_id = ?1",
            rusqlite::params![id],
        )?;
        changes.push("password reset".to_string());
    }

    if changes.is_empty() {
        return Err(ApiError::bad_request("No changes requested"));
    }
    audit::record(
        &conn,
        &ctx.username,
        "user_updated",
        &format!("user:{username}"),
        "ok",
        &changes.join(", "),
    )?;
    Ok(Json(json!({"ok": true, "changes": changes})))
}

pub async fn remove(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let conn = app.db.0.lock().unwrap();
    let (username, role, active): (String, String, i64) = conn
        .query_row(
            "SELECT username, role, active FROM users WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| ApiError::not_found("User not found"))?;
    if id == ctx.user_id {
        return Err(ApiError::conflict(
            "SELF_DELETE",
            "You cannot delete your own account",
        ));
    }
    if role == "admin" && active == 1 {
        let admins: i64 = conn.query_row(
            "SELECT COUNT(*) FROM users WHERE role='admin' AND active=1",
            [],
            |r| r.get(0),
        )?;
        if admins <= 1 {
            return Err(ApiError::conflict(
                "LAST_ADMIN",
                "Cannot delete the last active administrator",
            ));
        }
    }
    conn.execute("DELETE FROM users WHERE id = ?1", rusqlite::params![id])?;
    audit::record(
        &conn,
        &ctx.username,
        "user_deleted",
        &format!("user:{username}"),
        "ok",
        "",
    )?;
    Ok(Json(json!({"ok": true})))
}
