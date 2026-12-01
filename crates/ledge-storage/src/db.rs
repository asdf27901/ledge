use crate::crypto::{protect_bytes, unprotect_bytes};
use crate::pinyin::build_pinyin_index;
use anyhow::{anyhow, Result};
use base64::Engine;
use chrono::Utc;
use image::imageops::FilterType;
use ledge_core::{
    classify_text, fingerprint_bytes, fingerprint_text, make_preview, ClipItem, ClipKind, NoteItem,
    QuickCommand, StashFile, MAX_IMAGE_BYTES, MAX_TEXT_LENGTH,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const FTS_TEXT_CAP: usize = 65_536;

fn truncate_for_fts(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => &text[..idx],
        None => text,
    }
}

pub struct LedgeDb {
    conn: Connection,
    data_dir: PathBuf,
    blobs_dir: PathBuf,
    thumbs_dir: PathBuf,
}

impl LedgeDb {
    pub fn open(data_dir: &Path) -> Result<Self> {
        let blobs_dir = data_dir.join("blobs");
        let thumbs_dir = data_dir.join("thumbs");
        fs::create_dir_all(&blobs_dir)?;
        fs::create_dir_all(&thumbs_dir)?;

        let conn = Connection::open(data_dir.join("ledge.db"))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;

        let mut db = Self {
            conn,
            data_dir: data_dir.to_path_buf(),
            blobs_dir,
            thumbs_dir,
        };
        db.init_schema()?;
        db.seed_defaults()?;
        Ok(db)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS clips (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                text TEXT,
                preview TEXT NOT NULL,
                hash TEXT NOT NULL UNIQUE,
                source_app TEXT NOT NULL,
                copied_at INTEGER NOT NULL,
                pinned_at INTEGER,
                pixel_width INTEGER NOT NULL DEFAULT 0,
                pixel_height INTEGER NOT NULL DEFAULT 0,
                pinyin_index TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_clips_order
                ON clips (pinned_at DESC, copied_at DESC);

            CREATE VIRTUAL TABLE IF NOT EXISTS clips_fts USING fts5(
                id UNINDEXED,
                title,
                text,
                source_app,
                pinyin_index
            );

            CREATE TABLE IF NOT EXISTS stash_files (
                id TEXT PRIMARY KEY,
                path TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                added_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS notes (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                content TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS quick_commands (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL,
                command TEXT NOT NULL,
                kind TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                sort_order INTEGER NOT NULL DEFAULT 0
            );
            ",
        )?;
        Ok(())
    }

    fn seed_defaults(&mut self) -> Result<()> {
        let note_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))?;
        if note_count == 0 {
            let now = Utc::now().timestamp_millis();
            self.conn.execute(
                "INSERT INTO notes (id, title, content, updated_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    "default-scratchpad",
                    "随手便签",
                    "欢迎使用 Ledge 顶岛工作台。\n这里会自动保存到本地 SQLite，随时记下临时想法或代码片段。",
                    now
                ],
            )?;
        }

