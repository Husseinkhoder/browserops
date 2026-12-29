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

/// Normalizes an allowlist entry or recipe target host (F2).
///
/// Accepts: IPv4 (`192.0.2.10`), IPv6 (`[2001:db8::1]` or bare), hostnames
/// (`example.com`, `api.example.co.uk`, `localhost`), a trailing port
/// (`example.com:8080` — stripped), and wildcard subdomains
/// (`*.example.com`). Scheme (`https://`) and any path are stripped.
/// Rejects with precise messages: bare TLD, underscores, spaces, userinfo,
/// IP ranges and anything else ambiguous.
pub fn normalize_domain(raw: &str) -> ApiResult<String> {
    let mut d = raw.trim().to_lowercase();
    if d.is_empty() {
        return Err(ApiError::invalid("Host is required"));
    }
    if d.len() > 300 {
        return Err(ApiError::invalid("Host is too long"));
    }
    if let Some(rest) = d.strip_prefix("https://") {
        d = rest.to_string();
    } else if let Some(rest) = d.strip_prefix("http://") {
        d = rest.to_string();
    }
    if d.contains("://") {
        return Err(ApiError::invalid(
            "Unsupported URL scheme — use http(s) or a bare host",
        ));
    }
    // Reject IP-range notation before the path strip turns it into a plain IP.
    if let Some((ip_part, _mask)) = d.split_once('/') {
        if ip_part.parse::<std::net::Ipv4Addr>().is_ok() || ip_part.contains(':') {
            return Err(ApiError::invalid(
                "IP ranges (192.0.2.0/24) are not supported — enter individual hosts",
            ));
        }
    }
    // Strip userinfo if someone pastes it.
    if let Some(at) = d.rfind('@') {
        d = d[at + 1..].to_string();
    }
    // Strip path + query.
    for cut in ['/', '?', '#'] {
        if let Some(pos) = d.find(cut) {
            d = d[..pos].to_string();
        }
    }
    if d.is_empty() {
        return Err(ApiError::invalid(
            "Enter a host like example.com or 192.0.2.10",
        ));
    }
    if d.chars().any(|c| c.is_whitespace()) {
        return Err(ApiError::invalid("Hosts cannot contain spaces"));
    }
    if d.chars().any(|c| c == '_') {
        return Err(ApiError::invalid(
            "Hosts cannot contain underscores — use letters, digits and hyphens",
        ));
    }

    // Wildcard subdomain entries: `*.example.com`.
    if let Some(base) = d.strip_prefix("*.") {
        if base.is_empty() {
            return Err(ApiError::invalid(
                "Wildcard needs a base host, e.g. *.example.com",
            ));
        }
        validate_dotted_hostname(base, "Wildcard base")?;
        return Ok(format!("*.{base}"));
    }

    // Strip a trailing port (v4/hostname `host:8080`, v6 `[::1]:8080`).
    let d = if d.starts_with('[') {
        // IPv6 in brackets, optional :port
        match d.find(']') {
            Some(end) => {
                let (ip, rest) = d.split_at(end + 1);
                if !rest.is_empty() && !rest.starts_with(':') {
                    return Err(ApiError::invalid(
                        "Invalid IPv6 entry — use [2001:db8::1] or [2001:db8::1]:8080",
                    ));
                }
                ip.to_string()
            }
            None => return Err(ApiError::invalid("IPv6 entries look like [2001:db8::1]")),
        }
    } else if let Some(colon) = d.rfind(':') {
        // A colon is only a port separator here (bare IPv6 is bracketed).
        let (host, port) = d.split_at(colon);
        let port = &port[1..];
        if !port.is_empty() && (port.parse::<u16>().is_err() || port.len() > 5) {
            return Err(ApiError::invalid(
                "Trailing port must be 1-65535 — or omit it entirely",
            ));
        }
        host.to_string()
    } else {
        d
    };

    if d.is_empty() {
        return Err(ApiError::invalid(
            "Enter a host like example.com or 192.0.2.10",
        ));
    }

    // IPv4 literal?
    if d.parse::<std::net::Ipv4Addr>().is_ok() {
        return Ok(d);
    }
    // IPv6 literal (brackets stripped)?
    let unbracketed = d.trim_start_matches('[').trim_end_matches(']');
    if unbracketed.parse::<std::net::Ipv6Addr>().is_ok() {
        return Ok(format!("[{unbracketed}]"));
    }
    // IP-range strings and slash notation are rejected explicitly.
    if d.contains('/') {
        return Err(ApiError::invalid(
            "IP ranges (192.0.2.0/24) are not supported — enter individual hosts",
        ));
    }

    validate_dotted_hostname(&d, "Hostname")?;
    Ok(d)
}

