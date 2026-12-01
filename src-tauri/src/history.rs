use anyhow::{ensure, Context, Result};

use rusqlite::Connection;
use rusqlite_migration::{Migrations, M};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const STATUS_SUCCESS: &str = "success";
pub const STATUS_FAILED: &str = "failed";

static MIGRATIONS: &[M] = &[
    M::up(
        "CREATE TABLE IF NOT EXISTS transcriptions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            text TEXT NOT NULL,
            model TEXT NOT NULL,
            timestamp INTEGER NOT NULL,
            duration_ms INTEGER
        );",
    ),
    M::up("ALTER TABLE transcriptions ADD COLUMN audio_path TEXT;"),
    M::up("ALTER TABLE transcriptions ADD COLUMN status TEXT NOT NULL DEFAULT 'success';"),
    M::up("ALTER TABLE transcriptions ADD COLUMN error_message TEXT;"),
    M::up("ALTER TABLE transcriptions ADD COLUMN provider TEXT NOT NULL DEFAULT 'Unknown';"),
    M::up("ALTER TABLE transcriptions ADD COLUMN api_base_url TEXT NOT NULL DEFAULT '';"),
    M::up("ALTER TABLE transcriptions ADD COLUMN language TEXT NOT NULL DEFAULT 'auto';"),
    M::up("ALTER TABLE transcriptions ADD COLUMN retry_of INTEGER;"),
    M::up("CREATE INDEX IF NOT EXISTS idx_transcriptions_timestamp ON transcriptions(timestamp DESC);"),
    M::up("CREATE INDEX IF NOT EXISTS idx_transcriptions_status ON transcriptions(status);"),
    M::up("ALTER TABLE transcriptions ADD COLUMN asr_duration_sec REAL;"),
    M::up("ALTER TABLE transcriptions ADD COLUMN polish_tokens INTEGER;"),
    M::up("ALTER TABLE transcriptions ADD COLUMN estimated_cost REAL;"),
    M::up(
        "CREATE VIRTUAL TABLE IF NOT EXISTS transcriptions_fts USING fts5(
            text, model, provider, language,
            content='transcriptions', content_rowid='id'
        );",
    ),
    M::up(
        "CREATE TRIGGER IF NOT EXISTS transcriptions_ai AFTER INSERT ON transcriptions BEGIN
            INSERT INTO transcriptions_fts(rowid, text, model, provider, language)
            VALUES (new.id, new.text, new.model, new.provider, new.language);
        END;",
    ),
    M::up(
        "CREATE TRIGGER IF NOT EXISTS transcriptions_ad AFTER DELETE ON transcriptions BEGIN
            INSERT INTO transcriptions_fts(transcriptions_fts, rowid, text, model, provider, language)
            VALUES('delete', old.id, old.text, old.model, old.provider, old.language);
        END;",
    ),
    M::up(
        "CREATE TRIGGER IF NOT EXISTS transcriptions_au AFTER UPDATE ON transcriptions BEGIN
            INSERT INTO transcriptions_fts(transcriptions_fts, rowid, text, model, provider, language)
            VALUES('delete', old.id, old.text, old.model, old.provider, old.language);
            INSERT INTO transcriptions_fts(rowid, text, model, provider, language)
            VALUES (new.id, new.text, new.model, new.provider, new.language);
        END;",
    ),
    M::up("ALTER TABLE transcriptions ADD COLUMN polished_text TEXT;"),
    // Tags system
    M::up(
        "CREATE TABLE IF NOT EXISTS tags (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            entry_id INTEGER NOT NULL,
            tag TEXT NOT NULL,
            created_at INTEGER NOT NULL DEFAULT (strftime('%s','now')),
            FOREIGN KEY (entry_id) REFERENCES transcriptions(id) ON DELETE CASCADE,
            UNIQUE(entry_id, tag)
        );",
    ),
    M::up("CREATE INDEX IF NOT EXISTS idx_tags_entry_id ON tags(entry_id);"),
    M::up("CREATE INDEX IF NOT EXISTS idx_tags_tag ON tags(tag);"),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub text: String,
    pub model: String,
    pub timestamp: i64,
    pub duration_ms: Option<i64>,
    pub audio_path: Option<String>,
    pub status: String,
    pub error_message: Option<String>,
    pub provider: String,
    pub api_base_url: String,
    pub language: String,
    pub retry_of: Option<i64>,
    pub asr_duration_sec: Option<f64>,
    pub polish_tokens: Option<i64>,
    pub estimated_cost: Option<f64>,
    pub polished_text: Option<String>,
}

#[derive(Debug, Default)]
pub struct HistoryUsage {
    pub asr_duration_sec: Option<f64>,
    pub polish_tokens: Option<i64>,
    pub estimated_cost: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStats {
    pub total: i64,
    pub success: i64,
    pub failed: i64,
    pub audio_saved: i64,
    pub total_cost: f64,
    pub total_tokens: i64,
    pub today_count: i64,
}

#[derive(Debug, Default, Serialize)]
pub struct UsageStatistics {
    pub total: i64,
    pub success: i64,
    pub failed: i64,
    pub duration_ms: i64,
    pub audio_saved: i64,
    pub local_completed: i64,
    pub cloud_completed: i64,
    pub unknown_completed: i64,
    pub estimated_cost_usd: Option<f64>,
    pub polish_tokens: Option<i64>,
    pub daily: Vec<i64>,
}

#[derive(Debug, PartialEq, Eq)]
enum RecognitionSource {
    LocalWhisper,
    Cloud,
    Unknown,
}

fn recognition_source(provider: &str, api_base_url: &str) -> RecognitionSource {
    let provider = provider.trim().to_ascii_lowercase();
    if provider == "local whisper" {
        return RecognitionSource::LocalWhisper;
    }
    let api_base_url = api_base_url.trim();
    if api_base_url.is_empty() {
        return match provider.as_str() {
            "openai" | "groq" | "fireworks" | "deepgram" | "google cloud" | "mimo" | "deepseek" => {
                RecognitionSource::Cloud
            }
            _ => RecognitionSource::Unknown,
        };
    }

    let Ok(url) = reqwest::Url::parse(api_base_url) else {
        return RecognitionSource::Unknown;
    };
    let Some(host) = url.host_str().filter(|_| matches!(url.scheme(), "https" | "http")) else {
        return RecognitionSource::Unknown;
    };
    let host = host.trim_end_matches('.');
    // An HTTP endpoint on this computer or its local network does not identify the final engine.
    let remote = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => match ip.to_canonical() {
            IpAddr::V4(ip) => !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()),
            IpAddr::V6(ip) => {
                !(ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_unspecified())
            }
        },
        Err(_) => {
            host.contains('.')
                && ![".localhost", ".local", ".localdomain", ".internal"]
                    .iter()
                    .any(|suffix| host.ends_with(suffix))
        }
    };
    if remote {
        RecognitionSource::Cloud
    } else {
        RecognitionSource::Unknown
    }
}

fn has_historical_zero_cost_basis(api_base_url: &str, asr_duration_sec: Option<f64>) -> bool {
    // Older records also used zero for unknown rates. Only retain a zero with a supported rate and measured duration.
    asr_duration_sec
        .filter(|seconds| *seconds > 0.0)
        .and_then(|seconds| crate::cost::estimate_asr_cost(api_base_url, "", seconds))
        .is_some()
}

