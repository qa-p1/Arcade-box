use arcade_contract::{ResultStatus, ToolResult};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Mutex,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub tool_id: String,
    pub status: String,
    pub created_at: String,
}

/// Persisted job metadata intentionally excludes requests, source paths,
/// output values, and error text. Job results remain in memory only.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredJob {
    pub id: String,
    pub tool_id: String,
    pub status: String,
    pub progress: Option<f64>,
    pub created_at: String,
    pub updated_at: String,
}

/// All persisted state lives behind this service. Input content and source paths
/// are intentionally absent from the history schema.
pub struct Storage {
    connection: Mutex<Connection>,
}

#[derive(Default)]
pub struct RankingSignals {
    pub favorites: HashSet<String>,
    pub uses: HashMap<String, u64>,
    /// How often and how lately each tool was run or picked from search ([`frecency`]): higher is more.
    pub frecency: HashMap<String, f64>,
    /// What was picked for what you typed: (normalized query, tool id, times).
    pub picks: Vec<(String, String, u64)>,
}

/// How many remembered (query, tool) picks are kept; the least recent go first.
const PICKS_KEPT: i64 = 500;

/// Frecency (Firefox's idea, as Raycast ranks): how often, weighted by how lately. A tool used ten times this week
/// outranks one used thirty times last spring.
pub fn frecency(times: u64, days_since: f64) -> f64 {
    let recency = if days_since <= 4.0 {
        1.0
    } else if days_since <= 14.0 {
        0.7
    } else if days_since <= 31.0 {
        0.5
    } else if days_since <= 90.0 {
        0.3
    } else {
        0.1
    };
    times.min(100) as f64 * recency
}

const MIGRATIONS: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS favorites (tool_id TEXT PRIMARY KEY);\
     CREATE TABLE IF NOT EXISTS usage (tool_id TEXT PRIMARY KEY, uses INTEGER NOT NULL DEFAULT 0, last_used TEXT NOT NULL);\
     CREATE TABLE IF NOT EXISTS history (id INTEGER PRIMARY KEY, tool_id TEXT NOT NULL, status TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);\
     CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);\
     CREATE TABLE IF NOT EXISTS custom_aliases (alias TEXT PRIMARY KEY, tool_id TEXT NOT NULL);\
     CREATE TABLE IF NOT EXISTS pipelines (id TEXT PRIMARY KEY, version INTEGER NOT NULL, definition_json TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);\
     CREATE TABLE IF NOT EXISTS jobs (id TEXT PRIMARY KEY, tool_id TEXT NOT NULL, status TEXT NOT NULL, progress REAL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);\
     CREATE TABLE IF NOT EXISTS provider_choices (capability TEXT PRIMARY KEY, executable_path TEXT NOT NULL);",
    "CREATE INDEX IF NOT EXISTS jobs_updated_at_idx ON jobs(updated_at DESC, created_at DESC);",
    // What Arcade Box changed in your files (a flow moved or renamed one), so it can be undone. Unlike history,
    // this keeps paths: undoing needs them. Only the latest ACTIVITY_KEPT entries stay.
    "CREATE TABLE IF NOT EXISTS activity (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, source TEXT NOT NULL, destination TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, undone INTEGER NOT NULL DEFAULT 0);",
    // What search learned: which tool you opened for what you typed (no inputs or paths). Bounded by PICKS_KEPT.
    "CREATE TABLE IF NOT EXISTS picks (query TEXT NOT NULL, tool_id TEXT NOT NULL, count INTEGER NOT NULL DEFAULT 0, last_used TEXT NOT NULL, PRIMARY KEY (query, tool_id));",
];

const ACTIVITY_KEPT: i64 = 300;

