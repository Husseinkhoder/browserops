pub mod ai;
pub mod audit_routes;
pub mod auth_routes;
pub mod egress;
pub mod profiles;
pub mod recipes;
pub mod runs;
pub mod settings;
pub mod users;
pub mod workspaces;

use axum::extract::State;
use axum::routing::{delete, get, patch, post};
use axum::{Extension, Json, Router};
use serde_json::json;
use std::sync::Arc;

use crate::auth::{AuthCtx, Role};
use crate::error::ApiResult;
use crate::App;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        // auth / boot
        .route("/api/status", get(auth_routes::status))
        .route("/api/setup", post(auth_routes::setup))
        .route("/api/auth/login", post(auth_routes::login))
        .route("/api/auth/logout", post(auth_routes::logout))
        .route("/api/me", get(auth_routes::me))
        .route("/api/me/password", post(auth_routes::change_password))
        // admin panel: users (admin only)
        .route("/api/users", get(users::list).post(users::create))
        .route("/api/users/:id", patch(users::update).delete(users::remove))
        // workspaces + allowlist
        .route(
            "/api/workspaces",
            get(workspaces::list).post(workspaces::create),
        )
        .route(
            "/api/workspaces/:id",
            patch(workspaces::update).delete(workspaces::remove),
        )
        .route("/api/workspaces/:id/domains", post(workspaces::add_domain))
        .route(
            "/api/workspaces/:id/domains/:domain_id",
            delete(workspaces::remove_domain),
        )
        // browser profiles
        .route("/api/profiles", get(profiles::list).post(profiles::create))
        .route(
            "/api/profiles/:id",
            patch(profiles::update).delete(profiles::remove),
        )
        // v0.2 F5: fingerprint suggestion + live check
        .route(
            "/api/profiles/fingerprint-suggest",
            post(profiles::fingerprint_suggest_os),
        )
        .route(
            "/api/profiles/:id/fingerprint-suggest",
            post(profiles::fingerprint_suggest),
        )
        .route(
            "/api/profiles/:id/fingerprint-check",
            post(profiles::fingerprint_check),
        )
        // egress
        .route("/api/egress", get(egress::list).post(egress::create))
        .route(
            "/api/egress/:id",
            patch(egress::update).delete(egress::remove),
        )
        // recipes
        .route("/api/recipes", get(recipes::list).post(recipes::create))
        .route(
            "/api/recipes/:id",
            get(recipes::get_one)
                .put(recipes::update)
                .delete(recipes::remove),
        )
        .route("/api/recipes/:id/publish", post(recipes::publish))
        .route("/api/recipes/:id/versions", get(recipes::versions))
        // runs
        .route("/api/runs", get(runs::list).post(runs::create))
        .route("/api/runs/:id", get(runs::get_one))
        .route("/api/runs/:id/approve", post(runs::approve))
        .route("/api/runs/:id/cancel", post(runs::cancel))
        // v0.2 F4: recorder switch + convert on live runs
        .route("/api/runs/:id/record", post(runs::record))
        .route("/api/runs/:id/convert", post(runs::convert))
        // v0.2 F3: element explorer
        .route("/api/explore", get(runs::explore_list).post(runs::explore))
        .route("/api/explore/:id", get(runs::explore_get))
        // v0.2 F1: browser providers
        .route(
            "/api/providers",
            get(settings::providers_list).post(settings::providers_create),
        )
        .route(
            "/api/providers/:id",
            patch(settings::providers_update).delete(settings::providers_remove),
        )
        .route("/api/providers/:id/probe", post(settings::providers_probe))
        // v0.2 F7: AI assistant
        .route(
            "/api/settings/ai",
            get(ai::get_settings).put(ai::put_settings),
        )
        .route("/api/ai/chat", post(ai::chat))
        .route("/api/ai/test", post(ai::test_connection))
        .route("/api/ai/sessions", get(ai::sessions))
        .route("/api/ai/sessions/:id", get(ai::get_session))
        .route("/api/ai/confirm", post(ai::confirm))
        // settings + audit + overview
        .route(
            "/api/settings",
            get(settings::get_one).put(settings::update),
        )
        .route("/api/audit", get(audit_routes::list))
        .route("/api/overview", get(overview))
}

/// Single aggregated call for the dashboard: counts, recent runs and (for
/// admins) the latest audit entries.
async fn overview(
    State(app): State<Arc<App>>,
    Extension(ctx): Extension<AuthCtx>,
) -> ApiResult<Json<serde_json::Value>> {
    let conn = app.db.0.lock().unwrap();
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap_or(0) };

    let recent_runs: Vec<serde_json::Value>;
    {
        let mut stmt = conn.prepare(
            "SELECT id, recipe_name, profile_label, status, error_code, started_by, started_at, finished_at
             FROM runs ORDER BY id DESC LIMIT 8",
        )?;
        recent_runs = stmt
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "recipe": r.get::<_, String>(1)?,
                    "profile": r.get::<_, String>(2)?,
                    "status": r.get::<_, String>(3)?,
                    "error_code": r.get::<_, Option<String>>(4)?,
                    "started_by": r.get::<_, String>(5)?,
                    "started_at": r.get::<_, String>(6)?,
                    "finished_at": r.get::<_, Option<String>>(7)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }

    let mut recent_audit = Vec::new();
    if ctx.role == Role::Admin {
        let mut stmt = conn.prepare(
            "SELECT ts, actor, action, scope, result FROM audit_events ORDER BY id DESC LIMIT 10",
        )?;
        recent_audit = stmt
            .query_map([], |r| {
                Ok(json!({
                    "ts": r.get::<_, String>(0)?,
                    "actor": r.get::<_, String>(1)?,
                    "action": r.get::<_, String>(2)?,
                    "scope": r.get::<_, String>(3)?,
                    "result": r.get::<_, String>(4)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
    }

    Ok(Json(json!({
        "counts": {
            "users": count("SELECT COUNT(*) FROM users"),
            "workspaces": count("SELECT COUNT(*) FROM workspaces"),
            "domains": count("SELECT COUNT(*) FROM workspace_domains"),
            "profiles": count("SELECT COUNT(*) FROM browser_profiles"),
            "egress": count("SELECT COUNT(*) FROM egress_profiles"),
            "providers": count("SELECT COUNT(*) FROM providers"),
            "recipes": count("SELECT COUNT(*) FROM recipes"),
            "runs_active": count(&format!("SELECT COUNT(*) FROM runs WHERE status IN {}", runs::ACTIVE_STATES_SQL)),
            "runs_total": count("SELECT COUNT(*) FROM runs"),
        },
        "recent_runs": recent_runs,
        "recent_audit": recent_audit,
    })))
}
