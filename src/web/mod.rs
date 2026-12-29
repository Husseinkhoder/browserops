use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use std::sync::Arc;

pub const INDEX_HTML: &str = include_str!("index.html");
pub const STYLES_CSS: &str = include_str!("styles.css");
pub const API_JS: &str = include_str!("api.js");
pub const UI_JS: &str = include_str!("ui.js");
pub const VIEWS_JS: &str = include_str!("views.js");
pub const AI_JS: &str = include_str!("ai.js");
pub const APP_JS: &str = include_str!("app.js");
pub const FIXTURE_HTML: &str = include_str!("fixture.html");
pub const FPCHECK_HTML: &str = include_str!("fpcheck.html");
pub const FAVICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#6366f1"/><stop offset="1" stop-color="#8b5cf6"/></linearGradient></defs><path fill="url(#g)" d="M16 2l11 4v8c0 7.2-4.7 12.4-11 16C9.7 26.4 5 21.2 5 14V6l11-4z"/><circle cx="16" cy="13" r="3.4" fill="#0b1020"/></svg>"##;

fn css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLES_CSS,
    )
        .into_response()
}

fn js(content: &'static str) -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        content,
    )
        .into_response()
}

fn svg() -> Response {
    ([(header::CONTENT_TYPE, "image/svg+xml")], FAVICON_SVG).into_response()
}

/// Static asset routes. The SPA uses hash routing, so only "/" serves the app
/// shell; "/fixture" is the public local test page used by recipes, and
/// "/fpcheck" is the public fingerprint check page (F5) a profile browser can
/// open without logging in to validate its applied identity.
pub fn router() -> Router<Arc<crate::App>> {
    Router::new()
        .route("/", get(|| async { Html(INDEX_HTML) }))
        .route("/index.html", get(|| async { Html(INDEX_HTML) }))
        .route("/styles.css", get(|| async { css() }))
        .route("/api.js", get(|| async { js(API_JS) }))
        .route("/ui.js", get(|| async { js(UI_JS) }))
        .route("/views.js", get(|| async { js(VIEWS_JS) }))
        .route("/ai.js", get(|| async { js(AI_JS) }))
        .route("/app.js", get(|| async { js(APP_JS) }))
        .route("/favicon.svg", get(|| async { svg() }))
        .route("/fixture", get(|| async { Html(FIXTURE_HTML) }))
        .route("/fpcheck", get(|| async { Html(FPCHECK_HTML) }))
}