        let cmd_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM quick_commands", [], |r| r.get(0))?;
        if cmd_count == 0 {
            let data_dir_str = self.data_dir.to_string_lossy().to_string();
            let home_dir_str = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
            let defaults = [
                (
                    "cmd-open-home",
                    "打开用户目录",
                    "在资源管理器打开当前用户主文件夹",
                    home_dir_str,
                    "open",
                    0,
                ),
                (
                    "cmd-open-data",
                    "打开 Ledge 数据目录",
                    "查看本地数据库、配置文件与自定义素材目录",
                    data_dir_str,
                    "open",
                    1,
                ),
                (
                    "cmd-open-term",
                    "打开 PowerShell",
                    "快速启动一个 Windows 终端窗口",
                    "powershell.exe".to_string(),
                    "shell",
                    2,
                ),
            ];
            for (id, name, desc, cmd, kind, order) in defaults {
                self.conn.execute(
                    "INSERT INTO quick_commands (id, name, description, command, kind, enabled, sort_order)
                     VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
                    params![id, name, desc, cmd, kind, order],
                )?;
            }
        }
        Ok(())
    }

    pub fn upsert_text_clip(
        &mut self,
        text: &str,
        source_app: &str,
        max_history: usize,
    ) -> Result<ClipItem> {
        if text.is_empty() || text.chars().count() > MAX_TEXT_LENGTH {
            return Err(anyhow!("文本为空或超过长度上限"));
        }
        let now = Utc::now().timestamp_millis();
        let hash = fingerprint_text(text);
        let (kind, title) = classify_text(text);
        let preview = make_preview(text);
        let py = build_pinyin_index(&format!("{} {}", title, preview));

        if let Some(existing_id) = self
            .conn
            .query_row(
                "SELECT id FROM clips WHERE hash = ?1",
                params![hash],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            self.conn.execute(
                "UPDATE clips SET kind = ?1, title = ?2, copied_at = ?3, source_app = ?4, pinyin_index = ?5 WHERE id = ?6",
                params![kind.as_str(), title, now, source_app, py, existing_id],
            )?;
            return self.get_clip(&existing_id)?.ok_or_else(|| anyhow!("missing clip"));
        }

        let id = Uuid::new_v4().simple().to_string();
        let fts_text = truncate_for_fts(text, FTS_TEXT_CAP);
        self.conn.execute(
            "INSERT INTO clips (id, kind, title, text, preview, hash, source_app, copied_at, pinned_at, pixel_width, pixel_height, pinyin_index)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, 0, 0, ?9)",
            params![id, kind.as_str(), title, text, preview, hash, source_app, now, py],
        )?;
        self.conn.execute(
            "INSERT INTO clips_fts (id, title, text, source_app, pinyin_index) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, title, fts_text, source_app, py],
        )?;
        self.enforce_capacity(max_history)?;
        self.get_clip(&id)?.ok_or_else(|| anyhow!("missing clip"))
    }

    pub fn upsert_image_clip(
        &mut self,
        png_bytes: &[u8],
        width: u32,
        height: u32,
        source_app: &str,
        max_history: usize,
    ) -> Result<ClipItem> {
        if png_bytes.is_empty() || png_bytes.len() > MAX_IMAGE_BYTES {
            return Err(anyhow!("图片数据为空或超过 24 MB 上限"));
        }
        let now = Utc::now().timestamp_millis();
        let hash = fingerprint_bytes(png_bytes);

        if let Some(existing_id) = self
            .conn
            .query_row(
                "SELECT id FROM clips WHERE hash = ?1",
                params![hash],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            self.conn.execute(
                "UPDATE clips SET copied_at = ?1, source_app = ?2 WHERE id = ?3",
                params![now, source_app, existing_id],
            )?;
            return self.get_clip(&existing_id)?.ok_or_else(|| anyhow!("missing clip"));
        }

        let id = Uuid::new_v4().simple().to_string();
        let title = format!("图片 {} × {}", width, height);
        let preview = format!("{} × {} PNG · {} KB", width, height, (png_bytes.len() / 1024).max(1));
        let py = build_pinyin_index(&format!("图片 {}", source_app));

        // Save encrypted original PNG blob
        let encrypted = protect_bytes(png_bytes)?;
        fs::write(self.blob_path(&id), encrypted)?;

        // Generate lightweight thumbnail (max 420px wide) for instant UI display
        if let Ok(img) = image::load_from_memory(png_bytes) {
            let thumb = if img.width() > 420 {
                img.resize(420, 320, FilterType::Triangle)
            } else {
                img
            };
            let mut out = Cursor::new(Vec::new());
            if thumb.write_to(&mut out, image::ImageFormat::Png).is_ok() {
                let _ = fs::write(self.thumb_path(&id), out.into_inner());
            }
        }

        self.conn.execute(
            "INSERT INTO clips (id, kind, title, text, preview, hash, source_app, copied_at, pinned_at, pixel_width, pixel_height, pinyin_index)
             VALUES (?1, 'image', ?2, NULL, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9)",
            params![id, title, preview, hash, source_app, now, width, height, py],
        )?;
        self.conn.execute(
            "INSERT INTO clips_fts (id, title, text, source_app, pinyin_index) VALUES (?1, ?2, '', ?3, ?4)",
            params![id, title, source_app, py],
        )?;
        self.enforce_capacity(max_history)?;
        self.get_clip(&id)?.ok_or_else(|| anyhow!("missing clip"))
    }

    pub fn read_image_bytes(&self, id: &str) -> Result<Vec<u8>> {
        let encrypted = fs::read(self.blob_path(id))?;
        unprotect_bytes(&encrypted)
    }

    pub fn read_thumb_bytes(&self, id: &str) -> Result<Vec<u8>> {
        Ok(fs::read(self.thumb_path(id))?)
    }

    pub fn get_clip_full_text(&self, id: &str) -> Result<Option<String>> {
        let text = self
            .conn
            .query_row("SELECT text FROM clips WHERE id = ?1", params![id], |r| {
                r.get::<_, Option<String>>(0)
            })
            .optional()?
            .flatten();
        Ok(text)
    }

    pub fn get_clip(&self, id: &str) -> Result<Option<ClipItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, title, SUBSTR(text, 1, 12000), COALESCE(OCTET_LENGTH(text), 0), preview, hash, source_app, copied_at, pinned_at, pixel_width, pixel_height
             FROM clips WHERE id = ?1",
        )?;
        let item = stmt
            .query_row(params![id], |r| self.row_to_clip(r))
            .optional()?;
        Ok(item)
    }

    pub fn list_clips(&self, query: &str, filter: &str, limit: usize) -> Result<Vec<ClipItem>> {
        let trimmed = query.trim();
        let mut items = Vec::new();
        let cap = limit.clamp(1, 500) as i64;

        if trimmed.is_empty() {
            let sql = match filter {
                "pinned" => {
                    "SELECT id, kind, title, SUBSTR(text, 1, 12000), COALESCE(OCTET_LENGTH(text), 0), preview, hash, source_app, copied_at, pinned_at, pixel_width, pixel_height
                     FROM clips WHERE pinned_at IS NOT NULL
                     ORDER BY pinned_at DESC, copied_at DESC LIMIT ?1"
                }
                "image" => {
                    "SELECT id, kind, title, SUBSTR(text, 1, 12000), COALESCE(OCTET_LENGTH(text), 0), preview, hash, source_app, copied_at, pinned_at, pixel_width, pixel_height
                     FROM clips WHERE kind = 'image'
                     ORDER BY (pinned_at IS NOT NULL) DESC, COALESCE(pinned_at, copied_at) DESC LIMIT ?1"
                }
                "text" => {
                    "SELECT id, kind, title, SUBSTR(text, 1, 12000), COALESCE(OCTET_LENGTH(text), 0), preview, hash, source_app, copied_at, pinned_at, pixel_width, pixel_height
                     FROM clips WHERE kind != 'image'
                     ORDER BY (pinned_at IS NOT NULL) DESC, COALESCE(pinned_at, copied_at) DESC LIMIT ?1"
                }
                _ => {
                    "SELECT id, kind, title, SUBSTR(text, 1, 12000), COALESCE(OCTET_LENGTH(text), 0), preview, hash, source_app, copied_at, pinned_at, pixel_width, pixel_height
                     FROM clips
                     ORDER BY (pinned_at IS NOT NULL) DESC, COALESCE(pinned_at, copied_at) DESC LIMIT ?1"
                }
            };
            let mut stmt = self.conn.prepare(sql)?;
            let rows = stmt.query_map(params![cap], |r| self.row_to_clip(r))?;
            for row in rows {
                items.push(row?);
            }
            return Ok(items);
        }

        // Prefix + substring hybrid search: fast FTS5 + LIKE fallback for CJK/symbols
        let like_pat = format!("%{}%", trimmed);
        let fts_query = trimmed
            .split_whitespace()
            .map(|w| format!("\"{}\"*", w.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");

        let sql = "
            SELECT c.id, c.kind, c.title, SUBSTR(c.text, 1, 12000), COALESCE(OCTET_LENGTH(c.text), 0), c.preview, c.hash, c.source_app, c.copied_at, c.pinned_at, c.pixel_width, c.pixel_height
            FROM clips c
            WHERE (
                c.id IN (SELECT id FROM clips_fts WHERE clips_fts MATCH ?1)
                OR c.title LIKE ?2
                OR c.text LIKE ?2
                OR c.source_app LIKE ?2
                OR c.pinyin_index LIKE ?2
            )
            AND (
                ?3 = 'all'
                OR (?3 = 'pinned' AND c.pinned_at IS NOT NULL)
                OR (?3 = 'image' AND c.kind = 'image')
                OR (?3 = 'text' AND c.kind != 'image')
            )
            ORDER BY (c.pinned_at IS NOT NULL) DESC, COALESCE(c.pinned_at, c.copied_at) DESC
            LIMIT ?4
        ";
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![fts_query, like_pat, filter, cap], |r| {
            self.row_to_clip(r)
        })?;
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn toggle_pin(&mut self, id: &str) -> Result<Option<ClipItem>> {
        let current: Option<Option<i64>> = self
            .conn
            .query_row("SELECT pinned_at FROM clips WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        let Some(pinned) = current else {
            return Ok(None);
        };
        let next = if pinned.is_some() {
            None
        } else {
            Some(Utc::now().timestamp_millis())
        };
        self.conn.execute(
            "UPDATE clips SET pinned_at = ?1 WHERE id = ?2",
            params![next, id],
        )?;
        self.get_clip(id)
    }

    pub fn delete_clip(&mut self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM clips WHERE id = ?1", params![id])?;
        self.conn
            .execute("DELETE FROM clips_fts WHERE id = ?1", params![id])?;
        let _ = fs::remove_file(self.blob_path(id));
        let _ = fs::remove_file(self.thumb_path(id));
        Ok(())
    }

    pub fn clear_unpinned(&mut self) -> Result<usize> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM clips WHERE pinned_at IS NULL")?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        for id in &ids {
            self.delete_clip(id)?;
        }
        Ok(ids.len())
    }

    pub fn clip_counts(&self) -> Result<(usize, usize)> {
        let (unpinned, pinned): (i64, i64) = self.conn.query_row(
            "SELECT COALESCE(SUM(CASE WHEN pinned_at IS NULL THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN pinned_at IS NOT NULL THEN 1 ELSE 0 END), 0)
             FROM clips",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((unpinned.max(0) as usize, pinned.max(0) as usize))
    }

    pub fn prune_to_capacity(&mut self, max_history: usize) -> Result<usize> {
        let limit = max_history.clamp(30, 2000) as i64;
        let unpinned: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM clips WHERE pinned_at IS NULL",
            [],
            |r| r.get(0),
        )?;
        if unpinned <= limit {
            return Ok(0);
        }
        let excess = unpinned - limit;
        let mut stmt = self.conn.prepare(
            "SELECT id FROM clips WHERE pinned_at IS NULL ORDER BY copied_at ASC, rowid ASC LIMIT ?1",
        )?;
        let victims: Vec<String> = stmt
            .query_map(params![excess], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        for id in &victims {
            self.delete_clip(id)?;
        }
        Ok(victims.len())
    }

    fn enforce_capacity(&mut self, max_history: usize) -> Result<()> {
        let _ = self.prune_to_capacity(max_history)?;
        Ok(())
    }

    /* ---------------- STASH FILES ---------------- */
    pub fn add_stash_files(&mut self, paths: &[String]) -> Result<Vec<StashFile>> {
        let now = Utc::now().timestamp_millis();
        for p in paths {
            let trimmed = p.trim();
            if trimmed.is_empty() {
                continue;
            }
            let path = Path::new(trimmed);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| trimmed.to_string());
            let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let id = Uuid::new_v4().simple().to_string();
            self.conn.execute(
                "INSERT INTO stash_files (id, path, name, size_bytes, added_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(path) DO UPDATE SET name = excluded.name, size_bytes = excluded.size_bytes, added_at = excluded.added_at",
                params![id, trimmed, name, size_bytes as i64, now],
            )?;
        }
        self.list_stash_files()
    }

    pub fn list_stash_files(&self) -> Result<Vec<StashFile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, path, name, size_bytes, added_at FROM stash_files ORDER BY added_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let path: String = r.get(1)?;
            let exists = Path::new(&path).exists();
            let size_bytes: i64 = r.get(3)?;
            Ok(StashFile {
                id: r.get(0)?,
                path,
                name: r.get(2)?,
                size_bytes: size_bytes.max(0) as u64,
                added_at: r.get(4)?,
                exists,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn remove_stash_file(&mut self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM stash_files WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_stash_files(&mut self) -> Result<()> {
        self.conn.execute("DELETE FROM stash_files", [])?;
        Ok(())
    }

    /* ---------------- NOTES ---------------- */
    pub fn get_primary_note(&self) -> Result<NoteItem> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, content, updated_at FROM notes ORDER BY updated_at DESC LIMIT 1")?;
        let note = stmt
            .query_row([], |r| {
                Ok(NoteItem {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    content: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })
            .optional()?;
        Ok(note.unwrap_or(NoteItem {
            id: "default-scratchpad".to_string(),
            title: "随手便签".to_string(),
            content: String::new(),
            updated_at: Utc::now().timestamp_millis(),
        }))
    }

    pub fn save_note(&mut self, id: &str, title: &str, content: &str) -> Result<NoteItem> {
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT INTO notes (id, title, content, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET title = excluded.title, content = excluded.content, updated_at = excluded.updated_at",
            params![id, title, content, now],
        )?;
        Ok(NoteItem {
            id: id.to_string(),
            title: title.to_string(),
            content: content.to_string(),
            updated_at: now,
        })
    }

    /* ---------------- QUICK COMMANDS ---------------- */
    pub fn list_quick_commands(&self) -> Result<Vec<QuickCommand>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, command, kind, enabled FROM quick_commands ORDER BY sort_order ASC, rowid ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            let en: i64 = r.get(5)?;
            Ok(QuickCommand {
                id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                command: r.get(3)?,
                kind: r.get(4)?,
                enabled: en != 0,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn upsert_quick_command(&mut self, cmd: &QuickCommand) -> Result<Vec<QuickCommand>> {
        let id = if cmd.id.trim().is_empty() {
            Uuid::new_v4().simple().to_string()
        } else {
            cmd.id.clone()
        };
        self.conn.execute(
            "INSERT INTO quick_commands (id, name, description, command, kind, enabled, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 10)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description, command = excluded.command, kind = excluded.kind, enabled = excluded.enabled",
            params![id, cmd.name, cmd.description, cmd.command, cmd.kind, if cmd.enabled { 1 } else { 0 }],
        )?;
        self.list_quick_commands()
    }

    pub fn delete_quick_command(&mut self, id: &str) -> Result<Vec<QuickCommand>> {
        self.conn
            .execute("DELETE FROM quick_commands WHERE id = ?1", params![id])?;
        self.list_quick_commands()
    }

    fn row_to_clip(&self, r: &rusqlite::Row<'_>) -> rusqlite::Result<ClipItem> {
        let id: String = r.get(0)?;
        let kind_str: String = r.get(1)?;
        let kind = ClipKind::from_str_lossy(&kind_str);
        let thumbnail_data_url = if kind == ClipKind::Image {
            fs::read(self.thumb_path(&id)).ok().map(|bytes| {
                format!(
                    "data:image/png;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                )
            })
        } else {
            None
        };
        let text: Option<String> = r.get(3)?;
        let text_len = r.get::<_, i64>(4)?.max(0) as usize;
        Ok(ClipItem {
            id,
            kind,
            title: r.get(2)?,
            text,
            text_len,
            preview: r.get(5)?,
            hash: r.get(6)?,
            source_app: r.get(7)?,
            copied_at: r.get(8)?,
            pinned_at: r.get(9)?,
            pixel_width: r.get::<_, i64>(10)?.max(0) as u32,
            pixel_height: r.get::<_, i64>(11)?.max(0) as u32,
            thumbnail_data_url,
        })
    }

    fn blob_path(&self, id: &str) -> PathBuf {
        self.blobs_dir.join(format!("{}.blob", id))
    }

    fn thumb_path(&self, id: &str) -> PathBuf {
        self.thumbs_dir.join(format!("{}.png", id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ledge_test_{}_{}", name, Uuid::new_v4().simple()));
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn dedup_pin_and_pinyin_search() {
        let dir = temp_dir("clips");
        let mut db = LedgeDb::open(&dir).unwrap();
        let a = db.upsert_text_clip("剪贴板测试内容", "VS Code", 100).unwrap();
        let b = db.upsert_text_clip("剪贴板测试内容", "Chrome", 100).unwrap();
        assert_eq!(a.id, b.id);

        db.toggle_pin(&a.id).unwrap();
        let found = db.list_clips("jtb", "all", 20).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].is_pinned());

        let cleared = db.clear_unpinned().unwrap();
        assert_eq!(cleared, 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn dpapi_image_blob_notes_stash_and_commands_roundtrip() {
        let dir = temp_dir("full");
        let mut db = LedgeDb::open(&dir).unwrap();

        // 1. Create a tiny 4x4 PNG and verify DPAPI encrypted blob + thumbnail roundtrip
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([59, 130, 246, 255]));
        let mut png_buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png_buf, image::ImageFormat::Png)
            .unwrap();
        let png = png_buf.into_inner();

        let clip = db.upsert_image_clip(&png, 4, 4, "SnippingTool", 50).unwrap();
        assert_eq!(clip.kind, ClipKind::Image);
        assert!(clip.thumbnail_data_url.as_deref().unwrap_or("").starts_with("data:image/png;base64,"));
        let decoded = db.read_image_bytes(&clip.id).unwrap();
        assert_eq!(decoded, png);

        // 2. Notes save/load
        let saved_note = db.save_note("default-scratchpad", "随手便签", "Ledge 测试笔记").unwrap();
        assert_eq!(saved_note.content, "Ledge 测试笔记");
        assert_eq!(db.get_primary_note().unwrap().content, "Ledge 测试笔记");

        // 3. Stash files
        let sample_file = dir.join("hello.txt");
        fs::write(&sample_file, b"hello ledge").unwrap();
        let stashed = db
            .add_stash_files(&[sample_file.to_string_lossy().to_string()])
            .unwrap();
        assert_eq!(stashed.len(), 1);
        assert!(stashed[0].exists);
        assert_eq!(stashed[0].size_bytes, 11);

        // 4. Quick commands CRUD
        let cmds = db.list_quick_commands().unwrap();
        assert!(cmds.len() >= 3);
        let cmds2 = db
            .upsert_quick_command(&QuickCommand {
                id: "custom-1".to_string(),
                name: "测试指令".to_string(),
                description: "desc".to_string(),
                command: "echo ok".to_string(),
                kind: "shell".to_string(),
                enabled: true,
            })
            .unwrap();
        assert!(cmds2.iter().any(|c| c.id == "custom-1"));
        let cmds3 = db.delete_quick_command("custom-1").unwrap();
        assert!(!cmds3.iter().any(|c| c.id == "custom-1"));

        // 5. Delete cleans up encrypted blob & thumbnail
        db.delete_clip(&clip.id).unwrap();
        assert!(!dir.join("blobs").join(format!("{}.blob", clip.id)).exists());
        assert!(!dir.join("thumbs").join(format!("{}.png", clip.id)).exists());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn prune_to_capacity_removes_oldest_unpinned_and_keeps_pinned() {
        let dir = temp_dir("prune");
        let mut db = LedgeDb::open(&dir).unwrap();

        let mut ids = Vec::new();
        for i in 0..35 {
            let item = db
                .upsert_text_clip(&format!("clip-entry-{}", i), "TestApp", 500)
                .unwrap();
            ids.push(item.id);
        }
        // Pin the two oldest clips
        db.toggle_pin(&ids[0]).unwrap();
        db.toggle_pin(&ids[1]).unwrap();
        assert_eq!(db.clip_counts().unwrap(), (33, 2));

        // Prune to 30 unpinned clips -> 3 oldest unpinned (ids[2..5]) removed, pinned preserved
        let removed = db.prune_to_capacity(30).unwrap();
        assert_eq!(removed, 3);
        assert_eq!(db.clip_counts().unwrap(), (30, 2));
        assert!(db.get_clip(&ids[0]).unwrap().is_some());
        assert!(db.get_clip(&ids[1]).unwrap().is_some());
        assert!(db.get_clip(&ids[2]).unwrap().is_none());
        assert!(db.get_clip(&ids[4]).unwrap().is_none());
        assert!(db.get_clip(&ids[5]).unwrap().is_some());
        assert!(db.get_clip(&ids[34]).unwrap().is_some());

        // Pinning more than max_history must never break inserting new unpinned clips
        for id in &ids[5..35] {
            db.toggle_pin(id).unwrap();
        }
        assert_eq!(db.clip_counts().unwrap(), (0, 32));
        let fresh = db
            .upsert_text_clip("brand-new-after-pins", "TestApp", 30)
            .unwrap();
        assert!(db.get_clip(&fresh.id).unwrap().is_some());
        assert_eq!(db.clip_counts().unwrap(), (1, 32));

        let _ = fs::remove_dir_all(dir);
    }
}