#[derive(Debug, Clone)]
pub struct NewHistoryEntry {
    pub text: String,
    pub model: String,
    pub duration_ms: Option<i64>,
    pub audio_path: Option<String>,
    pub status: String,
    pub error_message: Option<String>,
    pub provider: String,
    pub api_base_url: String,
    pub language: String,
    pub retry_of: Option<i64>,
    pub asr_duration_sec: Option<f64>,
    pub polish_tokens: Option<i64>,
    pub estimated_cost: Option<f64>,
    pub polished_text: Option<String>,
    /// Recording start timestamp (Unix epoch seconds). If 0, uses current time.
    pub recorded_at: i64,
}

pub struct HistoryManager {
    conn: Mutex<Connection>,
    data_dir: PathBuf,
}

#[tauri::command]
pub fn query_history_page(
    history: tauri::State<'_, Arc<HistoryManager>>,
    query: String,
    status: Option<String>,
    tag: Option<String>,
    limit: i64,
    offset: i64,
) -> Result<Vec<HistoryEntry>, String> {
    history
        .query_entries_page(&query, status.as_deref(), tag.as_deref(), limit, offset)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_usage_statistics(
    history: tauri::State<'_, Arc<HistoryManager>>,
    start_sec: i64,
    end_sec: i64,
    bucket_starts: Vec<i64>,
) -> Result<UsageStatistics, String> {
    history
        .usage_statistics(start_sec, end_sec, &bucket_starts)
        .map_err(|error| error.to_string())
}

impl HistoryManager {
    pub fn new() -> Result<Self> {
        Self::open(crate::data_dir())
    }

    fn open(data_dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(data_dir.join("audio")).context("Could not create Whisp history directories")?;

        let db_path = data_dir.join("history.db");
        let mut conn = Connection::open(&db_path)
            .with_context(|| format!("Could not open Whisp history database at {}", db_path.display()))?;
        let integrity_ok: String = conn
            .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))
            .context("Could not check Whisp history database integrity")?;
        ensure!(
            integrity_ok == "ok",
            "Whisp history database failed its integrity check: {integrity_ok}"
        );

        // Enable WAL mode for better crash resistance.
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")
            .context("Could not configure Whisp history database journal")?;

        Migrations::new(MIGRATIONS.to_vec())
            .to_latest(&mut conn)
            .context("Could not migrate Whisp history database")?;

        Ok(Self {
            conn: Mutex::new(conn),
            data_dir,
        })
    }

    pub fn audio_dir(&self) -> PathBuf {
        self.data_dir.join("audio")
    }

    fn managed_audio_dir(&self) -> Option<PathBuf> {
        let path = self.audio_dir();
        if !std::fs::symlink_metadata(&path).ok()?.is_dir() {
            return None;
        }
        path.canonicalize().ok()
    }

    fn managed_wav_path(audio_dir: &Path, path: &str) -> Option<PathBuf> {
        let path = Path::new(path);
        if !path.extension()?.to_str()?.eq_ignore_ascii_case("wav") || !std::fs::symlink_metadata(path).ok()?.is_file()
        {
            return None;
        }
        let canonical = path.canonicalize().ok()?;
        (canonical.parent() == Some(audio_dir)).then_some(canonical)
    }

    pub fn add_entry(&self, entry: &NewHistoryEntry) -> Result<HistoryEntry> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let timestamp = if entry.recorded_at > 0 {
            entry.recorded_at
        } else {
            chrono::Utc::now().timestamp()
        };
        conn.execute(
            "INSERT INTO transcriptions (
                text,
                model,
                timestamp,
                duration_ms,
                audio_path,
                status,
                error_message,
                provider,
                api_base_url,
                language,
                retry_of,
                asr_duration_sec,
                polish_tokens,
                estimated_cost,
                polished_text
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            rusqlite::params![
                entry.text,
                entry.model,
                timestamp,
                entry.duration_ms,
                entry.audio_path,
                entry.status,
                entry.error_message,
                entry.provider,
                entry.api_base_url,
                entry.language,
                entry.retry_of,
                entry.asr_duration_sec,
                entry.polish_tokens,
                entry.estimated_cost,
                entry.polished_text,
            ],
        )?;
        let id = conn.last_insert_rowid();
        Ok(HistoryEntry {
            id,
            text: entry.text.clone(),
            model: entry.model.clone(),
            timestamp,
            duration_ms: entry.duration_ms,
            audio_path: entry.audio_path.clone(),
            status: entry.status.clone(),
            error_message: entry.error_message.clone(),
            provider: entry.provider.clone(),
            api_base_url: entry.api_base_url.clone(),
            language: entry.language.clone(),
            retry_of: entry.retry_of,
            asr_duration_sec: entry.asr_duration_sec,
            polish_tokens: entry.polish_tokens,
            estimated_cost: entry.estimated_cost,
            polished_text: entry.polished_text.clone(),
        })
    }

    pub fn get_entry_by_id(&self, id: i64) -> Result<Option<HistoryEntry>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT
                id,
                text,
                model,
                timestamp,
                duration_ms,
                audio_path,
                status,
                error_message,
                provider,
                api_base_url,
                language,
                retry_of,
                asr_duration_sec,
                polish_tokens,
                estimated_cost,
                polished_text
             FROM transcriptions
             WHERE id = ?1",
        )?;
        let entry = stmt.query_row([id], row_to_history_entry).ok();
        Ok(entry)
    }

    pub fn update_entry(
        &self,
        id: i64,
        text: &str,
        model: &str,
        status: &str,
        error_message: Option<&str>,
        provider: &str,
        api_base_url: &str,
        language: &str,
        polished_text: Option<&str>,
        usage: Option<HistoryUsage>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let replace_usage = usage.is_some();
        let usage = usage.unwrap_or_default();
        conn.execute(
            "UPDATE transcriptions
             SET text = ?1,
                 model = ?2,
                 status = ?3,
                 error_message = ?4,
                 provider = ?5,
                 api_base_url = ?6,
                 language = ?7,
                 polished_text = ?8,
                 asr_duration_sec = CASE WHEN ?9 THEN ?10 ELSE asr_duration_sec END,
                 polish_tokens = CASE WHEN ?9 THEN ?11 ELSE polish_tokens END,
                 estimated_cost = CASE WHEN ?9 THEN ?12 ELSE estimated_cost END
             WHERE id = ?13",
            rusqlite::params![
                text,
                model,
                status,
                error_message,
                provider,
                api_base_url,
                language,
                polished_text,
                replace_usage,
                usage.asr_duration_sec,
                usage.polish_tokens,
                usage.estimated_cost,
                id
            ],
        )?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn update_usage(
        &self,
        id: i64,
        asr_duration_sec: Option<f64>,
        polish_tokens: Option<i64>,
        estimated_cost: Option<f64>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "UPDATE transcriptions
             SET asr_duration_sec = ?1,
                 polish_tokens = ?2,
                 estimated_cost = ?3
             WHERE id = ?4",
            rusqlite::params![asr_duration_sec, polish_tokens, estimated_cost, id],
        )?;
        Ok(())
    }

    pub fn get_entries(&self) -> Result<Vec<HistoryEntry>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT
                id,
                text,
                model,
                timestamp,
                duration_ms,
                audio_path,
                status,
                error_message,
                provider,
                api_base_url,
                language,
                retry_of,
                asr_duration_sec,
                polish_tokens,
                estimated_cost,
                polished_text
             FROM transcriptions
             ORDER BY timestamp DESC",
        )?;
        let entries = stmt
            .query_map([], row_to_history_entry)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    pub fn get_entries_page(&self, limit: i64, offset: i64) -> Result<Vec<HistoryEntry>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT
                id,
                text,
                model,
                timestamp,
                duration_ms,
                audio_path,
                status,
                error_message,
                provider,
                api_base_url,
                language,
                retry_of,
                asr_duration_sec,
                polish_tokens,
                estimated_cost,
                polished_text
             FROM transcriptions
             ORDER BY timestamp DESC
             LIMIT ?1 OFFSET ?2",
        )?;
        let entries = stmt
            .query_map(rusqlite::params![limit, offset], row_to_history_entry)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    /// Apply literal text and metadata filters before paging, including CJK
    /// substrings that the word-prefix FTS query cannot match.
    pub fn query_entries_page(
        &self,
        query: &str,
        status: Option<&str>,
        tag: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<HistoryEntry>> {
        let query = query.trim().to_ascii_lowercase();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT
                t.id, t.text, t.model, t.timestamp, t.duration_ms, t.audio_path,
                t.status, t.error_message, t.provider, t.api_base_url, t.language,
                t.retry_of, t.asr_duration_sec, t.polish_tokens, t.estimated_cost, t.polished_text
             FROM transcriptions t
             WHERE (?1 = ''
                OR instr(lower(t.text), ?1) > 0
                OR instr(lower(t.polished_text), ?1) > 0
                OR instr(lower(t.error_message), ?1) > 0
                OR instr(lower(t.model), ?1) > 0
                OR instr(lower(t.provider), ?1) > 0
                OR instr(lower(t.language), ?1) > 0
                OR EXISTS (SELECT 1 FROM tags tg WHERE tg.entry_id = t.id AND instr(tg.tag, ?1) > 0))
               AND (?2 IS NULL OR t.status = ?2)
               AND (?3 IS NULL OR EXISTS (SELECT 1 FROM tags tg WHERE tg.entry_id = t.id AND tg.tag = ?3))
             ORDER BY t.timestamp DESC, t.id DESC
             LIMIT ?4 OFFSET ?5",
        )?;
        let entries = stmt
            .query_map(
                rusqlite::params![query, status, tag, limit.clamp(1, 101), offset.max(0)],
                row_to_history_entry,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    pub fn get_stats(&self, start_of_day: i64) -> Result<HistoryStats> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let stats = conn.query_row(
            "SELECT
                COUNT(*),
                COALESCE(SUM(CASE WHEN status = 'success' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN audio_path IS NOT NULL AND audio_path != '' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(estimated_cost), 0),
                COALESCE(SUM(polish_tokens), 0),
                COALESCE(SUM(CASE WHEN timestamp >= ?1 THEN 1 ELSE 0 END), 0)
             FROM transcriptions",
            [start_of_day],
            |row| {
                Ok(HistoryStats {
                    total: row.get(0)?,
                    success: row.get(1)?,
                    failed: row.get(2)?,
                    audio_saved: row.get(3)?,
                    total_cost: row.get(4)?,
                    total_tokens: row.get(5)?,
                    today_count: row.get(6)?,
                })
            },
        )?;
        Ok(stats)
    }

    fn usage_statistics(&self, start_sec: i64, end_sec: i64, bucket_starts: &[i64]) -> Result<UsageStatistics> {
        ensure!(start_sec < end_sec, "Invalid statistics date range");
        ensure!(
            bucket_starts.len() <= 366
                && bucket_starts.first() == Some(&start_sec)
                && bucket_starts.last().is_some_and(|last| *last < end_sec)
                && bucket_starts.windows(2).all(|pair| pair[0] < pair[1]),
            "Invalid statistics time buckets"
        );

        let mut stats = UsageStatistics {
            daily: vec![0; bucket_starts.len()],
            ..UsageStatistics::default()
        };
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut statement = conn.prepare(
            "SELECT timestamp, status, provider, api_base_url, duration_ms,
                (audio_path IS NOT NULL AND trim(audio_path) != ''), estimated_cost,
                polish_tokens, asr_duration_sec
             FROM transcriptions WHERE timestamp >= ?1 AND timestamp < ?2",
        )?;
        let mut rows = statement.query([start_sec, end_sec])?;
        while let Some(row) = rows.next()? {
            let timestamp: i64 = row.get(0)?;
            let status: String = row.get(1)?;
            let provider: String = row.get(2)?;
            let api_base_url: String = row.get(3)?;
            let duration: Option<i64> = row.get(4)?;
            let has_audio: bool = row.get(5)?;
            let estimated_cost: Option<f64> = row.get(6)?;
            let polish_tokens: Option<i64> = row.get(7)?;
            let asr_duration_sec: Option<f64> = row.get(8)?;

            stats.total += 1;
            stats.daily[bucket_starts.partition_point(|start| *start <= timestamp) - 1] += 1;
            stats.duration_ms = stats.duration_ms.saturating_add(duration.unwrap_or_default().max(0));
            stats.audio_saved += i64::from(has_audio);

            let source = recognition_source(&provider, &api_base_url);
            if status == STATUS_SUCCESS {
                stats.success += 1;
                match source {
                    RecognitionSource::LocalWhisper => stats.local_completed += 1,
                    RecognitionSource::Cloud => stats.cloud_completed += 1,
                    RecognitionSource::Unknown => stats.unknown_completed += 1,
                }
            } else if status == STATUS_FAILED {
                stats.failed += 1;
            }

            if source != RecognitionSource::LocalWhisper {
                if let Some(cost) = estimated_cost.filter(|cost| {
                    cost.is_finite()
                        && (*cost > 0.0
                            || (*cost == 0.0
                                && source == RecognitionSource::Cloud
                                && has_historical_zero_cost_basis(&api_base_url, asr_duration_sec)))
                }) {
                    *stats.estimated_cost_usd.get_or_insert(0.0) += cost;
                }
                if let Some(tokens) = polish_tokens.filter(|tokens| *tokens > 0) {
                    stats.polish_tokens = Some(stats.polish_tokens.unwrap_or_default().saturating_add(tokens));
                }
            }
        }
        stats.estimated_cost_usd = stats.estimated_cost_usd.filter(|cost| cost.is_finite());
        Ok(stats)
    }

    pub fn delete_entry(&self, id: i64) -> Result<()> {
        self.delete_entries(&[id])
    }

    pub fn delete_entries(&self, ids: &[i64]) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let placeholders: String = ids
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let query = format!("SELECT audio_path FROM transcriptions WHERE id IN ({})", placeholders);
        let mut stmt = conn.prepare(&query)?;
        let paths: Vec<String> = stmt
            .query_map(rusqlite::params_from_iter(ids.iter()), |row| {
                row.get::<_, Option<String>>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        drop(stmt);
        let del_query = format!("DELETE FROM transcriptions WHERE id IN ({})", placeholders);
        conn.execute(&del_query, rusqlite::params_from_iter(ids.iter()))?;
        if let Some(audio_dir) = self.managed_audio_dir() {
            for path in paths {
                let Some(managed_path) = Self::managed_wav_path(&audio_dir, &path) else {
                    continue;
                };
                let still_referenced: bool = conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM transcriptions WHERE audio_path = ?1)",
                        [&path],
                        |row| row.get(0),
                    )
                    .unwrap_or(true);
                if !still_referenced {
                    let _ = std::fs::remove_file(managed_path);
                }
            }
        }
        Ok(())
    }

    pub fn cleanup_old_audio(&self, keep: usize) -> Result<()> {
        let Some(audio_dir) = self.managed_audio_dir() else {
            return Ok(());
        };
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let paths = {
            let mut stmt = conn.prepare(
                "SELECT audio_path FROM transcriptions
                 WHERE audio_path IS NOT NULL
                 GROUP BY audio_path
                 ORDER BY MAX(timestamp) DESC, MAX(id) DESC",
            )?;
            let paths = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            paths
        };

        let managed_paths = paths
            .into_iter()
            .filter_map(|path| Self::managed_wav_path(&audio_dir, &path).map(|managed| (path, managed)));
        for (path, managed) in managed_paths.skip(keep) {
            if std::fs::remove_file(managed).is_ok() {
                conn.execute(
                    "UPDATE transcriptions SET audio_path = NULL WHERE audio_path = ?1",
                    [&path],
                )?;
            }
        }
        Ok(())
    }

    pub fn clear_all(&self) -> Result<()> {
        let audio_dir = self.audio_dir();
        if audio_dir.exists() {
            let _ = std::fs::remove_dir_all(&audio_dir);
            let _ = std::fs::create_dir_all(&audio_dir);
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());

        // Try DELETE first; if DB is corrupted, drop and recreate tables
        match conn.execute("DELETE FROM transcriptions", []) {
            Ok(_) => Ok(()),
            Err(e) => {
                log::warn!("DELETE failed ({}), attempting DROP+recreate...", e);
                // Drop everything in correct order (triggers depend on FTS table)
                conn.execute_batch(
                    "DROP TRIGGER IF EXISTS transcriptions_ai;
                     DROP TRIGGER IF EXISTS transcriptions_ad;
                     DROP TRIGGER IF EXISTS transcriptions_au;
                     DROP TABLE IF EXISTS transcriptions_fts;
                     DROP TABLE IF EXISTS transcriptions;",
                )?;
                // Recreate the base table with all columns
                conn.execute_batch(
                    "CREATE TABLE IF NOT EXISTS transcriptions (
                        id INTEGER PRIMARY KEY AUTOINCREMENT,
                        text TEXT NOT NULL,
                        model TEXT NOT NULL,
                        timestamp INTEGER NOT NULL,
                        duration_ms INTEGER,
                        audio_path TEXT,
                        status TEXT NOT NULL DEFAULT 'success',
                        error_message TEXT,
                        provider TEXT NOT NULL DEFAULT 'Unknown',
                        api_base_url TEXT NOT NULL DEFAULT '',
                        language TEXT NOT NULL DEFAULT 'auto',
                        retry_of INTEGER,
                        asr_duration_sec REAL,
                        polish_tokens INTEGER,
                        estimated_cost REAL,
                        polished_text TEXT
                    );
                    CREATE INDEX IF NOT EXISTS idx_transcriptions_timestamp ON transcriptions(timestamp DESC);
                    CREATE INDEX IF NOT EXISTS idx_transcriptions_status ON transcriptions(status);
                    CREATE VIRTUAL TABLE IF NOT EXISTS transcriptions_fts USING fts5(
                        text, model, provider, language,
                        content='transcriptions', content_rowid='id'
                    );
                    CREATE TRIGGER IF NOT EXISTS transcriptions_ai AFTER INSERT ON transcriptions BEGIN
                        INSERT INTO transcriptions_fts(rowid, text, model, provider, language)
                        VALUES (new.id, new.text, new.model, new.provider, new.language);
                    END;
                    CREATE TRIGGER IF NOT EXISTS transcriptions_ad AFTER DELETE ON transcriptions BEGIN
                        INSERT INTO transcriptions_fts(transcriptions_fts, rowid, text, model, provider, language)
                        VALUES('delete', old.id, old.text, old.model, old.provider, old.language);
                    END;
                    CREATE TRIGGER IF NOT EXISTS transcriptions_au AFTER UPDATE ON transcriptions BEGIN
                        INSERT INTO transcriptions_fts(transcriptions_fts, rowid, text, model, provider, language)
                        VALUES('delete', old.id, old.text, old.model, old.provider, old.language);
                        INSERT INTO transcriptions_fts(rowid, text, model, provider, language)
                        VALUES (new.id, new.text, new.model, new.provider, new.language);
                    END;",
                )?;
                log::info!("Database tables recreated after corruption");
                Ok(())
            }
        }
    }

    pub fn search_history(&self, query: &str) -> Result<Vec<HistoryEntry>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let fts_query = trimmed
            .split_whitespace()
            .filter_map(|w| {
                let cleaned: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
                if cleaned.is_empty() {
                    None
                } else {
                    Some(format!("\"{}\"*", cleaned))
                }
            })
            .collect::<Vec<_>>()
            .join(" ");

        if fts_query.is_empty() {
            return Ok(Vec::new());
        }

        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT
                t.id,
                t.text,
                t.model,
                t.timestamp,
                t.duration_ms,
                t.audio_path,
                t.status,
                t.error_message,
                t.provider,
                t.api_base_url,
                t.language,
                t.retry_of,
                t.asr_duration_sec,
                t.polish_tokens,
                t.estimated_cost,
                t.polished_text
             FROM transcriptions t
             INNER JOIN transcriptions_fts fts ON t.id = fts.rowid
             WHERE transcriptions_fts MATCH ?1
             ORDER BY rank
             LIMIT 200",
        )?;
        let entries = stmt
            .query_map([fts_query], row_to_history_entry)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    /// Full-text search using FTS5 with BM25 ranking.
    ///
    /// Creates the FTS5 virtual table lazily if it doesn't already exist
    /// (e.g. if the migration that creates it was skipped or interrupted).
    /// Falls back to a simple LIKE search if the FTS5 module is not available.
    pub fn search_fulltext(&self, query: &str) -> Result<Vec<HistoryEntry>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());

        // Ensure the FTS5 table exists (lazy creation).
        // The migration normally creates it, but this handles edge cases.
        let fts_available = self.ensure_fts_table(&conn).is_ok();

        // Build the FTS5 query: wrap each word in double-quotes with a trailing
        // wildcard for prefix matching, and join them (AND semantics).
        let fts_query = trimmed
            .split_whitespace()
            .filter_map(|w| {
                let cleaned: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
                if cleaned.is_empty() {
                    None
                } else {
                    Some(format!("\"{}\"*", cleaned))
                }
            })
            .collect::<Vec<_>>()
            .join(" ");

        if fts_query.is_empty() {
            return Ok(Vec::new());
        }

        if fts_available {
            // Use FTS5 with BM25 ranking
            match conn.prepare(
                "SELECT
                    t.id,
                    t.text,
                    t.model,
                    t.timestamp,
                    t.duration_ms,
                    t.audio_path,
                    t.status,
                    t.error_message,
                    t.provider,
                    t.api_base_url,
                    t.language,
                    t.retry_of,
                    t.asr_duration_sec,
                    t.polish_tokens,
                    t.estimated_cost,
                    t.polished_text
                 FROM transcriptions t
                 INNER JOIN transcriptions_fts fts ON t.id = fts.rowid
                 WHERE transcriptions_fts MATCH ?1
                 ORDER BY rank
                 LIMIT 200",
            ) {
                Ok(mut stmt) => {
                    let entries = stmt
                        .query_map([&fts_query], row_to_history_entry)?
                        .collect::<std::result::Result<Vec<_>, _>>()?;
                    return Ok(entries);
                }
                Err(e) => {
                    log::warn!("FTS5 search failed ({}), falling back to LIKE search", e);
                }
            }
        }

        // Fallback: simple LIKE search when FTS5 is unavailable
        let like_pattern = format!("%{}%", trimmed.replace('%', "\\%").replace('_', "\\_"));
        let mut stmt = conn.prepare(
            "SELECT
                id,
                text,
                model,
                timestamp,
                duration_ms,
                audio_path,
                status,
                error_message,
                provider,
                api_base_url,
                language,
                retry_of,
                asr_duration_sec,
                polish_tokens,
                estimated_cost,
                polished_text
             FROM transcriptions
             WHERE text LIKE ?1 ESCAPE '\\'
             ORDER BY timestamp DESC
             LIMIT 200",
        )?;
        let entries = stmt
            .query_map([&like_pattern], row_to_history_entry)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    /// Ensure the FTS5 virtual table exists, creating and populating it if needed.
    /// Returns Ok(()) if FTS5 is available, Err if the module is not compiled in.
    fn ensure_fts_table(&self, conn: &Connection) -> Result<()> {
        // Check if the table already exists
        let exists: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='transcriptions_fts'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count > 0)
            .unwrap_or(false);

        if exists {
            return Ok(());
        }

        // Create the FTS5 virtual table
        conn.execute(
            "CREATE VIRTUAL TABLE IF NOT EXISTS transcriptions_fts USING fts5(
                text, model, provider, language,
                content='transcriptions', content_rowid='id'
            )",
            [],
        )?;

        // Populate from existing entries
        conn.execute(
            "INSERT INTO transcriptions_fts(rowid, text, model, provider, language)
             SELECT id, text, model, provider, language FROM transcriptions",
            [],
        )?;

        // Create triggers to keep FTS in sync going forward
        conn.execute(
            "CREATE TRIGGER IF NOT EXISTS transcriptions_ai AFTER INSERT ON transcriptions BEGIN
                INSERT INTO transcriptions_fts(rowid, text, model, provider, language)
                VALUES (new.id, new.text, new.model, new.provider, new.language);
            END",
            [],
        )?;
        conn.execute(
            "CREATE TRIGGER IF NOT EXISTS transcriptions_ad AFTER DELETE ON transcriptions BEGIN
                INSERT INTO transcriptions_fts(transcriptions_fts, rowid, text, model, provider, language)
                VALUES('delete', old.id, old.text, old.model, old.provider, old.language);
            END",
            [],
        )?;
        conn.execute(
            "CREATE TRIGGER IF NOT EXISTS transcriptions_au AFTER UPDATE ON transcriptions BEGIN
                INSERT INTO transcriptions_fts(transcriptions_fts, rowid, text, model, provider, language)
                VALUES('delete', old.id, old.text, old.model, old.provider, old.language);
                INSERT INTO transcriptions_fts(rowid, text, model, provider, language)
                VALUES (new.id, new.text, new.model, new.provider, new.language);
            END",
            [],
        )?;

        log::info!("FTS5 table created and populated lazily on first search");
        Ok(())
    }

    /// Fetch entries by a list of IDs (preserving the order of the input list).
    pub fn get_entries_by_ids(&self, ids: &[i64]) -> Result<Vec<HistoryEntry>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let placeholders: String = ids
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let query = format!(
            "SELECT
                id, text, model, timestamp, duration_ms, audio_path,
                status, error_message, provider, api_base_url, language,
                retry_of, asr_duration_sec, polish_tokens, estimated_cost, polished_text
             FROM transcriptions
             WHERE id IN ({})
             ORDER BY timestamp ASC",
            placeholders
        );
        let mut stmt = conn.prepare(&query)?;
        let entries = stmt
            .query_map(rusqlite::params_from_iter(ids.iter()), row_to_history_entry)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    /// Export selected history entries as SRT subtitle format.
    /// Each entry becomes one subtitle block with its timestamp as start time
    /// and timestamp + duration as end time.
    pub fn export_srt(&self, ids: &[i64]) -> Result<String> {
        let entries = self.get_entries_by_ids(ids)?;
        let mut srt = String::new();

        // Use the first entry's timestamp as the zero point for relative offsets
        let base_ts = entries.first().map(|e| e.timestamp).unwrap_or(0);

        for (i, entry) in entries.iter().enumerate() {
            let index = i + 1;
            let start_secs = entry.timestamp.saturating_sub(base_ts);
            let duration_ms = entry.duration_ms.unwrap_or(3000);
            let end_secs = start_secs + (duration_ms / 1000);
            let end_nanos = ((duration_ms % 1000) * 1_000_000) as u32;

            let start_h = (start_secs / 3600) as u32;
            let start_m = ((start_secs % 3600) / 60) as u32;
            let start_s = (start_secs % 60) as u32;

            let end_h = (end_secs / 3600) as u32;
            let end_m = ((end_secs % 3600) / 60) as u32;
            let end_s = (end_secs % 60) as u32;

            srt.push_str(&format!("{}\n", index));
            srt.push_str(&format!(
                "{:02}:{:02}:{:02},000 --> {:02}:{:02}:{:02},{:03}\n",
                start_h,
                start_m,
                start_s,
                end_h,
                end_m,
                end_s,
                end_nanos / 1_000_000,
            ));
            srt.push_str(&format!("{}\n\n", entry.text));
        }

        Ok(srt)
    }

    // --- Tags ---

    /// Add a tag to a history entry. No-op if the tag already exists.
    pub fn add_tag(&self, entry_id: i64, tag: &str) -> Result<()> {
        let tag = tag.trim().to_lowercase();
        if tag.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR IGNORE INTO tags (entry_id, tag) VALUES (?1, ?2)",
            rusqlite::params![entry_id, tag],
        )?;
        Ok(())
    }

    /// Remove a tag from a history entry.
    pub fn remove_tag(&self, entry_id: i64, tag: &str) -> Result<()> {
        let tag = tag.trim().to_lowercase();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "DELETE FROM tags WHERE entry_id = ?1 AND tag = ?2",
            rusqlite::params![entry_id, tag],
        )?;
        Ok(())
    }

    /// Get all tags for a given history entry.
    pub fn get_tags(&self, entry_id: i64) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT tag FROM tags WHERE entry_id = ?1 ORDER BY tag ASC")?;
        let tags = stmt
            .query_map([entry_id], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(tags)
    }

    /// Get all tags for multiple entries in one query. Returns a map of entry_id -> tags.
    pub fn get_tags_batch(&self, ids: &[i64]) -> Result<std::collections::HashMap<i64, Vec<String>>> {
        if ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let placeholders: String = ids
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        let query = format!(
            "SELECT entry_id, tag FROM tags WHERE entry_id IN ({}) ORDER BY tag ASC",
            placeholders
        );
        let mut stmt = conn.prepare(&query)?;
        let mut map: std::collections::HashMap<i64, Vec<String>> = std::collections::HashMap::new();
        let rows = stmt.query_map(rusqlite::params_from_iter(ids.iter()), |row| {
            let entry_id: i64 = row.get(0)?;
            let tag: String = row.get(1)?;
            Ok((entry_id, tag))
        })?;
        for row in rows {
            let (entry_id, tag) = row?;
            map.entry(entry_id).or_default().push(tag);
        }
        Ok(map)
    }

    /// Get all distinct tags in the database.
    pub fn get_all_tags(&self) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT DISTINCT tg.tag FROM tags tg
             INNER JOIN transcriptions t ON t.id = tg.entry_id
             ORDER BY tg.tag ASC",
        )?;
        let tags = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(tags)
    }

    /// Get entries that have a specific tag.
    pub fn get_entries_by_tag(&self, tag: &str) -> Result<Vec<HistoryEntry>> {
        let tag = tag.trim().to_lowercase();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT
                t.id, t.text, t.model, t.timestamp, t.duration_ms, t.audio_path,
                t.status, t.error_message, t.provider, t.api_base_url, t.language,
                t.retry_of, t.asr_duration_sec, t.polish_tokens, t.estimated_cost, t.polished_text
             FROM transcriptions t
             INNER JOIN tags tg ON t.id = tg.entry_id
             WHERE tg.tag = ?1
             ORDER BY t.timestamp DESC",
        )?;
        let entries = stmt
            .query_map([&tag], row_to_history_entry)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(entries)
    }

    // --- Unified Export ---

    /// Export entries in the specified format. Supports: txt, md/markdown, csv, json, srt.
    pub fn export_entries(&self, format: &str, ids: &[i64]) -> Result<String> {
        match format {
            "json" => self.export_json(ids),
            "csv" => self.export_csv_entries(ids),
            "srt" => self.export_srt(ids),
            "md" | "markdown" => self.export_markdown(ids),
            _ => self.export_txt(ids),
        }
    }

    /// Export entries as plain text (one entry per block).
    pub fn export_txt(&self, ids: &[i64]) -> Result<String> {
        let entries = self.get_entries_by_ids(ids)?;
        let mut out = String::new();
        for entry in &entries {
            let dt = chrono::DateTime::from_timestamp(entry.timestamp, 0).unwrap_or_default();
            let formatted = dt.format("%Y-%m-%d %H:%M").to_string();
            out.push_str(&format!("[{}] {}\n", formatted, entry.text));
            if let Some(ref polished) = entry.polished_text {
                out.push_str(&format!("  (Polished: {})\n", polished));
            }
            out.push('\n');
        }
        Ok(out)
    }

    /// Export entries as JSON array.
    pub fn export_json(&self, ids: &[i64]) -> Result<String> {
        let entries = self.get_entries_by_ids(ids)?;
        serde_json::to_string_pretty(&entries).map_err(|e| anyhow::anyhow!(e))
    }

    /// Export entries as CSV with all fields.
    pub fn export_csv_entries(&self, ids: &[i64]) -> Result<String> {
        let entries = self.get_entries_by_ids(ids)?;
        let mut wtr = csv::Writer::from_writer(vec![]);
        wtr.write_record([
            "id",
            "timestamp",
            "text",
            "model",
            "provider",
            "language",
            "status",
            "duration_ms",
            "polished_text",
            "estimated_cost",
        ])
        .map_err(|e| anyhow::anyhow!(e))?;
        for entry in &entries {
            wtr.write_record(&[
                entry.id.to_string(),
                entry.timestamp.to_string(),
                entry.text.clone(),
                entry.model.clone(),
                entry.provider.clone(),
                entry.language.clone(),
                entry.status.clone(),
                entry.duration_ms.map(|d| d.to_string()).unwrap_or_default(),
                entry.polished_text.clone().unwrap_or_default(),
                entry.estimated_cost.map(|c| c.to_string()).unwrap_or_default(),
            ])
            .map_err(|e| anyhow::anyhow!(e))?;
        }
        let data = wtr.into_inner().map_err(|e| anyhow::anyhow!(e))?;
        String::from_utf8(data).map_err(|e| anyhow::anyhow!(e))
    }

    /// Export selected history entries as a Markdown document.
    pub fn export_markdown(&self, ids: &[i64]) -> Result<String> {
        let entries = self.get_entries_by_ids(ids)?;
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M").to_string();

        let mut md = format!("# Whisp Transcription Export\n\nGenerated: {}\n\n---\n\n", now);

        for entry in &entries {
            let dt = chrono::DateTime::from_timestamp(entry.timestamp, 0).unwrap_or_default();
            let formatted = dt.format("%Y-%m-%d %H:%M").to_string();

            md.push_str(&format!("## Entry {} ({})\n\n", entry.id, formatted));
            md.push_str(&format!("{}\n\n", entry.text));

            // Append metadata line
            let duration_sec = entry.duration_ms.map(|d| d as f64 / 1000.0);
            let dur_str = match duration_sec {
                Some(sec) => format!("{:.1}s", sec),
                None => "N/A".to_string(),
            };
            md.push_str(&format!(
                "*Duration: {} | Model: {} | Provider: {} | Language: {}*\n\n",
                dur_str, entry.model, entry.provider, entry.language,
            ));
            md.push_str("---\n\n");
        }

        Ok(md)
    }
}

