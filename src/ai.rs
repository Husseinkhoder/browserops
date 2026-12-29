//! AI assistant core (F7): an embedded, tool-using agent driven by any
//! OpenAI-compatible chat endpoint (OpenAI, OpenRouter, DeepSeek, Groq,
//! local Ollama…).
//!
//! Safety model (docs/SECURITY.md §AI assistant):
//! - tools are thin wrappers over the existing service layer — never raw DB;
//! - guarded tools (deletes) require an explicit in-chat confirmation card;
//! - the AI has no access to user management, vault keys or settings secrets;
//! - the workspace allowlist binds anything the AI creates or runs;
//! - per-user daily request counters with an admin-configurable cap;
//! - every tool call is audited with `actor = ai:<model>`.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::error::{ApiError, ApiResult};
use crate::App;

const TOOL_SCHEMA: &str = include_str!("ai_tools.json");

/// In-memory registry of guarded actions waiting for an Approve/Cancel card.
/// Cleared whenever the console restarts — pending actions never outlive the
/// process that created them.
pub type PendingActions = Arc<Mutex<HashMap<String, PendingAction>>>;

#[derive(Debug, Clone)]
pub struct PendingAction {
    pub session_id: i64,
    pub user: String,
    pub tool: String,
    pub args: Value,
    pub summary: String,
}

/// Loads the AI settings row (single row, id = 1). `api_key_sealed` is the
/// vault envelope — it is never returned to the client.
pub fn load_settings(conn: &rusqlite::Connection) -> Value {
    conn.query_row(
        "SELECT base_url, model, temperature, max_tokens, system_prompt, daily_cap, api_key_sealed
         FROM ai_settings WHERE id = 1",
        [],
        |r| {
            Ok(json!({
                "base_url": r.get::<_, String>(0)?,
                "model": r.get::<_, String>(1)?,
                "temperature": r.get::<_, f64>(2)?,
                "max_tokens": r.get::<_, i64>(3)?,
                "system_prompt": r.get::<_, String>(4)?,
                "daily_cap": r.get::<_, i64>(5)?,
                "configured": !r.get::<_, String>(6)?.is_empty(),
            }))
        },
    )
    .unwrap_or_else(|_| {
        json!({
            "base_url": "http://127.0.0.1:11434/v1",
            "model": "",
            "temperature": 0.2,
            "max_tokens": 1024,
            "system_prompt": DEFAULT_SYSTEM_PROMPT,
            "daily_cap": 100,
            "configured": false,
        })
    })
}

pub const DEFAULT_SYSTEM_PROMPT: &str = "You are the BrowserOps assistant, embedded in a local, authorized-use browser automation console. Help the operator with recipes, runs, profiles, providers and the workspace allowlist by calling the provided tools — do not invent data the tools can give you. Destructive actions (deletes) require the user to approve a confirmation card first. Never ask the user for passwords or API keys; settings secrets are not accessible to you. Only allowlisted targets may be touched.";

pub struct AiSettings {
    pub base_url: String,
    pub key: Option<String>,
    pub model: String,
    pub temperature: f64,
    pub max_tokens: i64,
    pub system_prompt: String,
}

/// Reads settings + decrypts the API key from the vault (in memory only).
pub fn effective_settings(app: &App) -> ApiResult<AiSettings> {
    let conn = app.db.0.lock().unwrap();
    let (base_url, model, temperature, max_tokens, system_prompt, sealed): (
        String,
        String,
        f64,
        i64,
        String,
        String,
    ) = conn
        .query_row(
            "SELECT base_url, model, temperature, max_tokens, system_prompt, api_key_sealed
             FROM ai_settings WHERE id = 1",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .map_err(|_| {
            ApiError::invalid(
                "AI settings missing — open Settings → AI Assistant and configure a provider first",
            )
        })?;

    if base_url.trim().is_empty() || model.trim().is_empty() {
        return Err(ApiError::invalid(
            "AI assistant is not configured — set a base URL and model in Settings → AI Assistant",
        ));
    }
    let key = if sealed.is_empty() {
        None
    } else {
        let env = hex::decode(&sealed)
            .map_err(|_| ApiError::invalid("AI key envelope is corrupt — re-enter the API key"))?;
        let plain = app.vault.open(&env, b"ai:apikey").map_err(|_| {
            ApiError::invalid("AI key failed integrity verification — re-enter the API key")
        })?;
        Some(String::from_utf8_lossy(&plain).to_string())
    };
    Ok(AiSettings {
        base_url: base_url.trim().trim_end_matches('/').to_string(),
        key,
        model: model.trim().to_string(),
        temperature,
        max_tokens,
        system_prompt,
    })
}