/// One change Arcade Box made to a file: `source` became `destination`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEntry {
    pub id: i64,
    /// "move" or "rename".
    pub kind: String,
    pub source: String,
    pub destination: String,
    pub created_at: String,
    pub undone: bool,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self, rusqlite::Error> {
        let connection = Connection::open(path)?;
        Self::initialize(connection)
    }

    pub fn in_memory() -> Result<Self, rusqlite::Error> {
        Self::initialize(Connection::open_in_memory()?)
    }

    fn initialize(mut connection: Connection) -> Result<Self, rusqlite::Error> {
        connection.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY);")?;
        for (index, migration) in MIGRATIONS.iter().enumerate() {
            let version = index as i64 + 1;
            let applied: Option<i64> = connection
                .query_row(
                    "SELECT version FROM schema_migrations WHERE version = ?1",
                    [version],
                    |r| r.get(0),
                )
                .optional()?;
            if applied.is_none() {
                let transaction = connection.transaction()?;
                transaction.execute_batch(migration)?;
                transaction.execute(
                    "INSERT INTO schema_migrations (version) VALUES (?1)",
                    [version],
                )?;
                transaction.commit()?;
            }
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn ranking_signals(&self) -> Result<RankingSignals, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut signals = RankingSignals::default();
        let mut favorites = connection.prepare("SELECT tool_id FROM favorites")?;
        for id in favorites.query_map([], |r| r.get::<_, String>(0))? {
            signals.favorites.insert(id?);
        }
        let mut usage = connection.prepare("SELECT tool_id, uses FROM usage")?;
        for pair in usage.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (id, count) = pair?;
            signals.uses.insert(id, count.max(0) as u64);
        }
        drop(usage);
        drop(favorites);
        signals.frecency = Self::frecency_map(&connection)?;
        let mut picks = connection.prepare("SELECT query, tool_id, count FROM picks")?;
        for row in picks.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })? {
            let (query, tool_id, count) = row?;
            signals.picks.push((query, tool_id, count.max(0) as u64));
        }
        Ok(signals)
    }

    /// Runs and search picks per tool, as [`frecency`].
    fn frecency_map(connection: &Connection) -> Result<HashMap<String, f64>, rusqlite::Error> {
        let mut statement = connection.prepare(
            "SELECT tool_id, SUM(n), MIN(age) FROM ( \
               SELECT tool_id, uses AS n, julianday('now') - julianday(last_used) AS age FROM usage \
               UNION ALL \
               SELECT tool_id, count AS n, julianday('now') - julianday(last_used) AS age FROM picks \
             ) GROUP BY tool_id",
        )?;
        let rows = statement.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<f64>>(2)?,
            ))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (tool_id, times, age) = row?;
            let score = frecency(times.max(0) as u64, age.unwrap_or(f64::MAX).max(0.0));
            if score > 0.0 {
                map.insert(tool_id, score);
            }
        }
        Ok(map)
    }

    /// Tools you use most, most frecent first (the empty Island's "Frequently used").
    pub fn frequent_tools(&self, limit: usize) -> Result<Vec<String>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut scored: Vec<_> = Self::frecency_map(&connection)?.into_iter().collect();
        scored.sort_by(|(a_id, a), (b_id, b)| b.total_cmp(a).then_with(|| a_id.cmp(b_id)));
        Ok(scored.into_iter().take(limit).map(|(id, _)| id).collect())
    }

    /// Remembers that `tool_id` was opened for the (already normalized) search `query`.
    pub fn record_pick(&self, query: &str, tool_id: &str) -> Result<(), rusqlite::Error> {
        if query.is_empty() || tool_id.starts_with("arcade.security.") {
            return Ok(());
        }
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute(
            "INSERT INTO picks (query, tool_id, count, last_used) VALUES (?1, ?2, 1, CURRENT_TIMESTAMP) \
             ON CONFLICT(query, tool_id) DO UPDATE SET count = count + 1, last_used = CURRENT_TIMESTAMP",
            params![query, tool_id],
        )?;
        connection.execute(
            "DELETE FROM picks WHERE rowid NOT IN (SELECT rowid FROM picks ORDER BY last_used DESC, rowid DESC LIMIT ?1)",
            [PICKS_KEPT],
        )?;
        Ok(())
    }

    /// Forgets what search learned: picks and run counts. Favorites, history and aliases stay.
    pub fn clear_learning(&self) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute_batch("DELETE FROM picks; DELETE FROM usage;")
    }

    pub fn set_favorite(&self, tool_id: &str, favorite: bool) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        if favorite {
            connection.execute(
                "INSERT OR IGNORE INTO favorites (tool_id) VALUES (?1)",
                [tool_id],
            )?;
        } else {
            connection.execute("DELETE FROM favorites WHERE tool_id = ?1", [tool_id])?;
        }
        Ok(())
    }

    pub fn record_usage(&self, tool_id: &str, result: &ToolResult) -> Result<(), rusqlite::Error> {
        // Sensitive tools should not create a detailed history trail.
        if tool_id.starts_with("arcade.security.") {
            return Ok(());
        }
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute(
            "INSERT INTO usage (tool_id, uses, last_used) VALUES (?1, 1, CURRENT_TIMESTAMP) \
             ON CONFLICT(tool_id) DO UPDATE SET uses = uses + 1, last_used = CURRENT_TIMESTAMP",
            [tool_id],
        )?;
        let status = match result.status {
            ResultStatus::Success => "success",
            ResultStatus::Error => "error",
        };
        connection.execute(
            "INSERT INTO history (tool_id, status) VALUES (?1, ?2)",
            params![tool_id, status],
        )?;
        Ok(())
    }

    pub fn history_count(&self) -> Result<u64, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.query_row("SELECT COUNT(*) FROM history", [], |r| {
            r.get::<_, i64>(0).map(|count| count.max(0) as u64)
        })
    }

    pub fn recent_history(&self, limit: usize) -> Result<Vec<HistoryEntry>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut statement = connection
            .prepare("SELECT tool_id, status, created_at FROM history ORDER BY id DESC LIMIT ?1")?;
        statement
            .query_map([limit.min(100) as i64], |row| {
                Ok(HistoryEntry {
                    tool_id: row.get(0)?,
                    status: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })?
            .collect()
    }

    pub fn favorites(&self) -> Result<Vec<String>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut statement = connection.prepare("SELECT tool_id FROM favorites ORDER BY tool_id")?;
        statement.query_map([], |row| row.get(0))?.collect()
    }

    pub fn set_alias(&self, alias: &str, tool_id: &str) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute("INSERT INTO custom_aliases (alias, tool_id) VALUES (?1, ?2) ON CONFLICT(alias) DO UPDATE SET tool_id = excluded.tool_id", params![alias.trim().to_lowercase(), tool_id])?;
        Ok(())
    }

    /// Every custom alias, by the tool it opens.
    pub fn aliases_by_tool(&self) -> Result<HashMap<String, Vec<String>>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut statement =
            connection.prepare("SELECT alias, tool_id FROM custom_aliases ORDER BY alias")?;
        let mut aliases: HashMap<String, Vec<String>> = HashMap::new();
        for row in
            statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (alias, tool_id) = row?;
            aliases.entry(tool_id).or_default().push(alias);
        }
        Ok(aliases)
    }

    pub fn resolve_alias(&self, alias: &str) -> Result<Option<String>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection
            .query_row(
                "SELECT tool_id FROM custom_aliases WHERE alias = ?1",
                [alias.trim().to_lowercase()],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn list_pipeline_definitions(&self) -> Result<Vec<(String, u32, String)>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut statement = connection.prepare(
            "SELECT id, version, definition_json FROM pipelines ORDER BY id COLLATE NOCASE",
        )?;
        statement
            .query_map([], |row| {
                Ok((row.get(0)?, row.get::<_, i64>(1)? as u32, row.get(2)?))
            })?
            .collect()
    }

    pub fn pipeline_definition(&self, id: &str) -> Result<Option<(u32, String)>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection
            .query_row(
                "SELECT version, definition_json FROM pipelines WHERE id = ?1",
                [id],
                |row| Ok((row.get::<_, i64>(0)? as u32, row.get(1)?)),
            )
            .optional()
    }

    pub fn save_pipeline_definition(
        &self,
        id: &str,
        version: u32,
        definition_json: &str,
    ) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute(
            "INSERT INTO pipelines (id, version, definition_json) VALUES (?1, ?2, ?3) \
             ON CONFLICT(id) DO UPDATE SET version = excluded.version, definition_json = excluded.definition_json, updated_at = CURRENT_TIMESTAMP",
            params![id, version, definition_json],
        )?;
        Ok(())
    }

    pub fn delete_pipeline_definition(&self, id: &str) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute("DELETE FROM pipelines WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Replace only portable user preferences. History, jobs, aliases,
    /// provider choices and plugin state are outside this transaction.
    pub fn replace_portable_settings(
        &self,
        favorites: &[String],
        pipelines: &[(String, u32, String)],
        settings: &[(String, String)],
    ) -> Result<(), rusqlite::Error> {
        let mut connection = self.connection.lock().expect("storage mutex poisoned");
        let transaction = connection.transaction()?;
        transaction.execute("DELETE FROM favorites", [])?;
        transaction.execute("DELETE FROM pipelines", [])?;
        for tool_id in favorites {
            transaction.execute("INSERT INTO favorites (tool_id) VALUES (?1)", [tool_id])?;
        }
        for (id, version, definition) in pipelines {
            transaction.execute(
                "INSERT INTO pipelines (id, version, definition_json) VALUES (?1, ?2, ?3)",
                params![id, version, definition],
            )?;
        }
        for (key, value) in settings {
            transaction.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
        }
        transaction.commit()
    }

    pub fn record_activity(
        &self,
        kind: &str,
        source: &Path,
        destination: &Path,
    ) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute(
            "INSERT INTO activity (kind, source, destination) VALUES (?1, ?2, ?3)",
            params![
                kind,
                source.to_string_lossy(),
                destination.to_string_lossy()
            ],
        )?;
        connection.execute(
            "DELETE FROM activity WHERE id <= (SELECT MAX(id) FROM activity) - ?1",
            [ACTIVITY_KEPT],
        )?;
        Ok(())
    }

    pub fn activity(&self, limit: usize) -> Result<Vec<ActivityEntry>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut statement = connection.prepare(
            "SELECT id, kind, source, destination, created_at, undone FROM activity ORDER BY id DESC LIMIT ?1",
        )?;
        statement
            .query_map([limit as i64], |row| {
                Ok(ActivityEntry {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    source: row.get(2)?,
                    destination: row.get(3)?,
                    created_at: row.get(4)?,
                    undone: row.get::<_, i64>(5)? != 0,
                })
            })?
            .collect()
    }

    pub fn activity_entry(&self, id: i64) -> Result<Option<ActivityEntry>, rusqlite::Error> {
        Ok(self
            .activity(ACTIVITY_KEPT as usize)?
            .into_iter()
            .find(|entry| entry.id == id))
    }

    pub fn mark_activity_undone(&self, id: i64) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute("UPDATE activity SET undone = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_activity(&self) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute("DELETE FROM activity", [])?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value])?;
        Ok(())
    }

    pub fn create_job(&self, id: &str, tool_id: &str) -> Result<StoredJob, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute(
            "INSERT INTO jobs (id, tool_id, status) VALUES (?1, ?2, 'queued')",
            params![id, tool_id],
        )?;
        read_job(&connection, id)
    }

    pub fn update_job(
        &self,
        id: &str,
        status: &str,
        progress: Option<f64>,
    ) -> Result<StoredJob, rusqlite::Error> {
        const STATUSES: &[&str] = &[
            "queued",
            "running",
            "cancelling",
            "succeeded",
            "failed",
            "cancelled",
            "interrupted",
        ];
        if !STATUSES.contains(&status) {
            return Err(rusqlite::Error::InvalidParameterName(
                "unknown job status".into(),
            ));
        }
        if progress.is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value)) {
            return Err(rusqlite::Error::InvalidParameterName(
                "job progress must be between zero and one".into(),
            ));
        }

        let connection = self.connection.lock().expect("storage mutex poisoned");
        let changed = connection.execute(
            "UPDATE jobs SET status = ?2, progress = ?3, updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
            params![id, status, progress],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        read_job(&connection, id)
    }

    pub fn recent_jobs(&self, limit: usize) -> Result<Vec<StoredJob>, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        let mut statement = connection.prepare(
            "SELECT id, tool_id, status, progress, created_at, updated_at FROM jobs \
             ORDER BY updated_at DESC, created_at DESC, id DESC LIMIT ?1",
        )?;
        statement
            .query_map([limit.min(1000) as i64], job_from_row)?
            .collect()
    }

    /// Mark active records as interrupted after a process restart. No request
    /// data is needed to explain that the work did not complete.
    pub fn recover_interrupted_jobs(&self) -> Result<usize, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute(
            "UPDATE jobs SET status = 'interrupted', updated_at = CURRENT_TIMESTAMP \
             WHERE status IN ('queued', 'running', 'cancelling')",
            [],
        )
    }

    /// Keep a bounded history of terminal job metadata while never pruning
    /// queued or running jobs.
    pub fn prune_terminal_jobs(&self, retain: usize) -> Result<usize, rusqlite::Error> {
        let connection = self.connection.lock().expect("storage mutex poisoned");
        connection.execute(
            "DELETE FROM jobs WHERE id IN (\
               SELECT id FROM jobs WHERE status IN ('succeeded', 'failed', 'cancelled', 'interrupted') \
               ORDER BY updated_at DESC, created_at DESC, id DESC LIMIT -1 OFFSET ?1\
             )",
            [retain.min(1000) as i64],
        )
    }
}

