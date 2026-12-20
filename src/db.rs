use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use chrono::Local;
use regex::Regex;
use rusqlite::backup::Backup;
use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use serde_json::Value;

use crate::models::{
    AppError, GenreInfo, ItemPatch, ItemQuery, MediaItem, RatingBucket, StatsResponse, TagBucket,
    YearBucket, STATUSES, TYPES,
};

fn year_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(1[89]\d{2}|20\d{2})").expect("year regex"))
}

fn date_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(\d{4})[年/\-.](\d{1,2})(?:[月/\-.](\d{1,2}))?(?:[日\sT]+(\d{1,2}):(\d{1,2}))?")
            .expect("date regex")
    })
}

fn douban_link_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)douban\.com/(?:(?:book|movie|game)/)?(?:subject|game)/(\d+)")
            .expect("douban link regex")
    })
}

fn bgm_link_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:bgm\.tv|bangumi\.tv|chii\.in)/subject/(\d+)").expect("bgm link regex")
    })
}

pub fn now_iso() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn clean_text(s: &str, limit: usize) -> String {
    let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if limit == 0 {
        return trimmed.to_string();
    }
    trimmed.chars().take(limit).collect()
}

pub fn clean_tags(s: &str) -> String {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in s.split(|c: char| matches!(c, ',' | '，' | '、' | ';' | '；' | '|' | '/')) {
        let cleaned = part.trim().trim_start_matches('#').trim();
        if cleaned.is_empty() {
            continue;
        }
        let key = cleaned.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(cleaned.to_string());
            if out.len() >= 30 {
                break;
            }
        }
    }
    out.join(", ")
}

pub fn split_genres(s: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in s.split(|c: char| matches!(c, '/' | ',' | '，' | '、' | ';' | '；' | '|')) {
        let cleaned = part.trim().trim_start_matches('#').trim();
        if cleaned.is_empty() {
            continue;
        }
        let key = cleaned.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(cleaned.to_string());
        }
    }
    out
}

pub fn norm_year(s: &str) -> Option<i32> {
    let m = year_re().find(s)?;
    let y = m.as_str().parse::<i32>().ok()?;
    if (1800..=2100).contains(&y) {
        Some(y)
    } else {
        None
    }
}

pub fn norm_rating_str(s: &str) -> f64 {
    let raw = s.trim();
    if raw.is_empty() {
        return 0.0;
    }
    if raw.contains('★') || raw.contains('☆') {
        let full = raw.chars().filter(|&c| c == '★').count() as f64;
        let half = if raw.contains('½') { 0.5 } else { 0.0 };
        return (full + half).clamp(0.0, 5.0);
    }
    let lc = raw.to_ascii_lowercase();
    if raw.contains("力荐") || lc == "5" {
        return 5.0;
    }
    if raw.contains("推荐") {
        return 4.0;
    }
    if raw.contains("还行") {
        return 3.0;
    }
    if raw.contains("较差") {
        return 2.0;
    }
    if raw.contains("很差") {
        return 1.0;
    }
    let num_str: String = raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit() && *c != '.')
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if let Ok(mut v) = num_str.parse::<f64>() {
        if v <= 0.0 {
            return 0.0;
        }
        if v > 5.0 {
            v /= 2.0;
        }
        v = v.clamp(0.5, 5.0);
        return (v * 2.0).round() / 2.0;
    }
    0.0
}

pub fn norm_external_rating_str(s: &str) -> f64 {
    let raw = s.trim();
    if raw.is_empty() {
        return 0.0;
    }
    let num_str: String = raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit() && *c != '.')
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if let Ok(v) = num_str.parse::<f64>() {
        if v <= 0.0 {
            return 0.0;
        }
        let clamped = v.clamp(0.0, 10.0);
        return (clamped * 10.0).round() / 10.0;
    }
    0.0
}

pub fn norm_status(s: &str, default: &str) -> String {
    let raw = s.trim();
    if raw.is_empty() {
        return default.to_string();
    }
    let lc = raw.to_ascii_lowercase();
    if STATUSES.contains(&lc.as_str()) {
        return lc;
    }
    if raw.contains("想看")
        || raw.contains("想读")
        || raw.contains("想玩")
        || lc.contains("wish")
        || lc.contains("to-read")
        || lc.contains("watchlist")
        || lc.contains("plan")
    {
        return "wish".to_string();
    }
    if raw.contains("在看")
        || raw.contains("在读")
        || raw.contains("在玩")
        || lc.contains("doing")
        || lc.contains("currently")
        || lc.contains("watching")
        || lc.contains("reading")
        || lc.contains("playing")
    {
        return "doing".to_string();
    }
    if raw.contains("看过")
        || raw.contains("读过")
        || raw.contains("玩过")
        || raw.contains("已看")
        || raw.contains("已读")
        || raw.contains("通关")
        || lc.contains("done")
        || lc.contains("read")
        || lc.contains("watched")
        || lc.contains("collect")
        || lc.contains("completed")
    {
        return "done".to_string();
    }
    if raw.contains("搁置")
        || raw.contains("抛弃")
        || raw.contains("弃")
        || lc.contains("drop")
        || lc.contains("hold")
        || lc.contains("dnf")
    {
        return "dropped".to_string();
    }
    default.to_string()
}