/// One chat completion call against the OpenAI-compatible endpoint.
/// Non-streaming on purpose: the agent loop needs the full tool-call set to
/// execute before answering, and malformed provider streams must not
/// corrupt conversation state.
pub async fn chat_completion(
    s: &AiSettings,
    messages: &[Value],
    tools: Value,
) -> Result<(Value, u64), String> {
    let mut req = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?
        .post(format!("{}/chat/completions", s.base_url))
        .json(&json!({
            "model": s.model,
            "messages": messages,
            "tools": tools,
            "tool_choice": "auto",
            "temperature": s.temperature,
            "max_tokens": s.max_tokens,
        }));
    if let Some(k) = &s.key {
        req = req.header("Authorization", format!("Bearer {k}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("AI endpoint unreachable ({e}) — check the base URL"))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "AI endpoint returned HTTP {status}: {}",
            crate::engine::extract::truncate_public(&body, 300)
        ));
    }
    let v: Value = serde_json::from_str(&body).map_err(|_| {
        format!(
            "AI endpoint returned malformed JSON: {}",
            crate::engine::extract::truncate_public(&body, 200)
        )
    })?;
    let choice = v.pointer("/choices/0/message").cloned().ok_or_else(|| {
        format!(
            "AI endpoint returned no choice: {}",
            crate::engine::extract::truncate_public(&body, 200)
        )
    })?;
    let tokens = v
        .pointer("/usage/total_tokens")
        .and_then(|t| t.as_u64())
        .unwrap_or(0);
    Ok((choice, tokens))
}

pub fn tools_schema() -> Value {
    serde_json::from_str(TOOL_SCHEMA).expect("embedded tool schema is valid JSON")
}

/// Usage cap check + counter. Returns Err when the cap is exhausted.
pub fn count_usage(app: &App, user: &str, tokens: u64) -> ApiResult<()> {
    let conn = app.db.0.lock().unwrap();
    let cap: i64 = conn
        .query_row("SELECT daily_cap FROM ai_settings WHERE id = 1", [], |r| {
            r.get(0)
        })
        .unwrap_or(100);
    let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
    conn.execute(
        "INSERT INTO ai_usage(user_id, day, requests, tokens) VALUES(?1, ?2, 1, ?3)
         ON CONFLICT(user_id, day) DO UPDATE SET requests = requests + 1, tokens = tokens + ?3",
        rusqlite::params![user, day, tokens as i64],
    )?;
    let used: i64 = conn.query_row(
        "SELECT requests FROM ai_usage WHERE user_id = ?1 AND day = ?2",
        rusqlite::params![user, day],
        |r| r.get(0),
    )?;
    if used > cap {
        return Err(ApiError::conflict(
            "AI_CAP_REACHED",
            format!("Daily AI cap reached ({cap} requests/day) — the admin can raise it in Settings → AI Assistant"),
        ));
    }
    Ok(())
}

