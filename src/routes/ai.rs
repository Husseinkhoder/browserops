//! AI assistant HTTP surface (F7).
//!
//! Endpoints (registered in routes/mod.rs):
//! - `GET /api/settings/ai` — settings (admin). The API key is never
//!   returned; only whether one is configured.
//! - `PUT /api/settings/ai` — update settings; the key is vault-sealed on
//!   write and never persisted in plaintext.
//! - `POST /api/ai/test` — one cheap completion to verify the endpoint works.
//! - `POST /api/ai/chat` — one agent turn (user message → tools → reply).
//! - `GET /api/ai/sessions` — session list for the drawer.
//! - `GET /api/ai/sessions/:id` — full message + tool trace history.
//! - `POST /api/ai/confirm` — approve/cancel a guarded action card.

use axum::extract::{Path, State};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

use crate::ai;
use crate::audit;
use crate::auth::{require_admin, require_operator, AuthCtx};
use crate::error::{ApiError, ApiResult};
use crate::App;

pub async fn get_settings(
    State(app): State<Arc<App>>,
    Extension(_ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut s = ai::load_settings(&conn);
    if let Some(obj) = s.as_object_mut() {
        obj.remove("api_key_sealed");
    }
    Ok(Json(s))
}

#[derive(Deserialize)]
pub struct AiSettingsBody {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<i64>,
    pub system_prompt: Option<String>,
    pub daily_cap: Option<i64>,
}

pub async fn put_settings(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<AiSettingsBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let mut conn = app.db.0.lock().unwrap();

    // Validate first — the settings row is only written when everything is ok.
    if let Some(url) = &body.base_url {
        let u = url.trim();
        if !(u.starts_with("http://") || u.starts_with("https://")) || u.len() > 200 {
            return Err(ApiError::invalid(
                "Base URL must be an http(s) URL, e.g. http://127.0.0.1:11434/v1",
            ));
        }
    }
    if let Some(m) = &body.model {
        let m = m.trim();
        if m.is_empty() || m.len() > 120 {
            return Err(ApiError::invalid("Model id must be 1-120 characters"));
        }
    }
    if let Some(t) = body.temperature {
        if !(0.0..=2.0).contains(&t) {
            return Err(ApiError::invalid("Temperature must be 0.0-2.0"));
        }
    }
    if let Some(mt) = body.max_tokens {
        if !(64..=32768).contains(&mt) {
            return Err(ApiError::invalid("Max tokens must be 64-32768"));
        }
    }
    if let Some(cap) = body.daily_cap {
        if !(1..=10000).contains(&cap) {
            return Err(ApiError::invalid("Daily cap must be 1-10000 requests"));
        }
    }

    conn.execute(
        "INSERT OR IGNORE INTO ai_settings(id, base_url, model, temperature, max_tokens, system_prompt, daily_cap, api_key_sealed)
         VALUES(1, 'http://127.0.0.1:11434/v1', '', 0.2, 1024, ?1, 100, '')",
        rusqlite::params![ai::DEFAULT_SYSTEM_PROMPT],
    )?;

    let tx = conn.transaction()?;
    if let Some(url) = &body.base_url {
        tx.execute(
            "UPDATE ai_settings SET base_url = ?1 WHERE id = 1",
            rusqlite::params![url.trim()],
        )?;
    }
    if let Some(m) = &body.model {
        tx.execute(
            "UPDATE ai_settings SET model = ?1 WHERE id = 1",
            rusqlite::params![m.trim()],
        )?;
    }
    if let Some(t) = body.temperature {
        tx.execute("UPDATE ai_settings SET temperature = ?1 WHERE id = 1", rusqlite::params![t])?;
    }
    if let Some(mt) = body.max_tokens {
        tx.execute("UPDATE ai_settings SET max_tokens = ?1 WHERE id = 1", rusqlite::params![mt])?;
    }
    if let Some(sp) = &body.system_prompt {
        let sp = sp.trim();
        if sp.len() > 4000 {
            return Err(ApiError::invalid("System prompt must be at most 4000 characters"));
        }
        tx.execute(
            "UPDATE ai_settings SET system_prompt = ?1 WHERE id = 1",
            rusqlite::params![if sp.is_empty() { ai::DEFAULT_SYSTEM_PROMPT } else { sp }],
        )?;
    }
    if let Some(cap) = body.daily_cap {
        tx.execute("UPDATE ai_settings SET daily_cap = ?1 WHERE id = 1", rusqlite::params![cap])?;
    }
    if let Some(key) = &body.api_key {
        let key = key.trim();
        if key.len() > 400 {
            return Err(ApiError::invalid("API key too long"));
        }
        if key.is_empty() {
            tx.execute(
                "UPDATE ai_settings SET api_key_sealed = '' WHERE id = 1",
                [],
            )?;
        } else {
            // Sealed in the vault with AAD ai:apikey — plaintext never stored.
            let sealed = app.vault.seal(key.as_bytes(), b"ai:apikey");
            tx.execute(
                "UPDATE ai_settings SET api_key_sealed = ?1 WHERE id = 1",
                rusqlite::params![hex::encode(&sealed)],
            )?;
        }
    }
    tx.commit()?;

    audit::record(
        &conn,
        &ctx.username,
        "ai_settings_updated",
        "ai",
        "ok",
        &format!(
            "key_changed={}",
            body.api_key.is_some()
        ),
    )?;
    Ok(Json(json!({"ok": true})))
}

/// One cheap completion to verify the configured endpoint + key.
pub async fn test_connection(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    require_admin(&ctx)?;
    let s = ai::effective_settings(&app)?;
    let msgs = vec![
        json!({"role": "system", "content": "Reply with the single word: ok"}),
        json!({"role": "user", "content": "test"}),
    ];
    let (choice, _tokens) = ai::chat_completion(&s, &msgs, serde_json::Value::Null)
        .await
        .map_err(ApiError::bad_gateway)?;
    let reply = choice
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(Json(json!({
        "ok": true,
        "model": s.model,
        "sample_reply": reply,
    })))
}

#[derive(Deserialize)]
pub struct ChatBody {
    pub session_id: Option<i64>,
    pub message: String,
}

pub async fn chat(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<ChatBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let message = body.message.trim().to_string();
    if message.is_empty() || message.len() > 8000 {
        return Err(ApiError::invalid("Message must be 1-8000 characters"));
    }
    let session_id = match body.session_id {
        Some(id) => {
            let conn = app.db.0.lock().unwrap();
            let owner: String = conn
                .query_row("SELECT user FROM ai_sessions WHERE id = ?1", rusqlite::params![id], |r| r.get(0))
                .map_err(|_| ApiError::not_found("Session not found"))?;
            if owner != ctx.username && ctx.role != crate::auth::Role::Admin {
                return Err(ApiError::forbidden("This AI session belongs to another user"));
            }
            id
        }
        None => {
            let conn = app.db.0.lock().unwrap();
            let title: String = message.chars().take(60).collect();
            conn.execute(
                "INSERT INTO ai_sessions(user, title, created_at) VALUES(?1, ?2, ?3)",
                rusqlite::params![ctx.username, title, chrono::Utc::now().to_rfc3339()],
            )?;
            conn.last_insert_rowid()
        }
    };

    ai::count_usage(&app, &ctx.username, 0)?;
    let result = ai::run_turn(&app, session_id, &ctx.username, &message).await?;
    Ok(Json(result))
}

pub async fn sessions(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let mut stmt = conn.prepare(
        "SELECT s.id, s.title, s.created_at, (SELECT COUNT(*) FROM ai_messages m WHERE m.session_id = s.id)
         FROM ai_sessions s WHERE s.user = ?1 ORDER BY s.id DESC LIMIT 50",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![ctx.username], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "title": r.get::<_, String>(1)?,
                "created_at": r.get::<_, String>(2)?,
                "messages": r.get::<_, i64>(3)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"sessions": rows})))
}