pub fn norm_type(s: &str, default: &str) -> String {
    let raw = s.trim();
    if raw.is_empty() {
        return default.to_string();
    }
    let lc = raw.to_ascii_lowercase();
    if TYPES.contains(&lc.as_str()) {
        return lc;
    }
    if raw.contains("电影") || lc == "film" {
        return "movie".to_string();
    }
    if raw.contains("剧") || lc == "series" || lc == "drama" || lc == "show" {
        return "tv".to_string();
    }
    if raw.contains("动漫") || raw.contains("动画") || raw.contains("番") || lc == "animation" {
        return "anime".to_string();
    }
    if raw.contains("漫画") || lc == "comic" || lc == "comics" {
        return "manga".to_string();
    }
    if raw.contains("轻小说") || lc == "novel" || lc == "ln" || lc == "light_novel" {
        return "lightnovel".to_string();
    }
    if raw.contains("书") || raw.contains("读") || lc == "books" {
        return "book".to_string();
    }
    if raw.contains("游戏") || lc == "games" {
        return "game".to_string();
    }
    default.to_string()
}

pub fn norm_date(s: &str) -> String {
    let raw = s.trim();
    if raw.is_empty() {
        return String::new();
    }
    if let Some(caps) = date_re().captures(raw) {
        let y: u32 = caps.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let m: u32 = caps.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(1).clamp(1, 12);
        let d: u32 = caps.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(1).clamp(1, 31);
        if (1900..=2100).contains(&y) {
            if let (Some(hh), Some(mm)) = (caps.get(4), caps.get(5)) {
                let h: u32 = hh.as_str().parse().unwrap_or(0).min(23);
                let mi: u32 = mm.as_str().parse().unwrap_or(0).min(59);
                return format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}");
            }
            return format!("{y:04}-{m:02}-{d:02}");
        }
    }
    clean_text(raw, 32)
}

pub fn extract_source_from_link(link: &str) -> (String, String) {
    if let Some(caps) = douban_link_id_re().captures(link) {
        if let Some(id) = caps.get(1) {
            return ("douban".to_string(), id.as_str().to_string());
        }
    }
    if let Some(caps) = bgm_link_id_re().captures(link) {
        if let Some(id) = caps.get(1) {
            return ("bangumi".to_string(), id.as_str().to_string());
        }
    }
    (String::new(), String::new())
}

fn row_to_item(row: &Row<'_>) -> rusqlite::Result<MediaItem> {
    let tags: String = row.get("tags")?;
    let tag_list = tags
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    Ok(MediaItem {
        id: row.get("id")?,
        r#type: row.get("type")?,
        title: row.get("title")?,
        original_title: row.get("original_title")?,
        year: row.get("year")?,
        creator: row.get("creator")?,
        extra: row.get("extra")?,
        country: row.get("country")?,
        genres: row.get("genres")?,
        status: row.get("status")?,
        rating: row.get("rating")?,
        review: row.get("review")?,
        summary: row.get("summary")?,
        quote: row.get("quote")?,
        external_rating: row.get("external_rating")?,
        tags,
        cover: row.get("cover")?,
        link: row.get("link")?,
        source: row.get("source")?,
        source_id: row.get("source_id")?,
        watched_at: row.get("watched_at")?,
        favorite: row.get("favorite")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        tag_list,
    })
}

#[derive(Clone)]
pub struct Database {
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    genres_lock: Arc<Mutex<()>>,
}

impl Database {
    pub fn new(data_dir: PathBuf) -> Self {
        let db_path = data_dir.join("medialog.db");
        Self {
            data_dir,
            db_path,
            genres_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn connect(&self) -> Result<Connection, AppError> {
        fs::create_dir_all(&self.data_dir)?;
        let conn = Connection::open(&self.db_path)?;
        conn.busy_timeout(Duration::from_secs(15))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )?;
        Ok(conn)
    }

    pub fn migrate_legacy_data(&self, legacy_dir: Option<&Path>) {
        let Some(src_dir) = legacy_dir else {
            return;
        };
        let src_db = if src_dir.is_file() {
            src_dir.to_path_buf()
        } else {
            src_dir.join("medialog.db")
        };
        let src_parent = src_db.parent().unwrap_or(src_dir);
        if !src_db.is_file() {
            return;
        }
        if let (Ok(a), Ok(b)) = (src_db.canonicalize(), self.db_path.canonicalize()) {
            if a == b {
                return;
            }
        }

        let need_db_copy = if !self.db_path.is_file() {
            true
        } else if let Ok(conn) = Connection::open(&self.db_path) {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))
                .unwrap_or(0);
            count == 0
        } else {
            false
        };

        if need_db_copy {
            let _ = fs::create_dir_all(&self.data_dir);
            let tmp_db = self.data_dir.join("medialog.db.migrating");
            let _ = fs::remove_file(&tmp_db);
            if let (Ok(src_conn), Ok(mut dst_conn)) = (Connection::open(&src_db), Connection::open(&tmp_db)) {
                let copy_ok = Backup::new(&src_conn, &mut dst_conn)
                    .and_then(|backup| backup.run_to_completion(100, Duration::from_millis(10), None))
                    .is_ok();
                drop(dst_conn);
                drop(src_conn);
                if copy_ok {
                    let _ = fs::rename(&tmp_db, &self.db_path);
                } else {
                    let _ = fs::remove_file(&tmp_db);
                }
            }
        }