fn read_job(connection: &Connection, id: &str) -> Result<StoredJob, rusqlite::Error> {
    connection.query_row(
        "SELECT id, tool_id, status, progress, created_at, updated_at FROM jobs WHERE id = ?1",
        [id],
        job_from_row,
    )
}

fn job_from_row(row: &rusqlite::Row<'_>) -> Result<StoredJob, rusqlite::Error> {
    Ok(StoredJob {
        id: row.get(0)?,
        tool_id: row.get(1)?,
        status: row.get(2)?,
        progress: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backdate(db: &Storage, table: &str, tool_id: &str, days: u32) {
        let connection = db.connection.lock().unwrap();
        connection
            .execute(
                &format!(
                    "UPDATE {table} SET last_used = datetime('now', '-{days} days') WHERE tool_id = ?1"
                ),
                [tool_id],
            )
            .unwrap();
    }

    fn ran(db: &Storage, tool_id: &str, times: usize) {
        for _ in 0..times {
            let result = ToolResult {
                tool_id: tool_id.into(),
                status: ResultStatus::Success,
                outputs: vec![],
                message: None,
                warnings: vec![],
                metadata: Default::default(),
            };
            db.record_usage(tool_id, &result).unwrap();
        }
    }

    #[test]
    fn frecency_weighs_recent_use_over_old_use() {
        assert!(frecency(10, 1.0) > frecency(30, 200.0));
        assert!(frecency(3, 2.0) > frecency(3, 20.0));
        assert_eq!(frecency(0, 0.0), 0.0);
        // A runaway counter can't drown everything else.
        assert_eq!(frecency(10_000, 0.0), frecency(100, 0.0));
    }

    #[test]
    fn frequent_tools_rank_recent_runs_and_picks_first() {
        let db = Storage::in_memory().unwrap();
        ran(&db, "arcade.old", 30);
        backdate(&db, "usage", "arcade.old", 200);
        ran(&db, "arcade.new", 5);
        db.record_pick("co", "arcade.picked").unwrap();
        assert_eq!(
            db.frequent_tools(10).unwrap(),
            ["arcade.new", "arcade.old", "arcade.picked"]
        );
        // Picks and runs of the same tool add up.
        for _ in 0..10 {
            db.record_pick("col", "arcade.picked").unwrap();
        }
        assert_eq!(db.frequent_tools(1).unwrap(), ["arcade.picked"]);
        let signals = db.ranking_signals().unwrap();
        assert_eq!(signals.picks.len(), 2);
        assert!(signals.frecency["arcade.picked"] > signals.frecency["arcade.new"]);
    }

    #[test]
    fn picks_skip_sensitive_tools_and_empty_queries_and_stay_bounded() {
        let db = Storage::in_memory().unwrap();
        db.record_pick("", "arcade.text.case").unwrap();
        db.record_pick("pass", "arcade.security.password").unwrap();
        assert!(db.ranking_signals().unwrap().picks.is_empty());
        for index in 0..(PICKS_KEPT + 20) {
            db.record_pick(&format!("q{index}"), "arcade.text.case")
                .unwrap();
        }
        let picks = db.ranking_signals().unwrap().picks;
        assert_eq!(picks.len() as i64, PICKS_KEPT);
        assert!(picks.iter().any(|(query, _, _)| query == "q519"));
    }

    #[test]
    fn clearing_learning_keeps_favorites_and_history() {
        let db = Storage::in_memory().unwrap();
        db.set_favorite("arcade.text.case", true).unwrap();
        ran(&db, "arcade.text.case", 2);
        db.record_pick("case", "arcade.text.case").unwrap();
        db.clear_learning().unwrap();
        let signals = db.ranking_signals().unwrap();
        assert!(signals.picks.is_empty() && signals.uses.is_empty() && signals.frecency.is_empty());
        assert!(signals.favorites.contains("arcade.text.case"));
        assert_eq!(db.history_count().unwrap(), 2);
        assert!(db.frequent_tools(5).unwrap().is_empty());
    }
    #[test]
    fn migration_and_favorites_survive_queries() {
        let db = Storage::in_memory().unwrap();
        db.set_favorite("arcade.text.case", true).unwrap();
        assert!(
            db.ranking_signals()
                .unwrap()
                .favorites
                .contains("arcade.text.case")
        );
        db.set_favorite("arcade.text.case", false).unwrap();
        assert!(
            !db.ranking_signals()
                .unwrap()
                .favorites
                .contains("arcade.text.case")
        );
    }

    /// The two migrations Box 0.1.0 through 0.4.3 shipped, copied here so this fixture never moves when
    /// later migrations are added to `MIGRATIONS`.
    const V0_4_3_MIGRATIONS: [&str; 2] = [
        "CREATE TABLE IF NOT EXISTS favorites (tool_id TEXT PRIMARY KEY);\
     CREATE TABLE IF NOT EXISTS usage (tool_id TEXT PRIMARY KEY, uses INTEGER NOT NULL DEFAULT 0, last_used TEXT NOT NULL);\
     CREATE TABLE IF NOT EXISTS history (id INTEGER PRIMARY KEY, tool_id TEXT NOT NULL, status TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);\
     CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);\
     CREATE TABLE IF NOT EXISTS custom_aliases (alias TEXT PRIMARY KEY, tool_id TEXT NOT NULL);\
     CREATE TABLE IF NOT EXISTS pipelines (id TEXT PRIMARY KEY, version INTEGER NOT NULL, definition_json TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);\
     CREATE TABLE IF NOT EXISTS jobs (id TEXT PRIMARY KEY, tool_id TEXT NOT NULL, status TEXT NOT NULL, progress REAL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);\
     CREATE TABLE IF NOT EXISTS provider_choices (capability TEXT PRIMARY KEY, executable_path TEXT NOT NULL);",
        "CREATE INDEX IF NOT EXISTS jobs_updated_at_idx ON jobs(updated_at DESC, created_at DESC);",
    ];

    #[test]
    fn a_v0_4_3_database_opens_with_its_data_intact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("arcade.sqlite3");
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "PRAGMA journal_mode = WAL; CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY);",
                )
                .unwrap();
            for (index, migration) in V0_4_3_MIGRATIONS.iter().enumerate() {
                connection.execute_batch(migration).unwrap();
                connection
                    .execute(
                        "INSERT INTO schema_migrations (version) VALUES (?1)",
                        [index as i64 + 1],
                    )
                    .unwrap();
            }
            connection
                .execute_batch(
                    "INSERT INTO favorites (tool_id) VALUES ('arcade.text.case');\
                     INSERT INTO history (tool_id, status) VALUES ('arcade.text.case', 'success');\
                     INSERT INTO settings (key, value) VALUES ('theme', 'dark');",
                )
                .unwrap();
        }
        let db = Storage::open(&path).unwrap();
        assert_eq!(db.favorites().unwrap(), ["arcade.text.case"]);
        assert_eq!(db.history_count().unwrap(), 1);
        let entry = &db.recent_history(10).unwrap()[0];
        assert_eq!(
            (entry.tool_id.as_str(), entry.status.as_str()),
            ("arcade.text.case", "success")
        );
        assert_eq!(db.setting("theme").unwrap().as_deref(), Some("dark"));
    }

    #[test]
    fn a_database_from_a_newer_box_opens_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("arcade.sqlite3");
        drop(Storage::open(&path).unwrap());
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "INSERT INTO schema_migrations (version) VALUES (99);\
                     CREATE TABLE future_things (id INTEGER PRIMARY KEY, note TEXT NOT NULL);\
                     INSERT INTO future_things (id, note) VALUES (1, 'from a newer Box');",
                )
                .unwrap();
        }
        let db = Storage::open(&path).unwrap();
        db.set_favorite("arcade.text.case", true).unwrap();
        drop(db);
        let connection = Connection::open(&path).unwrap();
        let versions: Vec<i64> = connection
            .prepare("SELECT version FROM schema_migrations ORDER BY version")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        // Every migration this Box knows, then the newer Box's own, untouched.
        let expected: Vec<i64> = (1..=MIGRATIONS.len() as i64).chain([99]).collect();
        assert_eq!(versions, expected);
        let note: String = connection
            .query_row("SELECT note FROM future_things WHERE id = 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(note, "from a newer Box");
    }

    #[test]
    fn portable_import_replaces_allowlisted_data_without_touching_history() {
        let db = Storage::in_memory().unwrap();
        db.set_favorite("arcade.text.old", true).unwrap();
        db.set_setting("theme", "dark").unwrap();
        db.record_usage(
            "arcade.text.old",
            &ToolResult {
                tool_id: "arcade.text.old".into(),
                status: ResultStatus::Success,
                outputs: vec![],
                message: None,
                warnings: vec![],
                metadata: Default::default(),
            },
        )
        .unwrap();

        db.replace_portable_settings(
            &["arcade.text.new".into()],
            &[("sample".into(), 1, "{}".into())],
            &[("theme".into(), "light".into())],
        )
        .unwrap();

        assert_eq!(db.favorites().unwrap(), ["arcade.text.new"]);
        assert_eq!(db.list_pipeline_definitions().unwrap()[0].0, "sample");
        assert_eq!(db.setting("theme").unwrap().as_deref(), Some("light"));
        assert_eq!(db.history_count().unwrap(), 1);
    }

    #[test]
    fn job_storage_keeps_only_safe_metadata_and_validates_progress() {
        let db = Storage::in_memory().unwrap();
        let created = db.create_job("job-1", "arcade.video.compress").unwrap();
        assert_eq!(created.status, "queued");
        assert_eq!(created.progress, None);

        let updated = db.update_job("job-1", "running", Some(0.42)).unwrap();
        assert_eq!(updated.progress, Some(0.42));
        assert_eq!(updated.status, "running");
        assert!(db.update_job("job-1", "running", Some(f64::NAN)).is_err());
        assert!(db.update_job("job-1", "secret-content", None).is_err());

        let rows = db.recent_jobs(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tool_id, "arcade.video.compress");
        // The persisted row type has no request, path, output, or message field.
        let json = serde_json::to_value(&rows[0]).unwrap();
        assert!(json.get("request").is_none());
        assert!(json.get("result").is_none());
        assert!(json.get("message").is_none());
    }

    #[test]
    fn recovery_marks_only_active_jobs_interrupted() {
        let db = Storage::in_memory().unwrap();
        db.create_job("queued", "arcade.video.compress").unwrap();
        db.create_job("running", "arcade.image.resize").unwrap();
        db.update_job("running", "running", Some(0.5)).unwrap();
        db.create_job("done", "arcade.text.case").unwrap();
        db.update_job("done", "succeeded", Some(1.0)).unwrap();

        assert_eq!(db.recover_interrupted_jobs().unwrap(), 2);
        let jobs = db.recent_jobs(10).unwrap();
        let statuses: HashMap<_, _> = jobs.into_iter().map(|job| (job.id, job.status)).collect();
        assert_eq!(
            statuses.get("queued").map(String::as_str),
            Some("interrupted")
        );
        assert_eq!(
            statuses.get("running").map(String::as_str),
            Some("interrupted")
        );
        assert_eq!(statuses.get("done").map(String::as_str), Some("succeeded"));
    }

    #[test]
    fn pruning_retains_active_jobs_and_latest_terminal_metadata() {
        let db = Storage::in_memory().unwrap();
        db.create_job("active", "arcade.video.compress").unwrap();
        for id in ["done-a", "done-b", "done-c"] {
            db.create_job(id, "arcade.text.case").unwrap();
            db.update_job(id, "succeeded", Some(1.0)).unwrap();
        }
        db.prune_terminal_jobs(1).unwrap();
        let jobs = db.recent_jobs(10).unwrap();
        assert_eq!(
            jobs.iter().filter(|job| job.status == "succeeded").count(),
            1
        );
        assert!(jobs.iter().any(|job| job.id == "active"));
    }
}