pub async fn get_session(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Path(id): Path<i64>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let owner: String = conn
        .query_row("SELECT user FROM ai_sessions WHERE id = ?1", rusqlite::params![id], |r| r.get(0))
        .map_err(|_| ApiError::not_found("Session not found"))?;
    if owner != ctx.username && ctx.role != crate::auth::Role::Admin {
        return Err(ApiError::forbidden("This AI session belongs to another user"));
    }
    let mut stmt = conn.prepare(
        "SELECT role, content, tool_trace, created_at FROM ai_messages
         WHERE session_id = ?1 ORDER BY id",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![id], |r| {
            let trace: String = r.get(2)?;
            Ok(json!({
                "role": r.get::<_, String>(0)?,
                "content": r.get::<_, String>(1)?,
                "tool_trace": serde_json::from_str::<serde_json::Value>(&trace).unwrap_or(serde_json::Value::Null),
                "created_at": r.get::<_, String>(3)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({"session_id": id, "messages": rows})))
}

#[derive(Deserialize)]
pub struct ConfirmBody {
    pub action_id: String,
    pub approve: bool,
}

pub async fn confirm(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
    Json(body): Json<ConfirmBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_operator(&ctx)?;
    let pending = app
        .ai_pending
        .lock()
        .unwrap()
        .remove(&body.action_id)
        .ok_or_else(|| ApiError::not_found("Confirmation request not found (it may already be resolved)"))?;
    if pending.user != ctx.username && ctx.role != crate::auth::Role::Admin {
        return Err(ApiError::forbidden("This confirmation card belongs to another user"));
    }
    if !body.approve {
        let conn = app.db.0.lock().unwrap();
        audit::record(
            &conn,
            &ctx.username,
            "ai_action_cancelled",
            &format!("ai:{}", pending.tool),
            "cancelled",
            &pending.summary,
        )?;
        return Ok(Json(json!({"ok": true, "approved": false, "summary": pending.summary})));
    }

    let model: String = {
        let conn = app.db.0.lock().unwrap();
        conn.query_row("SELECT model FROM ai_settings WHERE id = 1", [], |r| r.get(0))
            .unwrap_or_else(|_| "unknown".into())
    };
    let actor = format!("ai:{model}");
    let result = ai::execute_confirmed(&app, &actor, &pending.tool, &pending.args).await?;
    Ok(Json(json!({
        "ok": true,
        "approved": true,
        "tool": pending.tool,
        "result": result,
    })))
}