fn row_to_history_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: row.get(0)?,
        text: row.get(1)?,
        model: row.get(2)?,
        timestamp: row.get(3)?,
        duration_ms: row.get(4)?,
        audio_path: row.get(5)?,
        status: row.get(6)?,
        error_message: row.get(7)?,
        provider: row.get(8)?,
        api_base_url: row.get(9)?,
        language: row.get(10)?,
        retry_of: row.get(11)?,
        asr_duration_sec: row.get(12)?,
        polish_tokens: row.get(13)?,
        estimated_cost: row.get(14)?,
        polished_text: row.get(15)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn create_test_history() -> (Arc<HistoryManager>, tempfile::TempDir) {
        let tmp = tempfile::TempDir::new().unwrap();
        let hm = Arc::new(HistoryManager::open(tmp.path().to_path_buf()).unwrap());
        (hm, tmp)
    }

    #[test]
    fn corrupt_history_is_preserved_on_open_failure() {
        let tmp = tempfile::TempDir::new().unwrap();
        let db_path = tmp.path().join("history.db");
        let original = b"Not a SQLite database";
        std::fs::write(&db_path, original).unwrap();

        assert!(HistoryManager::open(tmp.path().to_path_buf()).is_err());
        assert_eq!(std::fs::read(db_path).unwrap(), original);
    }

    #[test]
    fn history_from_a_newer_version_is_preserved_on_migration_failure() {
        let tmp = tempfile::TempDir::new().unwrap();
        let db_path = tmp.path().join("history.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE fixture (text TEXT);
             INSERT INTO fixture VALUES ('saved history');
             PRAGMA user_version = 9999;",
        )
        .unwrap();
        drop(conn);

        assert!(HistoryManager::open(tmp.path().to_path_buf()).is_err());
        let conn = Connection::open(db_path).unwrap();
        let text: String = conn
            .query_row("SELECT text FROM fixture", [], |row| row.get(0))
            .unwrap();
        assert_eq!(text, "saved history");
    }

    #[test]
    fn test_add_and_get_entry() {
        let (hm, _tmp) = create_test_history();
        let entry = hm
            .add_entry(&NewHistoryEntry {
                text: "Hello world".into(),
                model: "whisper-1".into(),
                duration_ms: Some(5000),
                audio_path: None,
                status: STATUS_SUCCESS.into(),
                error_message: None,
                provider: "OpenAI".into(),
                api_base_url: "https://api.openai.com/v1".into(),
                language: "en".into(),
                retry_of: None,
                asr_duration_sec: Some(5.0),
                polish_tokens: None,
                estimated_cost: Some(0.03),
                polished_text: None,
                recorded_at: 0,
            })
            .unwrap();

        assert!(entry.id > 0);
        assert_eq!(entry.text, "Hello world");
        assert_eq!(entry.model, "whisper-1");
        assert_eq!(entry.status, STATUS_SUCCESS);

        let fetched = hm.get_entry_by_id(entry.id).unwrap();
        assert!(fetched.is_some());
        let fetched = fetched.unwrap();
        assert_eq!(fetched.text, "Hello world");
        assert_eq!(fetched.duration_ms, Some(5000));
    }

    #[test]
    fn test_get_entries_empty() {
        let (hm, _tmp) = create_test_history();
        let entries = hm.get_entries().unwrap();
        assert!(entries.is_empty());
    }

    #[test]
    fn test_delete_entry() {
        let (hm, _tmp) = create_test_history();
        let entry = hm
            .add_entry(&NewHistoryEntry {
                text: "To be deleted".into(),
                model: "whisper-1".into(),
                duration_ms: None,
                audio_path: None,
                status: STATUS_SUCCESS.into(),
                error_message: None,
                provider: "OpenAI".into(),
                api_base_url: "https://api.openai.com/v1".into(),
                language: "auto".into(),
                retry_of: None,
                asr_duration_sec: None,
                polish_tokens: None,
                estimated_cost: None,
                polished_text: None,
                recorded_at: 0,
            })
            .unwrap();

        hm.delete_entry(entry.id).unwrap();
        let fetched = hm.get_entry_by_id(entry.id).unwrap();
        assert!(fetched.is_none());
    }

    #[test]
    fn history_cleanup_and_deletion_preserve_external_audio() {
        let (hm, tmp) = create_test_history();
        let external = tmp.path().join("original.wav");
        let managed = hm.audio_dir().join("recorded.wav");
        std::fs::write(&external, b"external audio").unwrap();
        std::fs::write(&managed, b"managed audio").unwrap();
        let add_audio = |path: &Path| {
            let conn = hm.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO transcriptions (text, model, timestamp, audio_path) VALUES ('sample', 'whisper', 1, ?1)",
                [path.to_str().unwrap()],
            )
            .unwrap();
            conn.last_insert_rowid()
        };
        let external_id = add_audio(&hm.audio_dir().join("../original.wav"));
        let managed_id = add_audio(&managed);

        hm.cleanup_old_audio(0).unwrap();
        assert!(!managed.exists());
        assert!(hm.get_entry_by_id(managed_id).unwrap().unwrap().audio_path.is_none());
        assert!(hm.get_entry_by_id(external_id).unwrap().unwrap().audio_path.is_some());
        hm.delete_entry(external_id).unwrap();
        assert!(hm.get_entry_by_id(external_id).unwrap().is_none());
        assert_eq!(std::fs::read(external).unwrap(), b"external audio");
    }

    #[test]
    fn test_search_history() {
        let (hm, _tmp) = create_test_history();
        hm.add_entry(&NewHistoryEntry {
            text: "The quick brown fox".into(),
            model: "whisper-1".into(),
            duration_ms: Some(1000),
            audio_path: None,
            status: STATUS_SUCCESS.into(),
            error_message: None,
            provider: "OpenAI".into(),
            api_base_url: "https://api.openai.com/v1".into(),
            language: "en".into(),
            retry_of: None,
            asr_duration_sec: Some(1.0),
            polish_tokens: None,
            estimated_cost: None,
            polished_text: None,
            recorded_at: 0,
        })
        .unwrap();

        hm.add_entry(&NewHistoryEntry {
            text: "Hello world test".into(),
            model: "whisper-1".into(),
            duration_ms: Some(2000),
            audio_path: None,
            status: STATUS_SUCCESS.into(),
            error_message: None,
            provider: "OpenAI".into(),
            api_base_url: "https://api.openai.com/v1".into(),
            language: "en".into(),
            retry_of: None,
            asr_duration_sec: Some(2.0),
            polish_tokens: None,
            estimated_cost: None,
            polished_text: None,
            recorded_at: 0,
        })
        .unwrap();

        let results = hm.search_history("quick").unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].text.contains("quick"));

        let results = hm.search_history("hello").unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].text.contains("Hello"));

        let results = hm.search_history("").unwrap();
        assert!(results.is_empty());

        let results = hm.search_history("nonexistent").unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn test_get_entries_page() {
        let (hm, _tmp) = create_test_history();
        for i in 0..5 {
            hm.add_entry(&NewHistoryEntry {
                text: format!("Entry {i}"),
                model: "whisper-1".into(),
                duration_ms: Some(i * 1000),
                audio_path: None,
                status: STATUS_SUCCESS.into(),
                error_message: None,
                provider: "OpenAI".into(),
                api_base_url: "https://api.openai.com/v1".into(),
                language: "en".into(),
                retry_of: None,
                asr_duration_sec: None,
                polish_tokens: None,
                estimated_cost: None,
                polished_text: None,
                recorded_at: 0,
            })
            .unwrap();
        }

        let page1 = hm.get_entries_page(2, 0).unwrap();
        assert_eq!(page1.len(), 2);

        let page2 = hm.get_entries_page(2, 2).unwrap();
        assert_eq!(page2.len(), 2);

        let page3 = hm.get_entries_page(2, 4).unwrap();
        assert_eq!(page3.len(), 1);
    }

    #[test]
    fn test_query_history_filters_before_paging_and_matches_cjk_substrings() {
        let mut conn = Connection::open_in_memory().unwrap();
        Migrations::new(MIGRATIONS.to_vec()).to_latest(&mut conn).unwrap();
        let hm = HistoryManager {
            conn: Mutex::new(conn),
            data_dir: PathBuf::new(),
        };
        let add = |text: &str, polished: Option<&str>, status: &str| {
            hm.add_entry(&NewHistoryEntry {
                text: text.into(),
                model: "whisper".into(),
                duration_ms: None,
                audio_path: None,
                status: status.into(),
                error_message: None,
                provider: "OpenAI".into(),
                api_base_url: String::new(),
                language: "zh".into(),
                retry_of: None,
                asr_duration_sec: None,
                polish_tokens: None,
                estimated_cost: None,
                polished_text: polished.map(str::to_owned),
                recorded_at: 100,
            })
            .unwrap()
            .id
        };
        let raw = add("今天确认了项目预算和拍摄档期", None, STATUS_SUCCESS);
        let polished = add("我们重新确认过", Some("已经确认项目预算。"), STATUS_SUCCESS);
        let failed = add("项目预算", None, STATUS_FAILED);
        let untagged = add("更新了项目预算", None, STATUS_SUCCESS);
        for id in [raw, polished, failed] {
            hm.add_tag(id, "制片").unwrap();
        }
        assert_eq!(hm.query_entries_page("", None, None, 1, 0).unwrap()[0].id, untagged);
        let query = |text, offset| {
            hm.query_entries_page(text, Some(STATUS_SUCCESS), Some("制片"), 1, offset)
                .unwrap()
        };
        assert_eq!(query("项目预算", 0)[0].id, polished);
        assert_eq!(query("项目预算", 1)[0].id, raw);
        assert!(query("项目预算", 2).is_empty());
        assert_eq!(query("OPENAI", 0)[0].id, polished);
        assert_eq!(query("制片", 0)[0].id, polished);
        assert!(query("%", 0).is_empty());
    }

    #[test]
    fn test_get_stats_aggregates_all_entries() {
        let (hm, _tmp) = create_test_history();
        hm.add_entry(&NewHistoryEntry {
            text: "Success".into(),
            model: "whisper-1".into(),
            duration_ms: Some(1000),
            audio_path: Some("/tmp/whisp-test.wav".into()),
            status: STATUS_SUCCESS.into(),
            error_message: None,
            provider: "OpenAI".into(),
            api_base_url: "https://api.openai.com/v1".into(),
            language: "en".into(),
            retry_of: None,
            asr_duration_sec: Some(1.0),
            polish_tokens: Some(120),
            estimated_cost: Some(0.012),
            polished_text: None,
            recorded_at: 100,
        })
        .unwrap();
        hm.add_entry(&NewHistoryEntry {
            text: "".into(),
            model: "whisper-1".into(),
            duration_ms: None,
            audio_path: None,
            status: STATUS_FAILED.into(),
            error_message: Some("network".into()),
            provider: "OpenAI".into(),
            api_base_url: "https://api.openai.com/v1".into(),
            language: "en".into(),
            retry_of: None,
            asr_duration_sec: None,
            polish_tokens: Some(30),
            estimated_cost: Some(0.003),
            polished_text: None,
            recorded_at: 200,
        })
        .unwrap();

        let stats = hm.get_stats(150).unwrap();
        assert_eq!(stats.total, 2);
        assert_eq!(stats.success, 1);
        assert_eq!(stats.failed, 1);
        assert_eq!(stats.audio_saved, 1);
        assert_eq!(stats.total_tokens, 150);
        assert!((stats.total_cost - 0.015).abs() < f64::EPSILON);
        assert_eq!(stats.today_count, 1);
    }

    #[test]
    fn usage_statistics_counts_final_sources_and_buckets_for_the_selected_dates() {
        let (hm, _tmp) = create_test_history();
        let entry = |timestamp, provider: &str, api_base_url: &str| NewHistoryEntry {
            text: "Example transcription".into(),
            model: "whisper-1".into(),
            duration_ms: None,
            audio_path: None,
            status: STATUS_SUCCESS.into(),
            error_message: None,
            provider: provider.into(),
            api_base_url: api_base_url.into(),
            language: "zh".into(),
            retry_of: None,
            asr_duration_sec: None,
            polish_tokens: None,
            estimated_cost: None,
            polished_text: None,
            recorded_at: timestamp,
        };
        let openai = "https://api.openai.com/v1";
        let groq = "https://api.groq.com/v1";
        let custom = "https://transcriber.example.com/v1";
        for row in [
            entry(99, "OpenAI", openai),
            NewHistoryEntry {
                duration_ms: Some(2_000),
                audio_path: Some("/tmp/whisp-test.wav".into()),
                estimated_cost: Some(0.25),
                polish_tokens: Some(25),
                ..entry(100, "Local Whisper", "")
            },
            NewHistoryEntry {
                status: STATUS_FAILED.into(),
                ..entry(109, "OpenAI", openai)
            },
            NewHistoryEntry {
                duration_ms: Some(9_000),
                asr_duration_sec: Some(9.0),
                estimated_cost: Some(0.03),
                polish_tokens: Some(55),
                ..entry(110, "OpenAI", openai)
            },
            NewHistoryEntry {
                asr_duration_sec: Some(1.0),
                estimated_cost: Some(0.0),
                ..entry(112, "Groq", groq)
            },
            entry(118, "Unknown", ""),
            NewHistoryEntry {
                estimated_cost: Some(0.0),
                ..entry(120, "Custom", "http://192.168.0.22:9000/v1")
            },
            NewHistoryEntry {
                asr_duration_sec: Some(1.0),
                estimated_cost: Some(0.0),
                ..entry(130, "Custom", custom)
            },
            entry(140, "Local Whisper", ""),
        ] {
            hm.add_entry(&row).unwrap();
        }

        let report = hm.usage_statistics(100, 140, &[100, 110, 120, 125, 130]).unwrap();
        assert_eq!((report.total, report.success, report.failed), (7, 6, 1));
        assert_eq!(
            (report.local_completed, report.cloud_completed, report.unknown_completed),
            (1, 3, 2)
        );
        assert_eq!(report.daily, [2, 3, 1, 0, 1]);
        assert_eq!((report.duration_ms, report.audio_saved), (11_000, 1));
        assert_eq!(report.estimated_cost_usd, Some(0.03));
        assert_eq!(report.polish_tokens, Some(55));

        let free_cloud = hm.usage_statistics(112, 113, &[112]).unwrap();
        assert_eq!(free_cloud.estimated_cost_usd, Some(0.0));
        let unknown_cost = hm.usage_statistics(120, 140, &[120]).unwrap();
        assert_eq!(unknown_cost.estimated_cost_usd, None);
        let empty_range = hm.usage_statistics(141, 150, &[141, 149]).unwrap();
        assert_eq!(empty_range.daily, [0, 0]);
        assert_eq!(empty_range.polish_tokens, None);
    }

    #[test]
    fn usage_statistics_rejects_invalid_bucket_boundaries() {
        let (hm, _tmp) = create_test_history();
        assert!(hm.usage_statistics(100, 100, &[100]).is_err());
        assert!(hm.usage_statistics(100, 200, &[]).is_err());
        assert!(hm.usage_statistics(100, 200, &[101]).is_err());
        assert!(hm.usage_statistics(100, 200, &[100, 100]).is_err());
        assert!(hm.usage_statistics(100, 200, &[100, 200]).is_err());
    }

    #[test]
    fn test_update_entry() {
        let (hm, _tmp) = create_test_history();
        let entry = hm
            .add_entry(&NewHistoryEntry {
                text: "Original text".into(),
                model: "whisper-1".into(),
                duration_ms: Some(1000),
                audio_path: None,
                status: STATUS_SUCCESS.into(),
                error_message: None,
                provider: "OpenAI".into(),
                api_base_url: "https://api.openai.com/v1".into(),
                language: "en".into(),
                retry_of: None,
                asr_duration_sec: Some(1.0),
                polish_tokens: Some(120),
                estimated_cost: Some(0.012),
                polished_text: None,
                recorded_at: 0,
            })
            .unwrap();

        hm.update_entry(
            entry.id,
            "Updated text",
            "whisper-large-v3",
            STATUS_SUCCESS,
            None,
            "Groq",
            "https://api.groq.com/v1",
            "zh",
            None,
            Some(HistoryUsage {
                asr_duration_sec: Some(1.0),
                estimated_cost: Some(0.0),
                ..HistoryUsage::default()
            }),
        )
        .unwrap();

        let updated = hm.get_entry_by_id(entry.id).unwrap().unwrap();
        assert_eq!(updated.text, "Updated text");
        assert_eq!(updated.model, "whisper-large-v3");
        assert_eq!(updated.provider, "Groq");
        assert_eq!(updated.estimated_cost, Some(0.0));
        assert_eq!(updated.polish_tokens, None);
    }

    /// Regression test for FTS5 column-count mismatch (bug #1).
    /// The FTS5 SELECT must include all 16 columns that `row_to_history_entry`
    /// reads at indices 0..=15. If a column is missing, this test panics with
    /// "no column named ..." from rusqlite.
    #[test]
    fn test_search_fulltext_column_count_matches_row_parser() {
        let (hm, _tmp) = create_test_history();

        // Insert an entry with polished_text populated to exercise column 15
        hm.add_entry(&NewHistoryEntry {
            text: "the quick brown fox jumps over the lazy dog".into(),
            model: "whisper-1".into(),
            duration_ms: Some(3000),
            audio_path: None,
            status: STATUS_SUCCESS.into(),
            error_message: None,
            provider: "OpenAI".into(),
            api_base_url: "https://api.openai.com/v1".into(),
            language: "en".into(),
            retry_of: None,
            asr_duration_sec: Some(3.0),
            polish_tokens: None,
            estimated_cost: Some(0.01),
            polished_text: Some("The quick brown fox jumps over the lazy dog.".into()),
            recorded_at: 0,
        })
        .unwrap();

        // search_fulltext uses FTS5 when available, falling back to LIKE.
        // Either path must return all 16 columns that row_to_history_entry expects.
        let results = hm.search_fulltext("quick").unwrap();
        assert_eq!(results.len(), 1, "search_fulltext should find the entry");
        assert_eq!(results[0].text, "the quick brown fox jumps over the lazy dog");
        assert_eq!(
            results[0].polished_text.as_deref(),
            Some("The quick brown fox jumps over the lazy dog."),
            "polished_text (column 15) must be returned by search_fulltext"
        );
    }
}
