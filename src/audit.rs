use chrono::Utc;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

/// Append-only, hash-chained audit trail. Each event's hash covers the
/// previous hash, so silent edits or deletions are detectable.
pub fn record(
    conn: &Connection,
    actor: &str,
    action: &str,
    scope: &str,
    result: &str,
    details: &str,
) -> rusqlite::Result<String> {
    let ts = Utc::now().to_rfc3339();
    let prev: String = conn
        .query_row(
            "SELECT hash FROM audit_events ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "GENESIS".to_string());
    let material = format!("{prev}|{ts}|{actor}|{action}|{scope}|{result}|{details}");
    let hash = hex::encode(Sha256::digest(material.as_bytes()));
    conn.execute(
        "INSERT INTO audit_events(ts, actor, action, scope, result, details, hash, prev_hash)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![ts, actor, action, scope, result, details, hash, prev],
    )?;
    Ok(hash)
}

/// Verifies the full chain integrity (used by tests and could be surfaced in
/// the audit view).
pub fn verify_chain(conn: &Connection) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(
        "SELECT ts, actor, action, scope, result, details, hash, prev_hash
         FROM audit_events ORDER BY id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
        ))
    })?;
    let mut prev = "GENESIS".to_string();
    for row in rows {
        let (ts, actor, action, scope, result, details, hash, prev_hash) = row?;
        if prev_hash != prev {
            return Ok(false);
        }
        let material = format!("{prev}|{ts}|{actor}|{action}|{scope}|{result}|{details}");
        let expect = hex::encode(Sha256::digest(material.as_bytes()));
        if expect != hash {
            return Ok(false);
        }
        prev = hash;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{seed, SCHEMA};

    #[test]
    fn chain_detects_tampering() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        seed(&conn).unwrap();
        record(&conn, "admin", "user_created", "users", "ok", "u=alice").unwrap();
        record(
            &conn,
            "admin",
            "domain_added",
            "workspaces:1",
            "ok",
            "d=example.com",
        )
        .unwrap();
        assert!(verify_chain(&conn).unwrap());

        // Tamper with a detail field.
        conn.execute("UPDATE audit_events SET details='u=evil' WHERE id=1", [])
            .unwrap();
        assert!(!verify_chain(&conn).unwrap());
    }
}