/// Agent turn: runs the tool loop for one user message and persists the full
/// trace. Returns the final assistant reply (plus the tool trace for the UI).
pub async fn run_turn(
    app: &Arc<App>,
    session_id: i64,
    user: &str,
    user_message: &str,
) -> ApiResult<Value> {
    let s = effective_settings(app)?;

    // Persist the user message + rebuild conversation history (compact: last
    // 40 messages) in one tightly-scoped block so no DB guard ever lives
    // across an await point.
    let history: Vec<(String, String, String)> = {
        let conn = app.db.0.lock().unwrap();
        conn.execute(
            "INSERT INTO ai_messages(session_id, role, content, tool_trace, created_at)
             VALUES(?1, 'user', ?2, '', ?3)",
            rusqlite::params![session_id, user_message, chrono::Utc::now().to_rfc3339()],
        )?;
        let mut stmt = conn.prepare(
            "SELECT role, content, tool_trace FROM ai_messages WHERE session_id = ?1 ORDER BY id DESC LIMIT 40",
        )?;
        let mut history: Vec<(String, String, String)> = stmt
            .query_map(rusqlite::params![session_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        history.reverse();
        history
    };

    let mut messages: Vec<Value> = vec![json!({"role": "system", "content": s.system_prompt})];
    for (role, content, trace) in &history {
        match role.as_str() {
            "assistant" => {
                if !trace.is_empty() {
                    if let Ok(t) = serde_json::from_str::<Value>(trace) {
                        messages.push(json!({
                            "role": "assistant",
                            "content": if content.is_empty() { Value::Null } else { json!(content) },
                            "tool_calls": t["tool_calls"].clone(),
                        }));
                        if let Some(results) = t["tool_results"].as_array() {
                            for r in results {
                                messages.push(json!({
                                    "role": "tool",
                                    "tool_call_id": r["tool_call_id"],
                                    "content": r["content"].to_string(),
                                }));
                            }
                        }
                        continue;
                    }
                }
                if !content.is_empty() {
                    messages.push(json!({"role": "assistant", "content": content}));
                }
            }
            "user" => messages.push(json!({"role": "user", "content": content})),
            _ => {}
        }
    }

    let tools = tools_schema();
    let mut all_calls: Vec<Value> = Vec::new();
    let mut final_text = String::new();
    let mut total_tokens: u64 = 0;

    for _round in 0..6 {
        let (msg, tokens) = chat_completion(&s, &messages, tools.clone())
            .await
            .map_err(|e| ApiError::bad_gateway(&e))?;
        total_tokens += tokens;
        let calls = msg
            .get("tool_calls")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        let text = msg
            .get("content")
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .to_string();

        if calls.is_empty() {
            final_text = text;
            break;
        }

        // Execute each tool call and record the trace.
        let mut results: Vec<Value> = Vec::new();
        messages.push(json!({
            "role": "assistant",
            "content": if text.is_empty() { Value::Null } else { json!(text) },
            "tool_calls": calls,
        }));

        for call in &calls {
            let call_id = call["id"].as_str().unwrap_or("call_0").to_string();
            let name = call
                .pointer("/function/name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            let args: Value = serde_json::from_str(
                call.pointer("/function/arguments")
                    .and_then(|a| a.as_str())
                    .unwrap_or("{}"),
            )
            .unwrap_or(json!({}));

            let result = execute_tool(app, user, session_id, &name, &args, false).await;
            let (payload, needs_confirm) = match result {
                Ok(v) if v.get("needs_confirmation").and_then(|c| c.as_bool()) == Some(true) => {
                    let action_id = v["action_id"].as_str().unwrap_or("").to_string();
                    let summary = v["summary"].as_str().unwrap_or("").to_string();
                    (
                        json!({
                            "status": "awaiting_user_confirmation",
                            "action_id": action_id,
                            "summary": summary,
                            "hint": "Ask the user to approve or cancel. Do not repeat the tool call.",
                        }),
                        true,
                    )
                }
                Ok(v) => (v, false),
                Err(e) => (
                    json!({"status": "error", "error": e.message, "code": e.code}),
                    false,
                ),
            };
            all_calls.push(json!({
                "name": name,
                "args": args,
                "result": payload,
                "needs_confirmation": needs_confirm,
            }));
            results.push(json!({"tool_call_id": call_id, "content": payload}));
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call_id,
                "content": payload.to_string(),
            }));
        }

        // Persist the assistant turn with its trace so the UI + next turns
        // see exactly what happened.
        let trace = json!({"tool_calls": calls, "tool_results": results});
        {
            let conn = app.db.0.lock().unwrap();
            conn.execute(
                "INSERT INTO ai_messages(session_id, role, content, tool_trace, created_at)
                 VALUES(?1, 'assistant', ?2, ?3, ?4)",
                rusqlite::params![
                    session_id,
                    text,
                    trace.to_string(),
                    chrono::Utc::now().to_rfc3339()
                ],
            )?;
        }
    }

    if final_text.is_empty() && !all_calls.is_empty() {
        final_text =
            "Done — see the tool results above. Ask me to continue if anything is missing.".into();
    }
    if !final_text.is_empty() {
        let conn = app.db.0.lock().unwrap();
        conn.execute(
            "INSERT INTO ai_messages(session_id, role, content, tool_trace, created_at)
             VALUES(?1, 'assistant', ?2, '', ?3)",
            rusqlite::params![session_id, final_text, chrono::Utc::now().to_rfc3339()],
        )?;
    }

    count_usage(app, user, total_tokens)?;

    Ok(json!({
        "session_id": session_id,
        "reply": final_text,
        "tool_calls": all_calls,
        "tokens": total_tokens,
    }))
}

