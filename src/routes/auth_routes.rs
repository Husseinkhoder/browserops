use axum::extract::State;
use axum::http::header::SET_COOKIE;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::audit;
use crate::auth::{
    self, clear_cookie, create_session, delete_session, hash_password, session_cookie,
    validate_password, validate_username, AuthCtx,
};
use crate::error::{ApiError, ApiResult};
use crate::App;

fn with_session_cookie(mut resp: Response, token: &str) -> Response {
    if let Ok(hv) = HeaderValue::from_str(&session_cookie(token)) {
        resp.headers_mut().append(SET_COOKIE, hv);
    }
    resp
}

/// Public boot endpoint: tells the SPA whether the first admin has been
/// created yet (first-run wizard) and which version is running.
pub async fn status(State(app): State<Arc<App>>) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let users: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
    Ok(Json(json!({
        "initialized": users > 0,
        "version": env!("CARGO_PKG_VERSION"),
        "app": "BrowserOps Console",
    })))
}

#[derive(Deserialize)]
pub struct SetupBody {
    pub username: String,
    pub password: String,
}

/// First-run setup: creates the very first administrator. Refuses if any user
/// already exists — from that point on, ONLY admins can create users.
pub async fn setup(
    State(app): State<Arc<App>>,
    Json(body): Json<SetupBody>,
) -> ApiResult<Response> {
    validate_username(&body.username)?;
    validate_password(&body.password)?;

    let conn = app.db.0.lock().unwrap();
    let users: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
    if users > 0 {
        return Err(ApiError::conflict(
            "SETUP_DONE",
            "Setup already completed. Users can only be created by an administrator in the Admin panel.",
        ));
    }
    let hash = hash_password(&body.password).map_err(ApiError::internal)?;
    conn.execute(
        "INSERT INTO users(username, password_hash, role, active, created_by, created_at)
         VALUES(?1, ?2, 'admin', 1, 'system', ?3)",
        rusqlite::params![body.username, hash, chrono::Utc::now().to_rfc3339()],
    )?;
    let user_id = conn.last_insert_rowid();
    audit::record(
        &conn,
        &body.username,
        "system_setup",
        "users",
        "ok",
        "first administrator created",
    )?;
    let token = create_session(&conn, user_id)?;
    Ok(with_session_cookie(
        Json(json!({"id": user_id, "username": body.username, "role": "admin"})).into_response(),
        &token,
    ))
}

#[derive(Deserialize)]
pub struct LoginBody {
    pub username: String,
    pub password: String,
}

pub async fn login(
    State(app): State<Arc<App>>,
    Json(body): Json<LoginBody>,
) -> ApiResult<Response> {
    let conn = app.db.0.lock().unwrap();
    let row: Option<(i64, String, String, i64, String)> = conn
        .query_row(
            "SELECT id, username, password_hash, active, role FROM users WHERE username = ?1",
            rusqlite::params![body.username],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .ok();
    let (id, username, hash, active, role) = row.ok_or_else(ApiError::invalid_credentials)?;
    if active == 0 {
        return Err(ApiError::forbidden("This account has been deactivated"));
    }
    if !auth::verify_password(&body.password, &hash) {
        audit::record(
            &conn,
            &body.username,
            "login_failed",
            "auth",
            "denied",
            "invalid password",
        )?;
        return Err(ApiError::invalid_credentials());
    }
    let token = create_session(&conn, id)?;
    audit::record(&conn, &username, "login", "auth", "ok", "")?;
    Ok(with_session_cookie(
        Json(json!({"id": id, "username": username, "role": role})).into_response(),
        &token,
    ))
}

pub async fn logout(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Response> {
    {
        let conn = app.db.0.lock().unwrap();
        delete_session(&conn, &ctx.token);
        audit::record(&conn, &ctx.username, "logout", "auth", "ok", "")?;
    }
    let mut resp = Json(json!({"ok": true})).into_response();
    if let Ok(hv) = HeaderValue::from_str(&clear_cookie()) {
        resp.headers_mut().append(SET_COOKIE, hv);
    }
    Ok(resp)
}

pub async fn me(Extension(ctx): Extension<AuthCtx>) -> Json<serde_json::Value> {
    Json(json!({
        "id": ctx.user_id,
        "username": ctx.username,
        "role": ctx.role.as_str(),
    }))
}

#[derive(Deserialize)]
pub struct ChangePasswordBody {
    pub current_password: String,
    pub new_password: String,
}

pub async fn change_password(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<ChangePasswordBody>,
) -> ApiResult<Json<serde_json::Value>> {
    validate_password(&body.new_password)?;
    let conn = app.db.0.lock().unwrap();
    let hash: String = conn
        .query_row(
            "SELECT password_hash FROM users WHERE id = ?1",
            rusqlite::params![ctx.user_id],
            |r| r.get(0),
        )
        .map_err(|_| ApiError::not_found("User not found"))?;
    if !auth::verify_password(&body.current_password, &hash) {
        return Err(ApiError::invalid_credentials());
    }
    let new_hash = hash_password(&body.new_password).map_err(ApiError::internal)?;
    conn.execute(
        "UPDATE users SET password_hash = ?2 WHERE id = ?1",
        rusqlite::params![ctx.user_id, new_hash],
    )?;
    // Revoke all sessions (including this one) and audit.
    conn.execute(
        "DELETE FROM sessions WHERE user_id = ?1",
        rusqlite::params![ctx.user_id],
    )?;
    audit::record(&conn, &ctx.username, "password_changed", "users", "ok", "")?;
    Ok(Json(json!({"ok": true})))
}
