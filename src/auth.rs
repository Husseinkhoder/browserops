use argon2::password_hash::{PasswordHash, SaltString};
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use chrono::{Duration, Utc};
use rand::rngs::OsRng;
use rand::RngCore;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::error::{ApiError, ApiResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Admin,
    Operator,
    Viewer,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Operator => "operator",
            Role::Viewer => "viewer",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "admin" => Some(Role::Admin),
            "operator" => Some(Role::Operator),
            "viewer" => Some(Role::Viewer),
            _ => None,
        }
    }

    pub fn can_operate(self) -> bool {
        matches!(self, Role::Admin | Role::Operator)
    }
}

/// Identity of the caller, injected into request extensions by auth middleware.
#[derive(Debug, Clone)]
pub struct AuthCtx {
    pub user_id: i64,
    pub username: String,
    pub role: Role,
    /// Raw session token (so logout can revoke it; never logged).
    pub token: String,
}

pub fn require_admin(ctx: &AuthCtx) -> ApiResult<()> {
    if ctx.role == Role::Admin {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "Administrator role required for this action",
        ))
    }
}

pub fn require_operator(ctx: &AuthCtx) -> ApiResult<()> {
    if ctx.role.can_operate() {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "Operator role required for this action",
        ))
    }
}

// ---------------------------------------------------------------------------
// Password hashing (Argon2id) and session tokens
// ---------------------------------------------------------------------------

pub fn hash_password(pw: &str) -> Result<String, String> {
    let mut salt_bytes = [0u8; 16];
    OsRng.fill_bytes(&mut salt_bytes);
    let salt = SaltString::encode_b64(&salt_bytes).map_err(|e| e.to_string())?;
    Argon2::default()
        .hash_password(pw.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

pub fn verify_password(pw: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(pw.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

pub fn new_token() -> String {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Creates a 7-day opaque session. Only the SHA-256 hash of the token is
/// persisted, so a database leak does not yield usable cookies.
pub fn create_session(conn: &Connection, user_id: i64) -> ApiResult<String> {
    let _ = conn.execute(
        "DELETE FROM sessions WHERE expires_at < ?1",
        rusqlite::params![Utc::now().to_rfc3339()],
    );
    let token = new_token();
    let now = Utc::now();
    conn.execute(
        "INSERT INTO sessions(token_hash, user_id, created_at, expires_at) VALUES(?1, ?2, ?3, ?4)",
        rusqlite::params![
            hash_token(&token),
            user_id,
            now.to_rfc3339(),
            (now + Duration::days(7)).to_rfc3339()
        ],
    )?;
    Ok(token)
}

pub fn user_for_token(conn: &Connection, token: &str) -> Option<AuthCtx> {
    let h = hash_token(token);
    let (user_id, username, role, active): (i64, String, String, i64) = conn
        .query_row(
            "SELECT u.id, u.username, u.role, u.active
             FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.expires_at > ?2",
            rusqlite::params![h, Utc::now().to_rfc3339()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok()?;
    if active == 0 {
        return None;
    }
    let role = Role::parse(&role)?;
    Some(AuthCtx {
        user_id,
        username,
        role,
        token: token.to_string(),
    })
}

pub fn delete_session(conn: &Connection, token: &str) {
    let _ = conn.execute(
        "DELETE FROM sessions WHERE token_hash = ?1",
        rusqlite::params![hash_token(token)],
    );
}

pub fn session_cookie(token: &str) -> String {
    format!("bo_session={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=604800")
}

pub fn clear_cookie() -> String {
    "bo_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0".to_string()
}

pub fn validate_username(name: &str) -> ApiResult<()> {
    let ok_len = (3..=32).contains(&name.chars().count());
    let ok_chars = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
    if !ok_len || !ok_chars {
        return Err(ApiError::invalid(
            "Username must be 3-32 characters (letters, digits, _ - .)",
        ));
    }
    Ok(())
}

pub fn validate_password(pw: &str) -> ApiResult<()> {
    if pw.len() < 8 || pw.len() > 128 {
        return Err(ApiError::invalid("Password must be 8-128 characters"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_roundtrip() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(verify_password("correct horse battery", &h));
        assert!(!verify_password("wrong", &h));
    }

    #[test]
    fn username_rules() {
        assert!(validate_username("admin_1").is_ok());
        assert!(validate_username("a").is_err());
        assert!(validate_username("bad name!").is_err());
    }
}