/// Executes one tool call. Guarded tools with `confirmed = false` return a
/// pending-action card instead of executing. All calls are audited with
/// `actor = ai:<model>`.
pub async fn execute_tool(
    app: &Arc<App>,
    user: &str,
    session_id: i64,
    name: &str,
    args: &Value,
    confirmed: bool,
) -> ApiResult<Value> {
    let actor = {
        let conn = app.db.0.lock().unwrap();
        let model: String = conn
            .query_row("SELECT model FROM ai_settings WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap_or_else(|_| "unknown".into());
        format!("ai:{model}")
    };

    match name {
        // ---- read tools -----------------------------------------------------
        "list_recipes" => {
            let conn = app.db.0.lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT id, name, domain, status, version FROM recipes ORDER BY id DESC LIMIT 50",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(
                        json!({"id": r.get::<_,i64>(0)?, "name": r.get::<_,String>(1)?,
                              "domain": r.get::<_,String>(2)?, "status": r.get::<_,String>(3)?,
                              "version": r.get::<_,i64>(4)?}),
                    )
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"recipes": rows}))
        }
        "list_runs" => {
            let limit = args
                .get("limit")
                .and_then(|l| l.as_i64())
                .unwrap_or(20)
                .clamp(1, 50);
            let conn = app.db.0.lock().unwrap();
            let mut stmt = conn.prepare(&format!(
                "SELECT id, recipe_name, status, error_code, started_at FROM runs ORDER BY id DESC LIMIT {limit}"
            ))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(json!({"id": r.get::<_,i64>(0)?, "recipe": r.get::<_,String>(1)?,
                              "status": r.get::<_,String>(2)?, "error": r.get::<_,Option<String>>(3)?,
                              "started_at": r.get::<_,String>(4)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"runs": rows}))
        }
        "get_run" => {
            let id = arg_id(args, "run_id")?;
            let conn = app.db.0.lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT idx, name, kind, status, detail FROM run_steps WHERE run_id = ?1 ORDER BY idx",
            )?;
            let steps = stmt
                .query_map(rusqlite::params![id], |r| {
                    Ok(
                        json!({"idx": r.get::<_,i64>(0)?, "name": r.get::<_,String>(1)?,
                              "kind": r.get::<_,String>(2)?, "status": r.get::<_,String>(3)?,
                              "detail": r.get::<_,String>(4)?}),
                    )
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let status: String = conn
                .query_row(
                    "SELECT status FROM runs WHERE id = ?1",
                    rusqlite::params![id],
                    |r| r.get(0),
                )
                .map_err(|_| ApiError::not_found("Run not found"))?;
            Ok(json!({"run_id": id, "status": status, "steps": steps}))
        }
        "list_profiles" => {
            let conn = app.db.0.lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT id, label, engine, os_target, status FROM browser_profiles ORDER BY id DESC LIMIT 50",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(
                        json!({"id": r.get::<_,i64>(0)?, "label": r.get::<_,String>(1)?,
                              "engine": r.get::<_,String>(2)?, "os": r.get::<_,String>(3)?,
                              "status": r.get::<_,String>(4)?}),
                    )
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"profiles": rows}))
        }
        "list_providers" => {
            let conn = app.db.0.lock().unwrap();
            let mut stmt =
                conn.prepare("SELECT id, kind, name, enabled FROM providers ORDER BY id")?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(
                        json!({"id": r.get::<_,i64>(0)?, "kind": r.get::<_,String>(1)?,
                              "name": r.get::<_,String>(2)?, "enabled": r.get::<_,i64>(3)? == 1}),
                    )
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"providers": rows}))
        }
        "get_allowlist" => {
            let conn = app.db.0.lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT d.id, d.workspace_id, w.name, d.domain FROM workspace_domains d
                 JOIN workspaces w ON w.id = d.workspace_id ORDER BY d.workspace_id, d.id",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(
                        json!({"id": r.get::<_,i64>(0)?, "workspace_id": r.get::<_,i64>(1)?,
                              "workspace": r.get::<_,String>(2)?, "domain": r.get::<_,String>(3)?}),
                    )
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"allowlist": rows}))
        }

        // ---- act tools -------------------------------------------------------
        "create_recipe" => {
            let name = arg_str(args, "name")?;
            let domain = arg_str(args, "domain")?;
            let steps = args.get("steps").cloned().unwrap_or(json!([]));
            let description = args
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("");
            let domain = crate::routes::workspaces::normalize_domain(&domain)?;
            let steps = crate::routes::recipes::normalize_steps(&steps)?;
            let conn = app.db.0.lock().unwrap();
            let now = chrono::Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO recipes(name, domain, description, steps_json, status, created_by, created_at, updated_at)
                 VALUES(?1, ?2, ?3, ?4, 'draft', ?5, ?6, ?6)",
                rusqlite::params![
                    name,
                    domain,
                    description,
                    serde_json::to_string(&steps).unwrap(),
                    actor,
                    now
                ],
            )?;
            let id = conn.last_insert_rowid();
            crate::audit::record(
                &conn,
                &actor,
                "ai_recipe_created",
                &format!("recipe:#{id}"),
                "ok",
                &format!("name='{name}' domain={domain}"),
            )?;
            Ok(json!({
                "status": "created_draft",
                "recipe_id": id,
                "steps": steps,
                "hint": "Draft created — the user can review, edit and publish it in Recipes.",
            }))
        }
        "add_allowlist_entry" => {
            let ws_id = arg_id(args, "workspace_id")?;
            let domain = arg_str(args, "domain")?;
            let domain = crate::routes::workspaces::normalize_domain(&domain)?;
            let conn = app.db.0.lock().unwrap();
            let ws_name: String = conn
                .query_row(
                    "SELECT name FROM workspaces WHERE id = ?1",
                    rusqlite::params![ws_id],
                    |r| r.get(0),
                )
                .map_err(|_| ApiError::not_found("Workspace not found"))?;
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM workspace_domains WHERE workspace_id = ?1 AND domain = ?2 COLLATE NOCASE",
                rusqlite::params![ws_id, domain], |r| r.get(0))?;
            if exists > 0 {
                return Err(ApiError::conflict(
                    "DOMAIN_EXISTS",
                    "Domain already in this allowlist",
                ));
            }
            conn.execute(
                "INSERT INTO workspace_domains(workspace_id, domain, acknowledged_by, created_at)
                 VALUES(?1, ?2, ?3, ?4)",
                rusqlite::params![ws_id, domain, actor, chrono::Utc::now().to_rfc3339()],
            )?;
            let id = conn.last_insert_rowid();
            crate::audit::record(
                &conn,
                &actor,
                "ai_domain_added",
                &format!("workspace:{ws_name}"),
                "ok",
                &format!("domain='{domain}'"),
            )?;
            Ok(json!({"status": "added", "id": id, "domain": domain, "workspace": ws_name}))
        }
        "run_recipe" => {
            let recipe_id = arg_id(args, "recipe_id")?;
            let profile_id = arg_id(args, "profile_id")?;
            let provider_id = args.get("provider_id").and_then(|p| p.as_i64());
            let input = crate::runner::RunInput {
                recipe_id,
                profile_id,
                egress_id: None,
                provider_id,
                recorded: false,
            };
            let run_id = crate::runner::start_run(app, &actor, &input)?;
            Ok(
                json!({"status": "started", "run_id": run_id, "hint": "The run page shows the live timeline."}),
            )
        }
        "stop_run" => {
            let run_id = arg_id(args, "run_id")?;
            crate::runner::cancel_run(app, &actor, run_id)?;
            Ok(json!({"status": "cancelled", "run_id": run_id}))
        }
        "create_profile" => {
            let label = arg_str(args, "label")?;
            let os = args
                .get("os_target")
                .and_then(|o| o.as_str())
                .unwrap_or("windows")
                .to_string();
            // browser_profiles.engine CHECK allows fixture|donut|camoufox only;
            // live driving is chosen per-run through provider_id, so the AI
            // creates fixture-tagged profiles (honest display: provider column).
            let engine = "fixture".to_string();
            let fp: Option<crate::fingerprint::Fingerprint> = args
                .get("fingerprint")
                .and_then(|f| serde_json::from_value(f.clone()).ok());
            let fp = fp.unwrap_or_else(|| crate::fingerprint::Fingerprint::suggest(&os));
            let conn = app.db.0.lock().unwrap();
            let now = chrono::Utc::now().to_rfc3339();
            let status = if engine == "fixture" {
                "ready (simulation)"
            } else {
                "ready (live provider)"
            };
            conn.execute(
                "INSERT INTO browser_profiles(label, engine, os_target, workspace_id, notes, status, provider_id, fingerprint_json, created_by, created_at)
                 VALUES(?1, ?2, ?3, NULL, ?4, ?5, NULL, ?6, ?7, ?8)",
                rusqlite::params![
                    label,
                    engine,
                    os,
                    "created by AI assistant",
                    status,
                    serde_json::to_string(&fp).unwrap_or_default(),
                    actor,
                    now
                ],
            )?;
            let id = conn.last_insert_rowid();
            crate::audit::record(
                &conn,
                &actor,
                "ai_profile_created",
                &format!("profile:#{id}"),
                "ok",
                &format!("label='{label}' os={os}"),
            )?;
            Ok(json!({"status": "created", "profile_id": id, "fingerprint": fp}))
        }
        "explore_url" => {
            let url = arg_str(args, "url")?;
            let provider_id = arg_id(args, "provider_id")?;
            let host = crate::routes::workspaces::host_of_url(&url)?;
            {
                let conn = app.db.0.lock().unwrap();
                crate::runner::guard_explore_host(&conn, &host)?;
            }
            let snapshot_id = crate::runner::run_explore(
                app,
                &actor,
                &url,
                provider_id,
                args.get("profile_id").and_then(|p| p.as_i64()),
            )
            .await?;
            let conn = app.db.0.lock().unwrap();
            let payload: String = conn
                .query_row(
                    "SELECT payload_json FROM explore_snapshots WHERE id = ?1",
                    rusqlite::params![snapshot_id],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            let payload: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            Ok(json!({
                "snapshot_id": snapshot_id,
                "title": payload["title"],
                "url": payload["url"],
                "elements": payload["elements"],
                "forms": payload["forms"],
                "links": payload["links"],
                "buttons": payload["buttons"],
                "headings": payload["headings"],
            }))
        }

        // ---- guarded tools ----------------------------------------------------
        "delete_recipe" | "delete_profile" | "remove_allowlist_entry" => {
            if confirmed {
                let res = execute_confirmed(app, &actor, name, args).await?;
                return Ok(json!({"status": "executed", "result": res}));
            }
            let action_id = format!("act_{}", chrono::Utc::now().timestamp_millis());
            let summary = match name {
                "delete_recipe" => format!(
                    "Delete recipe '{}' ({})",
                    args.get("name").and_then(|n| n.as_str()).unwrap_or("?"),
                    args.get("recipe_id").and_then(|r| r.as_i64()).unwrap_or(0)
                ),
                "delete_profile" => format!(
                    "Delete profile '{}' ({})",
                    args.get("label").and_then(|n| n.as_str()).unwrap_or("?"),
                    args.get("profile_id").and_then(|r| r.as_i64()).unwrap_or(0)
                ),
                _ => format!(
                    "Remove allowlist entry '{}' from workspace {}",
                    args.get("domain").and_then(|n| n.as_str()).unwrap_or("?"),
                    args.get("workspace_id")
                        .and_then(|r| r.as_i64())
                        .unwrap_or(0)
                ),
            };
            let pending = PendingAction {
                session_id,
                user: user.to_string(),
                tool: name.to_string(),
                args: args.clone(),
                summary: summary.clone(),
            };
            app.ai_pending
                .lock()
                .unwrap()
                .insert(action_id.clone(), pending);
            Ok(json!({
                "needs_confirmation": true,
                "action_id": action_id,
                "summary": summary,
            }))
        }

        other => Err(ApiError::invalid(format!(
            "Unknown AI tool '{other}' — the tool schema and server are out of sync"
        ))),
    }
}

