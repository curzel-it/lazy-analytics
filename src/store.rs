use crate::events::{Batch, Source};
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::Mutex;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS analytics_sessions (
  id TEXT PRIMARY KEY,
  install TEXT NOT NULL,
  platform TEXT,
  version TEXT,
  build TEXT,
  os TEXT,
  device TEXT,
  display TEXT,
  user TEXT,
  started_at INTEGER NOT NULL,
  last_seen_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS analytics_sessions_started ON analytics_sessions(started_at);
CREATE INDEX IF NOT EXISTS analytics_sessions_install ON analytics_sessions(install, started_at);
CREATE TABLE IF NOT EXISTS analytics_events (
  id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL,
  name TEXT NOT NULL,
  user TEXT,
  session TEXT,
  install TEXT,
  source TEXT NOT NULL,
  payload TEXT,
  client_id TEXT
);
CREATE INDEX IF NOT EXISTS analytics_events_at ON analytics_events(at);
CREATE INDEX IF NOT EXISTS analytics_events_name ON analytics_events(name, at);
CREATE INDEX IF NOT EXISTS analytics_events_user ON analytics_events(user, at);
CREATE INDEX IF NOT EXISTS analytics_events_session ON analytics_events(session, at);
CREATE UNIQUE INDEX IF NOT EXISTS analytics_events_client_id ON analytics_events(install, client_id) WHERE client_id IS NOT NULL;
";

/// Session columns added after the first release, made on databases that predate them.
const LATER_COLUMNS: [&str; 4] = ["version", "os", "device", "display"];

/// A session never stretches past this, so a device left open on a table does not count for days.
const LONGEST_SESSION: i64 = 6 * 60 * 60 * 1000;

/// The analytics tables, kept beside the host's own in its database.
pub struct Store {
    pub(crate) conn: Mutex<Connection>,
}

/// Opens `url` (`sqlite:///abs/path.db`, `sqlite://rel.db`, a bare path or `:memory:`) and makes the
/// `analytics_*` tables when they are missing. Nothing else in the database is touched.
pub fn open(url: &str) -> rusqlite::Result<Store> {
    let path = url.strip_prefix("sqlite://").unwrap_or(url);
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    let existing: Vec<String> = {
        let mut statement = conn.prepare("SELECT name FROM pragma_table_info('analytics_sessions')")?;
        let rows = statement.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if !existing.is_empty() {
        for column in LATER_COLUMNS.iter().filter(|c| !existing.iter().any(|e| e == *c)) {
            conn.execute_batch(&format!("ALTER TABLE analytics_sessions ADD COLUMN {column} TEXT"))?;
        }
        let has_client_id: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('analytics_events') WHERE name = 'client_id'", [], |r| r.get(0))?;
        if !has_client_id {
            conn.execute_batch("ALTER TABLE analytics_events ADD COLUMN client_id TEXT")?;
        }
    }
    conn.execute_batch(SCHEMA)?;
    Ok(Store { conn: Mutex::new(conn) })
}

impl Store {
    /// Records `batch` as received at `now`: touches its session and inserts its events.
    pub fn record(&self, batch: &Batch, now: i64) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;
        // a session began no later than its earliest event, which may have waited on the device
        let earliest = now - batch.events.iter().map(|e| e.ago).max().unwrap_or(0);
        if let (Some(session), Some(install)) = (&batch.session, &batch.install) {
            let started: Option<i64> = tx
                .query_row("SELECT started_at FROM analytics_sessions WHERE id = ?", [session], |r| r.get(0))
                .optional()?;
            match started {
                None => {
                    tx.execute(
                        "INSERT INTO analytics_sessions (id, install, platform, version, build, os, device, display, user, started_at, last_seen_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                        params![session, install, batch.platform, batch.version, batch.build, batch.os, batch.device, batch.display, batch.user, earliest, now],
                    )?;
                }
                Some(started) => {
                    tx.execute(
                        "UPDATE analytics_sessions SET started_at = MIN(started_at, ?), last_seen_at = MAX(last_seen_at, ?), user = COALESCE(?, user), display = COALESCE(?, display) WHERE id = ?",
                        params![earliest, now.min(started.min(earliest) + LONGEST_SESSION), batch.user, batch.display, session],
                    )?;
                }
            }
        }
        let source = match batch.source {
            Source::Client => "client",
            Source::Server => "server",
        };
        {
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO analytics_events (at, name, user, session, install, source, payload, client_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            for event in &batch.events {
                insert.execute(params![
                    now - event.ago,
                    event.name,
                    event.user.as_ref().or(batch.user.as_ref()),
                    batch.session,
                    batch.install,
                    source,
                    event.payload.as_ref().map(|p| p.to_string()),
                    event.id,
                ])?;
            }
        }
        tx.commit()
    }

    /// Deletes events and sessions older than `before`.
    pub fn prune(&self, before: i64) -> rusqlite::Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM analytics_events WHERE at < ?", [before])?;
        conn.execute("DELETE FROM analytics_sessions WHERE last_seen_at < ?", [before])?;
        Ok(())
    }
}