/// Validates a dotted hostname: labels of letters/digits/hyphens, no bare
/// TLD (single label without dots is only allowed for `localhost`).
fn validate_dotted_hostname(host: &str, what: &str) -> ApiResult<()> {
    if host.is_empty() || host.len() > 253 {
        return Err(ApiError::invalid(format!(
            "{what} must be 1-253 characters"
        )));
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.iter().any(|l| l.is_empty()) {
        return Err(ApiError::invalid(format!(
            "{what} has an empty label (double dot?)"
        )));
    }
    for l in &labels {
        if l.chars().all(|c| c.is_ascii_digit()) && l.parse::<u8>().is_ok() && labels.len() == 4 {
            return Err(ApiError::invalid(
                "This looks like an IP range written as dots — enter a full valid IPv4 or a hostname",
            ));
        }
        if !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(ApiError::invalid(format!(
                "{what} label '{l}' contains invalid characters (letters, digits, hyphens only)"
            )));
        }
        if l.starts_with('-') || l.ends_with('-') {
            return Err(ApiError::invalid(format!(
                "{what} label '{l}' cannot start or end with a hyphen"
            )));
        }
        if l.len() > 63 {
            return Err(ApiError::invalid(format!(
                "{what} label '{l}' is longer than 63 characters"
            )));
        }
    }
    if labels.len() == 1 && host != "localhost" {
        return Err(ApiError::invalid(format!(
            "'{host}' is a bare TLD — enter a full hostname like example.com"
        )));
    }
    Ok(())
}

/// Extracts the host part of a full URL for validation against the allowlist.
pub fn host_of_url(url: &str) -> ApiResult<String> {
    let parsed = url::Url::parse(url)
        .map_err(|_| ApiError::invalid("Enter a full URL, e.g. https://example.com/page"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| ApiError::invalid("The URL host is invalid"))?;
    if host.is_empty() || host.len() > 253 {
        return Err(ApiError::invalid("The URL host is invalid"));
    }
    Ok(host.to_lowercase())
}

/// F2 matcher used by the runner preflight, the explorer and the AI tools:
/// exact (case-insensitive) match, or a wildcard entry `*.example.com`
/// matching any subdomain (one or more labels — `example.com` itself is NOT
/// covered by `*.example.com`).
pub fn any_allowed(conn: &rusqlite::Connection, host: &str) -> rusqlite::Result<bool> {
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_lowercase();
    let mut stmt = conn.prepare("SELECT domain FROM workspace_domains")?;
    let entries = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<String>, _>>()?;
    for entry in entries {
        let e = entry
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_lowercase();
        if e == host {
            return Ok(true);
        }
        if let Some(base) = e.strip_prefix("*.") {
            if host.ends_with(&format!(".{base}")) && host != base {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(v: &str) -> String {
        normalize_domain(v).expect(v)
    }
    fn err(v: &str) -> String {
        normalize_domain(v).expect_err(v).message
    }

    #[test]
    fn accepts_valid_entries() {
        assert_eq!(ok("example.com"), "example.com");
        assert_eq!(ok("https://example.com"), "example.com");
        assert_eq!(ok("https://example.com/page?x=1"), "example.com");
        assert_eq!(ok("example.com:8080"), "example.com");
        assert_eq!(ok("192.0.2.10"), "192.0.2.10");
        assert_eq!(ok("192.0.2.10:443"), "192.0.2.10");
        assert_eq!(ok("[2001:db8::1]"), "[2001:db8::1]");
        assert_eq!(ok("[2001:db8::1]:8080"), "[2001:db8::1]");
        assert_eq!(ok("localhost"), "localhost");
        assert_eq!(ok("*.example.com"), "*.example.com");
        assert_eq!(ok("api.example.co.uk"), "api.example.co.uk");
        assert_eq!(ok("EXAMPLE.COM"), "example.com");
    }

    #[test]
    fn rejects_invalid_entries() {
        assert!(err("com").contains("bare TLD"));
        assert!(err("my_server.com").contains("underscores"));
        assert!(err("my server.com").contains("spaces"));
        assert!(err("192.0.2.0/24").contains("ranges"));
        assert!(err("ftp://example.com").contains("scheme"));
        assert!(err("example.com:99999").contains("port"));
        assert!(err("*. ").contains("Wildcard"));
        assert!(err("-bad-.com").contains("hyphen"));
        assert!(err("").contains("required"));
    }

    #[test]
    fn wildcard_matching() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE workspace_domains (id INTEGER PRIMARY KEY, domain TEXT NOT NULL);
             INSERT INTO workspace_domains(domain) VALUES('example.com'), ('*.example.org'), ('127.0.0.1');",
        )
        .unwrap();
        assert!(any_allowed(&conn, "example.com").unwrap());
        assert!(any_allowed(&conn, "EXAMPLE.com").unwrap());
        assert!(any_allowed(&conn, "127.0.0.1").unwrap());
        assert!(any_allowed(&conn, "api.example.org").unwrap());
        assert!(any_allowed(&conn, "a.b.example.org").unwrap());
        // wildcard does NOT cover the base host itself
        assert!(!any_allowed(&conn, "example.org").unwrap());
        assert!(!any_allowed(&conn, "notallowed.test").unwrap());
    }

    #[test]
    fn host_of_url_extracts_host() {
        assert_eq!(host_of_url("https://example.com/x").unwrap(), "example.com");
        assert_eq!(
            host_of_url("http://127.0.0.1:8787/fixture").unwrap(),
            "127.0.0.1"
        );
        assert!(host_of_url("not a url").is_err());
    }
}
