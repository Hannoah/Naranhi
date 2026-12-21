use std::path::Path;

use bilingual_core::{GlossaryEntry, ProposedSentence, Scope};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use crate::error::LlmError;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CacheKey {
    pub source_hash: u64,
    pub from_lang: String,
    pub to_lang: String,
    pub mode: String,
    pub glossary_hash: u64,
    pub model: String,
}

/// SQLite translation cache storing ONLY hashes and translated output (never raw source text).
pub struct TranslationCache {
    conn: Connection,
}

impl TranslationCache {
    pub fn open(path: &Path) -> Result<Self, LlmError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| LlmError::Cache(format!("failed to create cache dir: {e}")))?;
        }
        let conn = Connection::open(path).map_err(|e| LlmError::Cache(e.to_string()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, LlmError> {
        let conn = Connection::open_in_memory().map_err(|e| LlmError::Cache(e.to_string()))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, LlmError> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS translation_cache (
                source_hash TEXT NOT NULL,
                from_lang TEXT NOT NULL,
                to_lang TEXT NOT NULL,
                mode TEXT NOT NULL,
                glossary_hash TEXT NOT NULL,
                model TEXT NOT NULL,
                target_json TEXT NOT NULL,
                PRIMARY KEY (source_hash, from_lang, to_lang, mode, glossary_hash, model)
            );",
        )
        .map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(Self { conn })
    }

    pub fn get(&self, key: &CacheKey) -> Result<Option<Vec<ProposedSentence>>, LlmError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT target_json FROM translation_cache
                 WHERE source_hash = ?1 AND from_lang = ?2 AND to_lang = ?3
                   AND mode = ?4 AND glossary_hash = ?5 AND model = ?6",
                params![key.source_hash.to_string(), key.from_lang, key.to_lang, key.mode, key.glossary_hash.to_string(), key.model],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| LlmError::Cache(e.to_string()))?;
        match raw {
            Some(json) => serde_json::from_str(&json).map(Some).map_err(|e| LlmError::Cache(e.to_string())),
            None => Ok(None),
        }
    }

    pub fn put(&self, key: &CacheKey, target: &[ProposedSentence]) -> Result<(), LlmError> {
        let json = serde_json::to_string(target).map_err(|e| LlmError::Cache(e.to_string()))?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO translation_cache
                 (source_hash, from_lang, to_lang, mode, glossary_hash, model, target_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![key.source_hash.to_string(), key.from_lang, key.to_lang, key.mode, key.glossary_hash.to_string(), key.model, json],
            )
            .map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(())
    }

    pub fn clear(&self) -> Result<(), LlmError> {
        self.conn.execute("DELETE FROM translation_cache", []).map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(())
    }
}

/// SQLite persistence for the global glossary and permanently ignored suggestions.
pub struct GlossaryStore {
    conn: Connection,
}

impl GlossaryStore {
    pub fn open(path: &Path) -> Result<Self, LlmError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| LlmError::Cache(format!("failed to create glossary dir: {e}")))?;
        }
        let conn = Connection::open(path).map_err(|e| LlmError::Cache(e.to_string()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, LlmError> {
        let conn = Connection::open_in_memory().map_err(|e| LlmError::Cache(e.to_string()))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, LlmError> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS glossary_entries (
                id TEXT PRIMARY KEY,
                en TEXT NOT NULL,
                ko TEXT NOT NULL,
                note TEXT,
                case_sensitive INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS ignored_suggestions (
                en TEXT NOT NULL,
                ko TEXT NOT NULL,
                PRIMARY KEY (en, ko)
            );",
        )
        .map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(Self { conn })
    }

    pub fn upsert(&self, entry: &GlossaryEntry) -> Result<(), LlmError> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO glossary_entries (id, en, ko, note, case_sensitive)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![entry.id.to_string(), entry.en, entry.ko, entry.note, i32::from(entry.case_sensitive)],
            )
            .map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(())
    }

    pub fn remove(&self, id: Uuid) -> Result<(), LlmError> {
        self.conn.execute("DELETE FROM glossary_entries WHERE id = ?1", params![id.to_string()]).map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<GlossaryEntry>, LlmError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, en, ko, note, case_sensitive FROM glossary_entries ORDER BY en ASC")
            .map_err(|e| LlmError::Cache(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                let id_str: String = row.get(0)?;
                let id = Uuid::parse_str(&id_str).unwrap_or_else(|_| Uuid::nil());
                let cs: i32 = row.get(4)?;
                Ok(GlossaryEntry { id, en: row.get(1)?, ko: row.get(2)?, note: row.get(3)?, case_sensitive: cs != 0, scope: Scope::Global })
            })
            .map_err(|e| LlmError::Cache(e.to_string()))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| LlmError::Cache(e.to_string()))?);
        }
        Ok(out)
    }

    pub fn mark_ignored(&self, en: &str, ko: &str) -> Result<(), LlmError> {
        self.conn
            .execute("INSERT OR IGNORE INTO ignored_suggestions (en, ko) VALUES (?1, ?2)", params![en.trim(), ko.trim()])
            .map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(())
    }

    pub fn is_ignored(&self, en: &str, ko: &str) -> Result<bool, LlmError> {
        let exists: Option<i32> = self
            .conn
            .query_row("SELECT 1 FROM ignored_suggestions WHERE en = ?1 AND ko = ?2", params![en.trim(), ko.trim()], |row| row.get(0))
            .optional()
            .map_err(|e| LlmError::Cache(e.to_string()))?;
        Ok(exists.is_some())
    }
}
