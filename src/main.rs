mod ai;
mod audit;
mod auth;
mod cdp;
mod db;
mod engine;
mod error;
mod fingerprint;
mod routes;
mod runner;
mod target;
mod vault;
mod web;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Response};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

pub struct App {
    pub db: db::Db,
    pub vault: vault::Vault,
    /// Guarded AI actions awaiting an Approve/Cancel card (F7).
    pub ai_pending: ai::PendingActions,
    /// Live provider sessions by run id (F1/F4).
    pub live_sessions: runner::LiveSessions,
}

const PUBLIC_PATHS: &[&str] = &[
    "/",
    "/index.html",
    "/styles.css",
    "/api.js",
    "/ui.js",
    "/views.js",
    "/ai.js",
    "/app.js",
    "/favicon.svg",
    "/fixture",
    "/fpcheck",
    "/api/status",
    "/api/setup",
    "/api/auth/login",
];

async fn auth_mw(State(app): State<Arc<App>>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();

    let token = extract_token(&req);
    let ctx = token.as_deref().and_then(|t| {
        let conn = app.db.0.lock().unwrap();
        auth::user_for_token(&conn, t)
    });

    let is_public = PUBLIC_PATHS.contains(&path.as_str());
    if !is_public && ctx.is_none() {
        return error::ApiError::unauthorized().into_response();
    }
    if let Some(c) = ctx {
        req.extensions_mut().insert(c);
    }
    next.run(req).await
}

fn extract_token(req: &Request) -> Option<String> {
    // Authorization: Bearer <token> (for scripted clients / tests)
    if let Some(value) = req.headers().get(axum::http::header::AUTHORIZATION) {
        if let Ok(s) = value.to_str() {
            if let Some(rest) = s.strip_prefix("Bearer ") {
                if !rest.trim().is_empty() {
                    return Some(rest.trim().to_string());
                }
            }
        }
    }
    // Cookie: bo_session=<token> (browser SPA)
    if let Some(value) = req.headers().get(axum::http::header::COOKIE) {
        if let Ok(s) = value.to_str() {
            for pair in s.split(';') {
                let pair = pair.trim();
                if let Some(tok) = pair.strip_prefix("bo_session=") {
                    if !tok.is_empty() {
                        return Some(tok.to_string());
                    }
                }
            }
        }
    }
    None
}

async fn fallback(req: Request) -> Response {
    let path = req.uri().path();
    if !path.starts_with("/api/") {
        // SPA fallback: serve the shell for any non-API GET.
        return axum::response::Html(web::INDEX_HTML).into_response();
    }
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error": {"code": "NOT_FOUND", "message": "Unknown API route"}})),
    )
        .into_response()
}

fn seed(conn: &rusqlite::Connection) {
    if let Err(e) = db::seed(conn) {
        panic!("failed to seed database: {e}");
    }
    // Runs are executed in-process; a previous crash/restart leaves them
    // orphaned. Mark them INTERRUPTED — never silently re-run them.
    let _ = conn.execute(
        "UPDATE runs SET status='interrupted', error_code='PROCESS_RESTARTED', finished_at=?1
         WHERE status IN ('queued','preflight','launching','running','waiting_for_human')",
        rusqlite::params![chrono::Utc::now().to_rfc3339()],
    );
}

/// Prints the console URL in the OS default browser (F6: installed mode
/// auto-opens; `--no-open` or the installer's second shortcut suppress it).
fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("cmd")
        .args(["/c", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = result {
        tracing::info!(url = %url, error = %e, "could not auto-open the browser — open the console URL manually");
    }
}

#[tokio::main]
async fn main() {
    // ---- CLI flags (v0.2): --version, --no-open, --port N, --data-dir PATH
    let mut no_open = false;
    let mut flag_port: Option<u16> = None;
    let mut flag_data: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" => {
                println!("browserops {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--no-open" => no_open = true,
            "--port" => {
                flag_port = args.next().and_then(|v| v.parse().ok());
            }
            "--data-dir" => flag_data = args.next(),
            "--help" | "-h" => {
                println!(
                    "BrowserOps Console {} — authorized browser automation & QA",
                    env!("CARGO_PKG_VERSION")
                );
                println!("Usage: browserops.exe [--port 8787] [--data-dir ./data] [--no-open] [--version]");
                return;
            }
            other => {
                eprintln!("unknown flag '{other}' — try --help");
                std::process::exit(2);
            }
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "browserops=info".into()),
        )
        .init();

    let data_dir = PathBuf::from(
        flag_data
            .or_else(|| std::env::var("BROWSEROPS_DATA").ok())
            .unwrap_or_else(|| "./data".into()),
    );
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        panic!("cannot create data directory {}: {e}", data_dir.display());
    }

    let db = db::Db::open(&data_dir.join("browserops.db")).expect("open database");
    seed(&db.0.lock().unwrap());

    let vault = vault::Vault::load(&data_dir);
    let app = Arc::new(App {
        db,
        vault,
        ai_pending: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        live_sessions: runner::LiveSessions::default(),
    });

    let host = std::env::var("BROWSEROPS_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port: u16 = flag_port
        .or_else(|| {
            std::env::var("BROWSEROPS_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
        })
        .unwrap_or(8787);

    let router = web::router()
        .merge(routes::router())
        .fallback(fallback)
        .layer(axum::middleware::from_fn_with_state(app.clone(), auth_mw))
        .with_state(app);

    let listener = tokio::net::TcpListener::bind((host.as_str(), port))
        .await
        .unwrap_or_else(|e| panic!("cannot bind {host}:{port}: {e}"));

    let console_url = format!("http://{host}:{port}/");
    if !no_open {
        open_browser(&console_url);
    }

    eprintln!(
        r#"
  ┌─────────────────────────────────────────────────────┐
  │            BrowserOps Console  v{:<10}        │
  │                                                     │
  │   Local UI:   http://{}:{:<8}                │
  │   Fixture:    http://{}:{:<8}fixture        │
  │   Data dir:   ./data  (SQLite + AES-256-GCM vault)  │
  │                                                     │
  │   Authorized-use only. Allowlist guard is enforced. │
  └─────────────────────────────────────────────────────┘
"#,
        env!("CARGO_PKG_VERSION"),
        host,
        port.to_string() + "/",
        host,
        port.to_string() + "/",
    );

    if let Err(e) = axum::serve(listener, router).await {
        eprintln!("server error: {e}");
        std::process::exit(1);
    }
}