        // Copy genres.json if missing
        let src_genres = src_parent.join("genres.json");
        let dst_genres = self.data_dir.join("genres.json");
        if src_genres.is_file() && !dst_genres.is_file() {
            let _ = fs::copy(&src_genres, &dst_genres);
        }

        // Copy covers/* without overwriting
        let src_covers = src_parent.join("covers");
        let dst_covers = self.data_dir.join("covers");
        if src_covers.is_dir() {
            let _ = fs::create_dir_all(&dst_covers);
            if let Ok(entries) = fs::read_dir(&src_covers) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Some(name) = p.file_name() {
                            let target = dst_covers.join(name);
                            if !target.exists() {
                                let _ = fs::copy(&p, &target);
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn init_db(&self) -> Result<(), AppError> {
        let conn = self.connect()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                type TEXT NOT NULL DEFAULT 'movie',
                title TEXT NOT NULL,
                original_title TEXT NOT NULL DEFAULT '',
                year INTEGER,
                creator TEXT NOT NULL DEFAULT '',
                extra TEXT NOT NULL DEFAULT '',
                country TEXT NOT NULL DEFAULT '',
                genres TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'done',
                rating REAL NOT NULL DEFAULT 0,
                review TEXT NOT NULL DEFAULT '',
                summary TEXT NOT NULL DEFAULT '',
                quote TEXT NOT NULL DEFAULT '',
                external_rating REAL NOT NULL DEFAULT 0,
                tags TEXT NOT NULL DEFAULT '',
                cover TEXT NOT NULL DEFAULT '',
                link TEXT NOT NULL DEFAULT '',
                source TEXT NOT NULL DEFAULT 'manual',
                source_id TEXT NOT NULL DEFAULT '',
                watched_at TEXT NOT NULL DEFAULT '',
                favorite INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_items_type ON items(type);
            CREATE INDEX IF NOT EXISTS idx_items_status ON items(status);
            CREATE INDEX IF NOT EXISTS idx_items_updated ON items(updated_at);",
        )?;

        let mut stmt = conn.prepare("PRAGMA table_info(items)")?;
        let cols: HashSet<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .collect();
        if !cols.contains("summary") {
            conn.execute("ALTER TABLE items ADD COLUMN summary TEXT NOT NULL DEFAULT ''", [])?;
        }
        if !cols.contains("external_rating") {
            conn.execute(
                "ALTER TABLE items ADD COLUMN external_rating REAL NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(())
    }

    pub fn list_items(&self, q: &ItemQuery) -> Result<Vec<MediaItem>, AppError> {
        let conn = self.connect()?;
        let mut where_clauses = Vec::new();
        let mut bind_vals: Vec<SqlValue> = Vec::new();

        if let Some(ref t) = q.r#type {
            let t = t.trim();
            if !t.is_empty() && t != "all" {
                where_clauses.push("type = ?".to_string());
                bind_vals.push(SqlValue::Text(t.to_string()));
            }
        }
        if let Some(ref s) = q.status {
            let s = s.trim();
            if !s.is_empty() && s != "all" {
                where_clauses.push("status = ?".to_string());
                bind_vals.push(SqlValue::Text(s.to_string()));
            }
        }
        if let Some(ref fav) = q.favorite {
            let lc = fav.trim().to_ascii_lowercase();
            if matches!(lc.as_str(), "1" | "true" | "yes") {
                where_clauses.push("favorite = 1".to_string());
            }
        }
        if let Some(ref tag) = q.tag {
            let tag = tag.trim();
            if !tag.is_empty() {
                let pat = format!("%{tag}%");
                where_clauses.push("(tags LIKE ? OR genres LIKE ?)".to_string());
                bind_vals.push(SqlValue::Text(pat.clone()));
                bind_vals.push(SqlValue::Text(pat));
            }
        }
        if let Some(ref keyword) = q.q {
            let kw = keyword.trim();
            if !kw.is_empty() {
                let pat = format!("%{kw}%");
                where_clauses.push(
                    "(title LIKE ? OR original_title LIKE ? OR creator LIKE ? OR review LIKE ? OR summary LIKE ? OR quote LIKE ? OR tags LIKE ? OR genres LIKE ?)"
                        .to_string(),
                );
                for _ in 0..8 {
                    bind_vals.push(SqlValue::Text(pat.clone()));
                }
            }
        }

        let order_by = match q.sort.as_deref().unwrap_or("updated") {
            "rating" => "rating DESC, external_rating DESC, updated_at DESC",
            "year" => "COALESCE(year, 0) DESC, updated_at DESC",
            "watched" => "CASE WHEN watched_at = '' THEN '0000' ELSE watched_at END DESC, updated_at DESC",
            "title" => "title COLLATE NOCASE ASC, id DESC",
            "created" => "created_at DESC, id DESC",
            _ => "updated_at DESC, id DESC",
        };

        let mut sql = String::from("SELECT * FROM items");
        if !where_clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&where_clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY ");
        sql.push_str(order_by);
        if let Some(limit) = q.limit {
            if limit > 0 {
                sql.push_str(&format!(" LIMIT {limit}"));
            }
        }

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(bind_vals), row_to_item)?;
        let mut items = Vec::new();
        for item in rows {
            items.push(item?);
        }
        Ok(items)
    }

    pub fn get_item(&self, id: i64) -> Result<Option<MediaItem>, AppError> {
        let conn = self.connect()?;
        let item = conn
            .query_row("SELECT * FROM items WHERE id = ?1", params![id], row_to_item)
            .optional()?;
        Ok(item)
    }

    pub fn insert_item(&self, patch: &ItemPatch) -> Result<MediaItem, AppError> {
        let title = clean_text(patch.title.as_deref().unwrap_or(""), 240);
        if title.is_empty() {
            return Err(AppError::bad_request("作品标题不能为空"));
        }
        let item_type = norm_type(patch.r#type.as_deref().unwrap_or("movie"), "movie");
        let original_title = clean_text(patch.original_title.as_deref().unwrap_or(""), 240);
        let year = patch
            .year
            .as_ref()
            .and_then(|v| norm_year(&ItemPatch::value_to_string(v)));
        let creator = clean_text(patch.creator.as_deref().unwrap_or(""), 200);
        let extra = clean_text(patch.extra.as_deref().unwrap_or(""), 200);
        let country = clean_text(patch.country.as_deref().unwrap_or(""), 120);
        let genres = clean_tags(patch.genres.as_deref().unwrap_or(""));
        let status = norm_status(patch.status.as_deref().unwrap_or("done"), "done");
        let rating = patch
            .rating
            .as_ref()
            .map(|v| norm_rating_str(&ItemPatch::value_to_string(v)))
            .unwrap_or(0.0);
        let review = clean_text(patch.review.as_deref().unwrap_or(""), 20_000);
        let summary = clean_text(patch.summary.as_deref().unwrap_or(""), 8_000);
        let quote = clean_text(patch.quote.as_deref().unwrap_or(""), 4_000);
        let external_rating = patch
            .external_rating
            .as_ref()
            .map(|v| norm_external_rating_str(&ItemPatch::value_to_string(v)))
            .unwrap_or(0.0);
        let tags = clean_tags(patch.tags.as_deref().unwrap_or(""));
        let cover = clean_text(patch.cover.as_deref().unwrap_or(""), 1000);
        let link = clean_text(patch.link.as_deref().unwrap_or(""), 1000);

        let mut source = clean_text(patch.source.as_deref().unwrap_or("manual"), 40);
        let mut source_id = clean_text(patch.source_id.as_deref().unwrap_or(""), 120);
        if source_id.is_empty() && !link.is_empty() {
            let (inferred_src, inferred_id) = extract_source_from_link(&link);
            if !inferred_id.is_empty() {
                if source.is_empty() || source == "manual" {
                    source = inferred_src;
                }
                source_id = inferred_id;
            }
        }
        if source.is_empty() {
            source = "manual".to_string();
        }

        let now = now_iso();
        let watched_at = {
            let raw = patch.watched_at.as_deref().unwrap_or("");
            let d = norm_date(raw);
            if d.is_empty() {
                now.chars().take(16).collect()
            } else {
                d
            }
        };
        let favorite = patch.favorite_value().unwrap_or(0);

        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO items (
                type, title, original_title, year, creator, extra, country, genres,
                status, rating, review, summary, quote, external_rating, tags,
                cover, link, source, source_id, watched_at, favorite, created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23
            )",
            params![
                item_type,
                title,
                original_title,
                year,
                creator,
                extra,
                country,
                genres,
                status,
                rating,
                review,
                summary,
                quote,
                external_rating,
                tags,
                cover,
                link,
                source,
                source_id,
                watched_at,
                favorite,
                now,
                now,
            ],
        )?;
        let id = conn.last_insert_rowid();
        self.get_item(id)?
            .ok_or_else(|| AppError::internal("新建记录后读取失败"))
    }

    pub fn update_item(&self, id: i64, patch: &ItemPatch) -> Result<Option<MediaItem>, AppError> {
        let Some(existing) = self.get_item(id)? else {
            return Ok(None);
        };

        let item_type = patch
            .r#type
            .as_deref()
            .map(|s| norm_type(s, &existing.r#type))
            .unwrap_or(existing.r#type);
        let title = match patch.title.as_deref() {
            Some(s) => {
                let c = clean_text(s, 240);
                if c.is_empty() {
                    return Err(AppError::bad_request("作品标题不能为空"));
                }
                c
            }
            None => existing.title,
        };
        let original_title = patch
            .original_title
            .as_deref()
            .map(|s| clean_text(s, 240))
            .unwrap_or(existing.original_title);
        let year = match &patch.year {
            Some(Value::Null) => None,
            Some(v) => {
                let s = ItemPatch::value_to_string(v);
                if s.trim().is_empty() {
                    None
                } else {
                    norm_year(&s)
                }
            }
            None => existing.year,
        };
        let creator = patch
            .creator
            .as_deref()
            .map(|s| clean_text(s, 200))
            .unwrap_or(existing.creator);
        let extra = patch
            .extra
            .as_deref()
            .map(|s| clean_text(s, 200))
            .unwrap_or(existing.extra);
        let country = patch
            .country
            .as_deref()
            .map(|s| clean_text(s, 120))
            .unwrap_or(existing.country);
        let genres = patch
            .genres
            .as_deref()
            .map(clean_tags)
            .unwrap_or(existing.genres);
        let status = patch
            .status
            .as_deref()
            .map(|s| norm_status(s, &existing.status))
            .unwrap_or(existing.status);
        let rating = patch
            .rating
            .as_ref()
            .map(|v| norm_rating_str(&ItemPatch::value_to_string(v)))
            .unwrap_or(existing.rating);
        let review = patch
            .review
            .as_deref()
            .map(|s| clean_text(s, 20_000))
            .unwrap_or(existing.review);
        let summary = patch
            .summary
            .as_deref()
            .map(|s| clean_text(s, 8_000))
            .unwrap_or(existing.summary);
        let quote = patch
            .quote
            .as_deref()
            .map(|s| clean_text(s, 4_000))
            .unwrap_or(existing.quote);
        let external_rating = patch
            .external_rating
            .as_ref()
            .map(|v| norm_external_rating_str(&ItemPatch::value_to_string(v)))
            .unwrap_or(existing.external_rating);
        let tags = patch
            .tags
            .as_deref()
            .map(clean_tags)
            .unwrap_or(existing.tags);
        let cover = patch
            .cover
            .as_deref()
            .map(|s| clean_text(s, 1000))
            .unwrap_or(existing.cover);
        let link = patch
            .link
            .as_deref()
            .map(|s| clean_text(s, 1000))
            .unwrap_or(existing.link);
        let mut source = patch
            .source
            .as_deref()
            .map(|s| clean_text(s, 40))
            .unwrap_or(existing.source);
        let mut source_id = patch
            .source_id
            .as_deref()
            .map(|s| clean_text(s, 120))
            .unwrap_or(existing.source_id);
        if source_id.is_empty() && !link.is_empty() {
            let (inferred_src, inferred_id) = extract_source_from_link(&link);
            if !inferred_id.is_empty() {
                if source.is_empty() || source == "manual" {
                    source = inferred_src;
                }
                source_id = inferred_id;
            }
        }
        let watched_at = patch
            .watched_at
            .as_deref()
            .map(norm_date)
            .unwrap_or(existing.watched_at);
        let favorite = patch.favorite_value().unwrap_or(existing.favorite);
        let now = now_iso();

        let conn = self.connect()?;
        conn.execute(
            "UPDATE items SET
                type = ?1, title = ?2, original_title = ?3, year = ?4, creator = ?5,
                extra = ?6, country = ?7, genres = ?8, status = ?9, rating = ?10,
                review = ?11, summary = ?12, quote = ?13, external_rating = ?14,
                tags = ?15, cover = ?16, link = ?17, source = ?18, source_id = ?19,
                watched_at = ?20, favorite = ?21, updated_at = ?22
            WHERE id = ?23",
            params![
                item_type,
                title,
                original_title,
                year,
                creator,
                extra,
                country,
                genres,
                status,
                rating,
                review,
                summary,
                quote,
                external_rating,
                tags,
                cover,
                link,
                source,
                source_id,
                watched_at,
                favorite,
                now,
                id,
            ],
        )?;
        self.get_item(id)
    }

    pub fn delete_item(&self, id: i64) -> Result<bool, AppError> {
        let conn = self.connect()?;
        let affected = conn.execute("DELETE FROM items WHERE id = ?1", params![id])?;
        Ok(affected > 0)
    }

    fn genres_file_path(&self) -> PathBuf {
        self.data_dir.join("genres.json")
    }

    fn read_genre_presets_unlocked(&self) -> Vec<String> {
        let path = self.genres_file_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Vec::new();
        };
        let Ok(list) = serde_json::from_str::<Vec<String>>(&content) else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        list.into_iter()
            .map(|s| clean_text(&s, 40))
            .filter(|s| !s.is_empty() && seen.insert(s.to_ascii_lowercase()))
            .collect()
    }

    fn write_genre_presets_unlocked(&self, presets: &[String]) -> Result<(), AppError> {
        fs::create_dir_all(&self.data_dir)?;
        let path = self.genres_file_path();
        let tmp = self.data_dir.join("genres.json.tmp");
        let json_str = serde_json::to_string_pretty(presets)?;
        fs::write(&tmp, json_str)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn list_genres(&self) -> Result<Vec<GenreInfo>, AppError> {
        let _guard = self.genres_lock.lock().unwrap_or_else(|e| e.into_inner());
        let presets = self.read_genre_presets_unlocked();
        let preset_set: HashSet<String> = presets.iter().map(|s| s.to_ascii_lowercase()).collect();

        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT genres FROM items WHERE genres != ''")?;
        let mut counts: HashMap<String, (String, usize)> = HashMap::new();
        for p in &presets {
            counts.insert(p.to_ascii_lowercase(), (p.clone(), 0));
        }

        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for row in rows.flatten() {
            for g in split_genres(&row) {
                let key = g.to_ascii_lowercase();
                let entry = counts.entry(key).or_insert_with(|| (g.clone(), 0));
                entry.1 += 1;
            }
        }

        let mut list: Vec<GenreInfo> = counts
            .into_iter()
            .map(|(key, (name, count))| GenreInfo {
                name,
                count,
                preset: preset_set.contains(&key),
            })
            .collect();
        list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        Ok(list)
    }

    pub fn add_genre(&self, name: &str) -> Result<String, AppError> {
        let cleaned = clean_text(name.trim_start_matches('#'), 40);
        if cleaned.is_empty() {
            return Err(AppError::bad_request("题材名称不能为空"));
        }
        let _guard = self.genres_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut presets = self.read_genre_presets_unlocked();
        if !presets.iter().any(|p| p.eq_ignore_ascii_case(&cleaned)) {
            presets.push(cleaned.clone());
            self.write_genre_presets_unlocked(&presets)?;
        }
        Ok(cleaned)
    }

    pub fn rename_genre(&self, old: &str, new: &str) -> Result<usize, AppError> {
        let old_c = clean_text(old.trim_start_matches('#'), 40);
        let new_c = clean_text(new.trim_start_matches('#'), 40);
        if old_c.is_empty() || new_c.is_empty() {
            return Err(AppError::bad_request("原题材名和新题材名不能为空"));
        }
        let _guard = self.genres_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut presets = self.read_genre_presets_unlocked();
        let mut replaced_preset = false;
        for p in &mut presets {
            if p.eq_ignore_ascii_case(&old_c) {
                *p = new_c.clone();
                replaced_preset = true;
            }
        }
        if replaced_preset {
            let mut seen = HashSet::new();
            presets.retain(|p| seen.insert(p.to_ascii_lowercase()));
            self.write_genre_presets_unlocked(&presets)?;
        }

        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT id, genres FROM items WHERE genres != ''")?;
        let pairs: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(Result::ok)
            .collect();
        drop(stmt);

        let now = now_iso();
        let mut updated_count = 0;
        for (id, genres_str) in pairs {
            let parts = split_genres(&genres_str);
            if !parts.iter().any(|g| g.eq_ignore_ascii_case(&old_c)) {
                continue;
            }
            let mapped: Vec<String> = parts
                .into_iter()
                .map(|g| {
                    if g.eq_ignore_ascii_case(&old_c) {
                        new_c.clone()
                    } else {
                        g
                    }
                })
                .collect();
            let joined = clean_tags(&mapped.join(", "));
            conn.execute(
                "UPDATE items SET genres = ?1, updated_at = ?2 WHERE id = ?3",
                params![joined, now, id],
            )?;
            updated_count += 1;
        }
        Ok(updated_count)
    }

    pub fn delete_genre(&self, name: &str) -> Result<usize, AppError> {
        let cleaned = clean_text(name.trim_start_matches('#'), 40);
        if cleaned.is_empty() {
            return Err(AppError::bad_request("题材名称不能为空"));
        }
        let _guard = self.genres_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut presets = self.read_genre_presets_unlocked();
        presets.retain(|p| !p.eq_ignore_ascii_case(&cleaned));
        self.write_genre_presets_unlocked(&presets)?;

        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT genres FROM items WHERE genres != ''")?;
        let mut still_used = 0;
        for row in stmt.query_map([], |r| r.get::<_, String>(0))?.flatten() {
            if split_genres(&row)
                .iter()
                .any(|g| g.eq_ignore_ascii_case(&cleaned))
            {
                still_used += 1;
            }
        }
        Ok(still_used)
    }

    pub fn compute_stats(&self) -> Result<StatsResponse, AppError> {
        let items = self.list_items(&ItemQuery::default())?;
        let mut by_type: BTreeMap<String, usize> =
            TYPES.iter().map(|&t| (t.to_string(), 0)).collect();
        let mut by_status: BTreeMap<String, usize> =
            STATUSES.iter().map(|&s| (s.to_string(), 0)).collect();

        let mut rated = 0usize;
        let mut rating_sum = 0.0f64;
        let mut review_chars = 0usize;
        let mut favorites = 0usize;
        let mut rating_map: BTreeMap<i32, usize> = BTreeMap::new();
        let mut year_map: BTreeMap<String, usize> = BTreeMap::new();
        let mut tag_map: HashMap<String, usize> = HashMap::new();

        for item in &items {
            *by_type.entry(item.r#type.clone()).or_insert(0) += 1;
            *by_status.entry(item.status.clone()).or_insert(0) += 1;
            if item.rating > 0.0 {
                rated += 1;
                rating_sum += item.rating;
                let bucket = (item.rating * 2.0).round() as i32;
                *rating_map.entry(bucket).or_insert(0) += 1;
            }
            review_chars += item.review.chars().count();
            if item.favorite != 0 {
                favorites += 1;
            }
            let year_key = if item.watched_at.len() >= 4 {
                item.watched_at[..4].to_string()
            } else if let Some(y) = item.year {
                y.to_string()
            } else {
                String::new()
            };
            if !year_key.is_empty() && year_key.chars().all(|c| c.is_ascii_digit()) {
                *year_map.entry(year_key).or_insert(0) += 1;
            }
            for t in &item.tag_list {
                *tag_map.entry(t.clone()).or_insert(0) += 1;
            }
            for g in split_genres(&item.genres) {
                *tag_map.entry(g).or_insert(0) += 1;
            }
        }

        let average_rating = if rated > 0 {
            ((rating_sum / rated as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };

        let mut rating_dist = Vec::new();
        for step in (1..=10).rev() {
            let r = step as f64 / 2.0;
            rating_dist.push(RatingBucket {
                rating: r,
                count: *rating_map.get(&step).unwrap_or(&0),
            });
        }

        let mut years: Vec<YearBucket> = year_map
            .into_iter()
            .map(|(year, count)| YearBucket { year, count })
            .collect();
        years.sort_by(|a, b| b.year.cmp(&a.year));
        years.truncate(12);

        let mut top_tags: Vec<TagBucket> = tag_map
            .into_iter()
            .map(|(tag, count)| TagBucket { tag, count })
            .collect();
        top_tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
        top_tags.truncate(24);

        Ok(StatsResponse {
            total: items.len(),
            by_type,
            by_status,
            rated,
            average_rating,
            review_chars,
            favorites,
            rating_dist,
            years,
            top_tags,
        })
    }

    pub fn seed_demo(&self) -> Result<usize, AppError> {
        let existing: HashSet<String> = self
            .list_items(&ItemQuery::default())?
            .into_iter()
            .map(|i| i.title)
            .collect();

        let demos = vec![
            ItemPatch {
                r#type: Some("movie".into()),
                title: Some("一一".into()),
                original_title: Some("Yi Yi".into()),
                year: Some(Value::from(2000)),
                creator: Some("杨德昌".into()),
                extra: Some("173分钟".into()),
                country: Some("中国台湾 / 日本".into()),
                genres: Some("剧情, 家庭".into()),
                status: Some("done".into()),
                rating: Some(Value::from(5.0)),
                external_rating: Some(Value::from(9.1)),
                review: Some("我们只能看到一半的事情，电影却让人多活了两三倍的人生。".into()),
                quote: Some("爸比，你看到的我看不到，我看到的你也看不到，那我们怎么知道呢？".into()),
                summary: Some("台北中产家庭简南俊一家三代在婚礼与葬礼之间经历的平凡与波澜。".into()),
                tags: Some("华语经典, 年度十佳".into()),
                favorite: Some(Value::from(1)),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("movie".into()),
                title: Some("花样年华".into()),
                original_title: Some("In the Mood for Love".into()),
                year: Some(Value::from(2000)),
                creator: Some("王家卫".into()),
                extra: Some("98分钟".into()),
                country: Some("中国香港".into()),
                genres: Some("剧情, 爱情".into()),
                status: Some("done".into()),
                rating: Some(Value::from(4.5)),
                external_rating: Some(Value::from(8.8)),
                review: Some("旗袍、雨夜、面摊与克制的眼神，每一帧都像泛黄胶片。".into()),
                quote: Some("如果多一张船票，你会不会跟我一起走？".into()),
                tags: Some("港片, 氛围感".into()),
                favorite: Some(Value::from(1)),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("tv".into()),
                title: Some("漫长的季节".into()),
                original_title: Some("The Long Season".into()),
                year: Some(Value::from(2023)),
                creator: Some("辛爽".into()),
                extra: Some("12集".into()),
                country: Some("中国大陆".into()),
                genres: Some("剧情, 悬疑".into()),
                status: Some("done".into()),
                rating: Some(Value::from(5.0)),
                external_rating: Some(Value::from(9.4)),
                review: Some("三段时空交错，把东北工业时代的落幕写成了挽歌。".into()),
                quote: Some("往前看，别回头。".into()),
                tags: Some("国产神剧, 悬疑".into()),
                favorite: Some(Value::from(1)),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("anime".into()),
                title: Some("葬送的芙莉莲".into()),
                original_title: Some("葬送のフリーレン".into()),
                year: Some(Value::from(2023)),
                creator: Some("MADHOUSE".into()),
                extra: Some("28集".into()),
                country: Some("日本".into()),
                genres: Some("奇幻, 冒险, 治愈".into()),
                status: Some("done".into()),
                rating: Some(Value::from(5.0)),
                external_rating: Some(Value::from(9.5)),
                review: Some("从打倒魔王之后开始的旅程，温柔地讨论时间与怀念。".into()),
                quote: Some("如果是勇者辛美尔的话，他一定会这么做的。".into()),
                tags: Some("年度番剧, 治愈".into()),
                favorite: Some(Value::from(1)),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("manga".into()),
                title: Some("迷宫饭".into()),
                original_title: Some("ダンジョン飯".into()),
                year: Some(Value::from(2014)),
                creator: Some("九井谅子".into()),
                extra: Some("全14卷".into()),
                country: Some("日本".into()),
                genres: Some("奇幻, 美食, 冒险".into()),
                status: Some("done".into()),
                rating: Some(Value::from(5.0)),
                external_rating: Some(Value::from(9.4)),
                review: Some("以料理魔物为切入点，构筑了极其严密的地下城生态系。".into()),
                tags: Some("神收尾, 世界观".into()),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("lightnovel".into()),
                title: Some("狼与香辛料".into()),
                original_title: Some("狼と香辛料".into()),
                year: Some(Value::from(2006)),
                creator: Some("支仓冻砂".into()),
                extra: Some("电击文库".into()),
                country: Some("日本".into()),
                genres: Some("奇幻, 旅行, 商战".into()),
                status: Some("doing".into()),
                rating: Some(Value::from(4.5)),
                external_rating: Some(Value::from(8.9)),
                review: Some("行商与贤狼的公路物语，对话机锋百出。".into()),
                tags: Some("公路片, 轻小说经典".into()),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("book".into()),
                title: Some("百年孤独".into()),
                original_title: Some("Cien años de soledad".into()),
                year: Some(Value::from(1967)),
                creator: Some("加西亚·马尔克斯".into()),
                extra: Some("南海出版公司 · 360页".into()),
                country: Some("哥伦比亚".into()),
                genres: Some("魔幻现实主义, 文学".into()),
                status: Some("done".into()),
                rating: Some(Value::from(5.0)),
                external_rating: Some(Value::from(9.3)),
                review: Some("马孔多七代人的宿命循环，语言如洪水般沛然莫御。".into()),
                quote: Some("多年以后，面对行刑队，奥雷里亚诺·布恩迪亚上校将会回想起父亲带他去见识冰块的那个遥远的下午。".into()),
                tags: Some("诺贝尔文学奖, 必读".into()),
                favorite: Some(Value::from(1)),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("book".into()),
                title: Some("看不见的城市".into()),
                original_title: Some("Le città invisibili".into()),
                year: Some(Value::from(1972)),
                creator: Some("伊塔洛·卡尔维诺".into()),
                extra: Some("译林出版社 · 180页".into()),
                country: Some("意大利".into()),
                genres: Some("文学, 幻想".into()),
                status: Some("wish".into()),
                rating: Some(Value::from(0.0)),
                external_rating: Some(Value::from(8.8)),
                summary: Some("马可·波罗向忽必烈汗讲述五十五座由记忆与欲望构筑的城市。".into()),
                tags: Some("待读书单".into()),
                ..Default::default()
            },
            ItemPatch {
                r#type: Some("game".into()),
                title: Some("塞尔达传说：旷野之息".into()),
                original_title: Some("The Legend of Zelda: Breath of the Wild".into()),
                year: Some(Value::from(2017)),
                creator: Some("Nintendo EPD".into()),
                extra: Some("Nintendo Switch".into()),
                country: Some("日本".into()),
                genres: Some("开放世界, 冒险".into()),
                status: Some("done".into()),
                rating: Some(Value::from(5.0)),
                external_rating: Some(Value::from(9.7)),
                review: Some("走出复苏神庙俯瞰海拉鲁的那一刻，重新定义了开放世界的自由。".into()),
                tags: Some("任天堂, 开放世界".into()),
                favorite: Some(Value::from(1)),
                ..Default::default()
            },
        ];

        let mut inserted = 0;
        for patch in demos {
            if let Some(ref title) = patch.title {
                if !existing.contains(title) {
                    self.insert_item(&patch)?;
                    inserted += 1;
                }
            }
        }
        Ok(inserted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (Database, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "medialog_rs_test_{}_{}",
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let db = Database::new(dir.clone());
        db.init_db().expect("init_db");
        (db, dir)
    }

    #[test]
    fn test_normalizers() {
        assert_eq!(norm_year("上映于 2023-05"), Some(2023));
        assert_eq!(norm_rating_str("力荐"), 5.0);
        assert_eq!(norm_rating_str("9.0"), 4.5);
        assert_eq!(norm_rating_str("★★★★½"), 4.5);
        assert_eq!(norm_external_rating_str("9.35分"), 9.4);
        assert_eq!(norm_status("想读", "done"), "wish");
        assert_eq!(norm_date("2024年3月5日 19:08"), "2024-03-05T19:08");
        assert_eq!(clean_tags("#科幻, 悬疑，科幻 / 剧情"), "科幻, 悬疑, 剧情");
    }

    #[test]
    fn test_crud_genres_stats_and_demo() {
        let (db, dir) = temp_db();
        let added = db.seed_demo().expect("seed_demo");
        assert_eq!(added, 9);
        assert_eq!(db.seed_demo().expect("seed_demo idempotent"), 0);

        db.add_genre("赛博朋克").expect("add_genre");
        let renamed = db.rename_genre("奇幻", "幻想").expect("rename_genre");
        assert!(renamed >= 2);

        let stats = db.compute_stats().expect("stats");
        assert_eq!(stats.total, 9);
        assert!(stats.average_rating > 4.5);

        let created = db
            .insert_item(&ItemPatch {
                r#type: Some("movie".into()),
                title: Some("星际穿越".into()),
                year: Some(Value::from(2014)),
                rating: Some(Value::from(5.0)),
                ..Default::default()
            })
            .expect("insert");
        assert_eq!(created.title, "星际穿越");

        let updated = db
            .update_item(
                created.id,
                &ItemPatch {
                    favorite: Some(Value::from(1)),
                    ..Default::default()
                },
            )
            .expect("update")
            .expect("exists");
        assert_eq!(updated.favorite, 1);
        assert!(db.delete_item(created.id).expect("delete"));

        let _ = fs::remove_dir_all(dir);
    }
}