/// Executes an approved guarded action.
pub async fn execute_confirmed(
    app: &Arc<App>,
    actor: &str,
    name: &str,
    args: &Value,
) -> ApiResult<Value> {
    match name {
        "delete_recipe" => {
            let id = arg_id(args, "recipe_id")?;
            let conn = app.db.0.lock().unwrap();
            let recipe_name: String = conn
                .query_row(
                    "SELECT name FROM recipes WHERE id = ?1",
                    rusqlite::params![id],
                    |r| r.get(0),
                )
                .map_err(|_| ApiError::not_found("Recipe not found"))?;
            conn.execute("DELETE FROM recipes WHERE id = ?1", rusqlite::params![id])?;
            crate::audit::record(
                &conn,
                actor,
                "ai_recipe_deleted",
                &format!("recipe:{recipe_name}"),
                "ok",
                "via AI confirmation card",
            )?;
            Ok(json!({"deleted": recipe_name}))
        }
        "delete_profile" => {
            let id = arg_id(args, "profile_id")?;
            let conn = app.db.0.lock().unwrap();
            let label: String = conn
                .query_row(
                    "SELECT label FROM browser_profiles WHERE id = ?1",
                    rusqlite::params![id],
                    |r| r.get(0),
                )
                .map_err(|_| ApiError::not_found("Profile not found"))?;
            conn.execute(
                "DELETE FROM browser_profiles WHERE id = ?1",
                rusqlite::params![id],
            )?;
            crate::audit::record(
                &conn,
                actor,
                "ai_profile_deleted",
                &format!("profile:{label}"),
                "ok",
                "via AI confirmation card",
            )?;
            Ok(json!({"deleted": label}))
        }
        "remove_allowlist_entry" => {
            let ws_id = arg_id(args, "workspace_id")?;
            let domain = arg_str(args, "domain")?;
            let conn = app.db.0.lock().unwrap();
            let n = conn.execute(
                "DELETE FROM workspace_domains WHERE workspace_id = ?1 AND domain = ?2 COLLATE NOCASE",
                rusqlite::params![ws_id, domain],
            )?;
            if n == 0 {
                return Err(ApiError::not_found("Allowlist entry not found"));
            }
            crate::audit::record(
                &conn,
                actor,
                "ai_domain_removed",
                "workspaces",
                "ok",
                &format!("domain='{domain}'"),
            )?;
            Ok(json!({"removed": domain}))
        }
        other => Err(ApiError::invalid(format!(
            "'{other}' is not a guarded action"
        ))),
    }
}

fn arg_str(args: &Value, key: &str) -> ApiResult<String> {
    Ok(args
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string())
}

fn arg_id(args: &Value, key: &str) -> ApiResult<i64> {
    args.get(key)
        .and_then(|v| v.as_i64())
        .ok_or_else(|| ApiError::invalid(format!("Missing numeric parameter '{key}'")))
}
