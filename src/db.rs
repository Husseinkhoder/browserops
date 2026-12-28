use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

/// Thin synchronous wrapper around a single SQLite connection.
/// The console is a single-user-per-request loopback service; a mutex is
/// deliberate (no async DB pool complexity) and lock scopes never await.
pub struct Db(pub Mutex<Connection>);

impl Db {
    pub fn open(path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;",
        )?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self(Mutex::new(conn)))
    }
}

/// v0.2 additive migration: new columns on tables that existed in v0.1.
/// `CREATE TABLE IF NOT EXISTS` handles new tables; existing installs get
/// the missing columns via ALTER TABLE (idempotent — checked first).
pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let add = |table: &str, column: &str, decl: &str| -> rusqlite::Result<()> {
        let has: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = '{column}'"),
            [],
            |r| r.get(0),
        )?;
        if has == 0 {
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl};"))?;
        }
        Ok(())
    };
    add("browser_profiles", "provider_id", "INTEGER")?;
    add(
        "browser_profiles",
        "fingerprint_json",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    add("recipes", "provider_id", "INTEGER")?;
    add("runs", "provider_id", "INTEGER")?;
    add("runs", "recorded", "INTEGER NOT NULL DEFAULT 0")?;
    add("runs", "record_started_at", "TEXT")?;
    add("runs", "mode", "TEXT NOT NULL DEFAULT 'simulation'")?;
    Ok(())
}

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    role          TEXT NOT NULL CHECK (role IN ('admin','operator','viewer')),
    active        INTEGER NOT NULL DEFAULT 1,
    created_by    TEXT NOT NULL DEFAULT '',
    created_at    TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS workspaces (
    id                     INTEGER PRIMARY KEY AUTOINCREMENT,
    name                   TEXT NOT NULL UNIQUE,
    description            TEXT NOT NULL DEFAULT '',
    confirm_before_submit  INTEGER NOT NULL DEFAULT 1,
    created_at             TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS workspace_domains (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    workspace_id   INTEGER NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    domain         TEXT NOT NULL,
    acknowledged_by TEXT NOT NULL,
    created_at     TEXT NOT NULL,
    UNIQUE (workspace_id, domain)
);

CREATE TABLE IF NOT EXISTS browser_profiles (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    label        TEXT NOT NULL,
    engine       TEXT NOT NULL CHECK (engine IN ('fixture','donut','camoufox')),
    os_target    TEXT NOT NULL DEFAULT 'windows',
    workspace_id INTEGER REFERENCES workspaces(id) ON DELETE SET NULL,
    notes        TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL DEFAULT 'unconfigured',
    created_by   TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS egress_profiles (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    label      TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('proxy','wireguard','proton','expressvpn')),
    scope      TEXT NOT NULL DEFAULT 'profile' CHECK (scope IN ('profile','host')),
    host       TEXT NOT NULL DEFAULT '',
    port       INTEGER,
    secret_ref TEXT NOT NULL DEFAULT '',
    status     TEXT NOT NULL DEFAULT 'unverified',
    created_by TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS recipes (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT NOT NULL,
    domain         TEXT NOT NULL,
    description    TEXT NOT NULL DEFAULT '',
    steps_json     TEXT NOT NULL DEFAULT '[]',
    status         TEXT NOT NULL DEFAULT 'draft',
    version        INTEGER NOT NULL DEFAULT 0,
    sealed_package TEXT NOT NULL DEFAULT '',
    package_hash   TEXT NOT NULL DEFAULT '',
    policy_result  TEXT NOT NULL DEFAULT '',
    created_by     TEXT NOT NULL DEFAULT '',
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS recipe_versions (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    recipe_id      INTEGER NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
    version        INTEGER NOT NULL,
    sealed_package TEXT NOT NULL,
    package_hash   TEXT NOT NULL,
    created_by     TEXT NOT NULL,
    created_at     TEXT NOT NULL,
    UNIQUE (recipe_id, version)
);

CREATE TABLE IF NOT EXISTS runs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    recipe_id     INTEGER NOT NULL REFERENCES recipes(id),
    recipe_name   TEXT NOT NULL,
    profile_id    INTEGER REFERENCES browser_profiles(id) ON DELETE SET NULL,
    profile_label TEXT NOT NULL DEFAULT '',
    egress_id     INTEGER REFERENCES egress_profiles(id) ON DELETE SET NULL,
    status        TEXT NOT NULL DEFAULT 'queued',
    mode          TEXT NOT NULL DEFAULT 'simulation',
    gate_required INTEGER NOT NULL DEFAULT 1,
    error_code    TEXT,
    started_by    TEXT NOT NULL DEFAULT '',
    started_at    TEXT NOT NULL,
    finished_at   TEXT
);

CREATE TABLE IF NOT EXISTS run_steps (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id      INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    idx         INTEGER NOT NULL,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'pending',
    detail      TEXT NOT NULL DEFAULT '',
    started_at  TEXT,
    finished_at TEXT
);

CREATE TABLE IF NOT EXISTS audit_events (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    ts        TEXT NOT NULL,
    actor     TEXT NOT NULL,
    action    TEXT NOT NULL,
    scope     TEXT NOT NULL DEFAULT '',
    result    TEXT NOT NULL DEFAULT 'ok',
    details   TEXT NOT NULL DEFAULT '',
    hash      TEXT NOT NULL,
    prev_hash TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_runs_status   ON runs(status);
CREATE INDEX IF NOT EXISTS idx_steps_run     ON run_steps(run_id, idx);
CREATE INDEX IF NOT EXISTS idx_audit_id      ON audit_events(id DESC);
CREATE INDEX IF NOT EXISTS idx_domains_ws    ON workspace_domains(workspace_id);

CREATE TABLE IF NOT EXISTS providers (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    kind             TEXT NOT NULL CHECK (kind IN ('chromium','donut','camoufox')),
    name             TEXT NOT NULL,
    executable_path  TEXT NOT NULL DEFAULT '',
    base_url         TEXT NOT NULL DEFAULT '',
    profile_ref      TEXT NOT NULL DEFAULT '',
    headless         INTEGER NOT NULL DEFAULT 0,
    enabled          INTEGER NOT NULL DEFAULT 1,
    api_key_sealed   TEXT NOT NULL DEFAULT '',
    created_by       TEXT NOT NULL DEFAULT '',
    created_at       TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS explore_snapshots (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id       INTEGER,
    url          TEXT NOT NULL,
    host         TEXT NOT NULL DEFAULT '',
    profile_id   INTEGER,
    provider_id  INTEGER,
    payload_json TEXT NOT NULL,
    created_by   TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS recorder_events (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id      INTEGER NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    payload_json TEXT NOT NULL DEFAULT '{}',
    ts          TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ai_settings (
    id             INTEGER PRIMARY KEY CHECK (id = 1),
    base_url       TEXT NOT NULL DEFAULT 'http://127.0.0.1:11434/v1',
    model          TEXT NOT NULL DEFAULT '',
    temperature    REAL NOT NULL DEFAULT 0.2,
    max_tokens     INTEGER NOT NULL DEFAULT 1024,
    system_prompt  TEXT NOT NULL DEFAULT '',
    daily_cap      INTEGER NOT NULL DEFAULT 100,
    api_key_sealed TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS ai_sessions (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    user       TEXT NOT NULL,
    title      TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ai_messages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id INTEGER NOT NULL REFERENCES ai_sessions(id) ON DELETE CASCADE,
    role       TEXT NOT NULL CHECK (role IN ('user','assistant')),
    content    TEXT NOT NULL DEFAULT '',
    tool_trace TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ai_usage (
    user_id  TEXT NOT NULL,
    day      TEXT NOT NULL,
    requests INTEGER NOT NULL DEFAULT 0,
    tokens   INTEGER NOT NULL DEFAULT 0,
    UNIQUE (user_id, day)
);

CREATE INDEX IF NOT EXISTS idx_providers_kind  ON providers(kind);
CREATE INDEX IF NOT EXISTS idx_explore_created ON explore_snapshots(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_rec_events_run  ON recorder_events(run_id, id);
CREATE INDEX IF NOT EXISTS idx_ai_msgs_session ON ai_messages(session_id, id);
"#;

/// First-run seed: a default workspace whose allowlist contains the loopback
/// fixture host, and default settings. Runs against the built-in fixture page
/// therefore pass the authorization guard out of the box.
pub fn seed(conn: &Connection) -> rusqlite::Result<()> {
    let ws_count: i64 = conn.query_row("SELECT COUNT(*) FROM workspaces", [], |r| r.get(0))?;
    if ws_count == 0 {
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO workspaces(name, description, created_at) VALUES('Default', 'Default workspace for local fixture testing', ?1)",
            rusqlite::params![now],
        )?;
        let ws_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO workspace_domains(workspace_id, domain, acknowledged_by, created_at) VALUES(?1, '127.0.0.1', 'system', ?2)",
            rusqlite::params![ws_id, now],
        )?;
    }

    let defaults: &[(&str, &str)] = &[
        ("captcha_mode", "off"),
        ("require_submit_confirmation", "1"),
        ("max_concurrent_runs", "2"),
        ("app_name", "BrowserOps Console"),
    ];
    for (k, v) in defaults {
        conn.execute(
            "INSERT OR IGNORE INTO settings(key, value) VALUES(?1, ?2)",
            rusqlite::params![k, v],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_and_seed_apply_cleanly() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        migrate(&conn).unwrap();
        migrate(&conn).unwrap(); // idempotent
        seed(&conn).unwrap();
        seed(&conn).unwrap(); // idempotent
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM workspace_domains WHERE domain='127.0.0.1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1);
        // v0.2 tables + columns exist
        let providers: i64 = conn
            .query_row("SELECT COUNT(*) FROM providers", [], |r| r.get(0))
            .unwrap();
        assert_eq!(providers, 0);
        conn.execute(
            "INSERT INTO recipes(name, domain, created_at, updated_at) VALUES('t', 'example.com', '', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs(recipe_id, recipe_name, started_at) VALUES(1, 'x', '')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE runs SET provider_id = 3, recorded = 1 WHERE id = 1",
            [],
        )
        .unwrap();
        let p: i64 = conn
            .query_row("SELECT provider_id FROM runs WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(p, 3);
    }
}
