use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;
use reqwest::header::{ACCEPT, CONTENT_TYPE, REFERER, USER_AGENT};
use reqwest::Client;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use tokio::sync::Mutex;
use url::Url;

use crate::db::{clean_tags, clean_text, norm_external_rating_str, norm_year, Database};
use crate::models::{
    AppError, EnrichDetail, EnrichResponse, ItemPatch, ItemQuery, MediaItem, SearchResponse,
    SearchResult,
};

const DOUBAN_THROTTLE: Duration = Duration::from_millis(500);
const BGM_THROTTLE: Duration = Duration::from_millis(700);
const CACHE_TTL: Duration = Duration::from_secs(600);
const COVER_MAX_BYTES: usize = 8 * 1024 * 1024;
const BGM_BASE_URL: &str = "https://api.bgm.tv";
const BGM_USER_AGENT: &str = "MediaLog/2.0 (personal local media log)";
const DOUBAN_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

const COVER_ALLOWED_DOMAINS: &[&str] = &["douban.com", "doubanio.com", "bgm.tv", "bangumi.tv"];
const COVER_CACHE_EXTS: &[(&str, &str)] = &[
    ("jpg", "image/jpeg"),
    ("png", "image/png"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
];

const BGM_IGNORE_TAGS: &[&str] = &[
    "tv", "ova", "oad", "web", "剧场版", "日本", "中国", "美国", "原创", "漫改", "轻改",
    "小说改", "游戏改", "漫画改", "漫画", "轻小说", "小说", "动画", "新番", "补番", "完结",
    "连载", "连载中", "已完结", "短篇", "泡面番", "国创", "国漫", "日漫", "美漫", "经典",
    "神作", "佳作", "想看", "在看", "看过",
];

fn subtitle_sep_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[:：\s·\-—]+").expect("subtitle regex"))
}

fn douban_subject_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:https?://)?(?:(book|movie|www)\.)?douban\.com/(?:(book|movie|game)/)?subject/(\d+)")
            .expect("douban subject regex")
    })
}

fn douban_game_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:https?://)?(?:www\.)?douban\.com/game/(\d+)")
            .expect("douban game regex")
    })
}

fn bgm_subject_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:https?://)?(?:bgm\.tv|bangumi\.tv|chii\.in)/subject/(\d+)")
            .expect("bgm subject regex")
    })
}

fn sha1_hex(input: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn is_allowed_cover_host(host: &str) -> bool {
    let host_lc = host.trim_end_matches('.').to_ascii_lowercase();
    COVER_ALLOWED_DOMAINS
        .iter()
        .any(|d| host_lc == *d || host_lc.ends_with(&format!(".{d}")))
}

fn ext_from_content_type(ct: &str) -> &'static str {
    let main = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match main.as_str() {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    }
}

fn simplify_query(query: &str) -> Option<String> {
    let q = query.trim();
    let m = subtitle_sep_re().find(q)?;
    let prefix = q[..m.start()].trim();
    if prefix.chars().count() >= 2 && prefix != q {
        Some(prefix.to_string())
    } else {
        None
    }
}

fn norm_title_for_match(title: &str) -> String {
    title
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_ascii_punctuation())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn is_bgm_kind(kind: &str) -> bool {
    matches!(kind, "anime" | "manga" | "lightnovel")
}

fn douban_host_for_kind(kind: &str) -> &'static str {
    match kind {
        "book" | "manga" | "lightnovel" => "book.douban.com",
        _ => "movie.douban.com",
    }
}

fn douban_search_type(kind: &str) -> &'static str {
    match kind {
        "game" => "game",
        "book" | "manga" | "lightnovel" => "book",
        _ => "movie",
    }
}

fn douban_api_kinds(kind: &str, media: Option<&str>) -> Vec<&'static str> {
    if let Some(m) = media.map(|s| s.trim().to_ascii_lowercase()) {
        match m.as_str() {
            "movie" => return vec!["movie"],
            "tv" => return vec!["tv"],
            "book" => return vec!["book"],
            "game" => return vec!["game"],
            _ => {}
        }
    }
    match kind {
        "book" | "manga" | "lightnovel" => vec!["book"],
        "game" => vec!["game"],
        "tv" => vec!["tv", "movie"],
        "anime" => vec!["movie", "tv"],
        _ => vec!["movie", "tv"],
    }
}

fn value_str(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => clean_text(s, 0),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn value_nested_str(v: &Value, path: &[&str]) -> String {
    let mut cur = v;
    for key in path {
        match cur.get(*key) {
            Some(next) => cur = next,
            None => return String::new(),
        }
    }
    match cur {
        Value::String(s) => clean_text(s, 0),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn extract_douban_names(arr: Option<&Value>, limit: usize) -> String {
    let Some(Value::Array(items)) = arr else {
        return String::new();
    };
    let names: Vec<String> = items
        .iter()
        .filter_map(|item| {
            let name = match item {
                Value::String(s) => clean_text(s, 100),
                Value::Object(_) => value_str(item, "name"),
                _ => String::new(),
            };
            if name.is_empty() { None } else { Some(name) }
        })
        .take(limit)
        .collect();
    names.join(" / ")
}

fn extract_douban_cover(v: &Value) -> String {
    for path in [
        &["pic", "large"][..],
        &["pic", "normal"][..],
        &["cover", "url"][..],
        &["cover_url"][..],
    ] {
        let s = value_nested_str(v, path);
        if !s.is_empty() {
            return s;
        }
    }
    value_str(v, "img")
}

fn bgm_infobox_values(infobox: Option<&Value>, target_keys: &[&str]) -> Vec<String> {
    let Some(Value::Array(entries)) = infobox else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries {
        let key = value_str(entry, "key");
        if !target_keys.contains(&key.as_str()) {
            continue;
        }
        match entry.get("value") {
            Some(Value::String(s)) => {
                let c = clean_text(s, 200);
                if !c.is_empty() {
                    out.push(c);
                }
            }
            Some(Value::Number(n)) => out.push(n.to_string()),
            Some(Value::Array(arr)) => {
                for item in arr {
                    let s = match item {
                        Value::String(s) => clean_text(s, 120),
                        Value::Object(_) => value_str(item, "v"),
                        _ => String::new(),
                    };
                    if !s.is_empty() {
                        out.push(s);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn bgm_tag_names(v: &Value) -> Vec<String> {
    let Some(Value::Array(tags)) = v.get("tags") else {
        return Vec::new();
    };
    tags.iter()
        .filter_map(|t| {
            let name = match t {
                Value::String(s) => clean_text(s, 60),
                Value::Object(_) => value_str(t, "name"),
                _ => String::new(),
            };
            if name.is_empty() { None } else { Some(name) }
        })
        .collect()
}

fn bgm_kind_matches_tags(kind: &str, tags: &[String]) -> bool {
    if kind == "anime" {
        return true;
    }
    let lowered: Vec<String> = tags.iter().map(|t| t.to_ascii_lowercase()).collect();
    let is_ln = lowered
        .iter()
        .any(|t| t.contains("轻小说") || t.contains("light novel") || t.contains("novel") || t == "小说");
    let is_manga = lowered
        .iter()
        .any(|t| t.contains("漫画") || t.contains("コミック") || t.contains("manga") || t.contains("comic"));
    match kind {
        "lightnovel" => is_ln,
        "manga" => is_manga || !is_ln,
        _ => true,
    }
}

fn bgm_filtered_genres(v: &Value) -> String {
    let ignore: HashSet<&str> = BGM_IGNORE_TAGS.iter().copied().collect();
    let kept: Vec<String> = bgm_tag_names(v)
        .into_iter()
        .filter(|t| {
            let lc = t.to_ascii_lowercase();
            !ignore.contains(lc.as_str()) && !ignore.contains(t.as_str())
        })
        .take(6)
        .collect();
    clean_tags(&kept.join(", "))
}

fn is_blank(opt: &Option<String>) -> bool {
    opt.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true)
}

fn build_enrich_patch(
    item: &MediaItem,
    fetched: &ItemPatch,
    source: &str,
    source_id: &str,
) -> (ItemPatch, Vec<String>) {
    let mut patch = ItemPatch::default();
    let mut fields = Vec::new();

    if item.original_title.trim().is_empty() && !is_blank(&fetched.original_title) {
        patch.original_title = fetched.original_title.clone();
        fields.push("original_title".into());
    }
    if item.year.is_none() && fetched.year.is_some() {
        patch.year = fetched.year.clone();
        fields.push("year".into());
    }
    if item.creator.trim().is_empty() && !is_blank(&fetched.creator) {
        patch.creator = fetched.creator.clone();
        fields.push("creator".into());
    }
    if item.extra.trim().is_empty() && !is_blank(&fetched.extra) {
        patch.extra = fetched.extra.clone();
        fields.push("extra".into());
    }
    if item.country.trim().is_empty() && !is_blank(&fetched.country) {
        patch.country = fetched.country.clone();
        fields.push("country".into());
    }
    if item.genres.trim().is_empty() && !is_blank(&fetched.genres) {
        patch.genres = fetched.genres.clone();
        fields.push("genres".into());
    }
    if item.summary.trim().is_empty() && !is_blank(&fetched.summary) {
        patch.summary = fetched.summary.clone();
        fields.push("summary".into());
    }
    if item.cover.trim().is_empty() && !is_blank(&fetched.cover) {
        patch.cover = fetched.cover.clone();
        fields.push("cover".into());
    }
    if item.link.trim().is_empty() && !is_blank(&fetched.link) {
        patch.link = fetched.link.clone();
        fields.push("link".into());
    }
    if let Some(ref ext_v) = fetched.external_rating {
        let fetched_ext = norm_external_rating_str(&ItemPatch::value_to_string(ext_v));
        if fetched_ext > 0.0 && (fetched_ext - item.external_rating).abs() > 0.05 {
            patch.external_rating = Some(Value::from(fetched_ext));
            fields.push("external_rating".into());
        }
    }
    if !source.is_empty() && item.source.trim() != source {
        patch.source = Some(source.to_string());
        fields.push("source".into());
    }
    if !source_id.is_empty() && item.source_id.trim() != source_id {
        patch.source_id = Some(source_id.to_string());
        fields.push("source_id".into());
    }

    (patch, fields)
}

#[derive(Clone)]
pub struct MetadataService {
    client: Client,
    covers_dir: PathBuf,
    douban_lock: Arc<Mutex<Instant>>,
    bgm_lock: Arc<Mutex<Instant>>,
    douban_cache: Arc<Mutex<HashMap<String, (Instant, ItemPatch)>>>,
    bgm_cache: Arc<Mutex<HashMap<String, (Instant, ItemPatch)>>>,
}

impl MetadataService {
    pub fn new(data_dir: PathBuf) -> Self {
        let covers_dir = data_dir.join("covers");
        let _ = std::fs::create_dir_all(&covers_dir);
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| Client::new());
        let past = Instant::now()
            .checked_sub(Duration::from_secs(10))
            .unwrap_or_else(Instant::now);
        Self {
            client,
            covers_dir,
            douban_lock: Arc::new(Mutex::new(past)),
            bgm_lock: Arc::new(Mutex::new(past)),
            douban_cache: Arc::new(Mutex::new(HashMap::new())),
            bgm_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn throttle(lock: &Arc<Mutex<Instant>>, min_interval: Duration) {
        let mut last = lock.lock().await;
        let elapsed = last.elapsed();
        if elapsed < min_interval {
            tokio::time::sleep(min_interval - elapsed).await;
        }
        *last = Instant::now();
    }

    async fn cache_get(
        cache: &Arc<Mutex<HashMap<String, (Instant, ItemPatch)>>>,
        key: &str,
    ) -> Option<ItemPatch> {
        let mut map = cache.lock().await;
        if let Some((ts, val)) = map.get(key) {
            if ts.elapsed() < CACHE_TTL {
                return Some(val.clone());
            }
            map.remove(key);
        }
        None
    }

    async fn cache_set(
        cache: &Arc<Mutex<HashMap<String, (Instant, ItemPatch)>>>,
        key: String,
        val: ItemPatch,
    ) {
        let mut map = cache.lock().await;
        map.insert(key, (Instant::now(), val));
    }

    pub fn douban_url_to_subject(url: &str, fallback_kind: &str) -> Result<(String, String), AppError> {
        if let Some(caps) = douban_game_re().captures(url) {
            let id = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            if !id.is_empty() {
                return Ok(("game".to_string(), id.to_string()));
            }
        }
        if let Some(caps) = douban_subject_re().captures(url) {
            let sub = caps.get(1).map(|m| m.as_str()).unwrap_or("").to_ascii_lowercase();
            let path_kind = caps.get(2).map(|m| m.as_str()).unwrap_or("").to_ascii_lowercase();
            let id = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            if !id.is_empty() {
                let kind = if sub == "book" || path_kind == "book" {
                    "book"
                } else if path_kind == "game" {
                    "game"
                } else if !fallback_kind.is_empty() {
                    fallback_kind
                } else {
                    "movie"
                };
                return Ok((kind.to_string(), id.to_string()));
            }
        }
        Err(AppError::bad_request("无法识别该豆瓣链接，请粘贴包含 /subject/数字 的完整链接"))
    }

    pub fn bgm_url_to_subject(url: &str, fallback_kind: &str) -> Option<(String, String)> {
        let caps = bgm_subject_re().captures(url)?;
        let id = caps.get(1)?.as_str();
        let kind = if fallback_kind.is_empty() {
            "anime"
        } else {
            fallback_kind
        };
        Some((kind.to_string(), id.to_string()))
    }

    async fn douban_get_json(&self, url: &str, referer: &str) -> Result<Value, AppError> {
        Self::throttle(&self.douban_lock, DOUBAN_THROTTLE).await;
        let resp = self
            .client
            .get(url)
            .header(USER_AGENT, DOUBAN_USER_AGENT)
            .header(REFERER, referer)
            .header(ACCEPT, "application/json, text/plain, */*")
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!("豆瓣返回状态码 {}", resp.status())));
        }
        Ok(resp.json::<Value>().await?)
    }

    async fn douban_suggest(&self, query: &str, kind: &str) -> Result<Vec<SearchResult>, AppError> {
        let host = douban_host_for_kind(kind);
        let mut url = Url::parse(&format!("https://{host}/j/subject_suggest"))
            .map_err(|e| AppError::internal(format!("URL 构造失败: {e}")))?;
        url.query_pairs_mut().append_pair("q", query);
        let referer = format!("https://{host}/");
        let data = self.douban_get_json(url.as_str(), &referer).await?;
        let Some(items) = data.as_array() else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for item in items {
            let id = value_str(item, "id");
            let title = value_str(item, "title");
            if id.is_empty() || title.is_empty() {
                continue;
            }
            let year_s = value_str(item, "year");
            out.push(SearchResult {
                source: "douban".into(),
                id,
                r#type: kind.to_string(),
                media: value_str(item, "type"),
                title,
                subtitle: value_str(item, "sub_title"),
                year: norm_year(&year_s),
                cover: value_str(item, "img"),
                creator: value_str(item, "author_name"),
                external_rating: 0.0,
                url: value_str(item, "url"),
            });
        }
        Ok(out)
    }

    async fn douban_search_general(&self, query: &str, kind: &str) -> Result<Vec<SearchResult>, AppError> {
        let search_type = douban_search_type(kind);
        let mut url = Url::parse("https://m.douban.com/rexxar/api/v2/search")
            .map_err(|e| AppError::internal(format!("URL 构造失败: {e}")))?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("type", search_type);
        let data = self.douban_get_json(url.as_str(), "https://m.douban.com/").await?;
        let Some(items) = data.get("items").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for entry in items {
            let target = entry.get("target").unwrap_or(entry);
            let id = value_str(target, "id");
            let title = value_str(target, "title");
            if id.is_empty() || title.is_empty() {
                continue;
            }
            let year_s = value_str(target, "year");
            let subtitle = value_str(target, "card_subtitle");
            let rating_raw = target
                .get("rating")
                .and_then(|r| r.get("value"))
                .map(|v| v.to_string())
                .unwrap_or_default();
            out.push(SearchResult {
                source: "douban".into(),
                id,
                r#type: kind.to_string(),
                media: value_str(entry, "target_type"),
                title,
                subtitle: subtitle.clone(),
                year: norm_year(&year_s).or_else(|| norm_year(&subtitle)),
                cover: extract_douban_cover(target),
                creator: subtitle,
                external_rating: norm_external_rating_str(&rating_raw),
                url: value_str(target, "url"),
            });
        }
        Ok(out)
    }

    async fn douban_search(&self, query: &str, kind: &str) -> Result<Vec<SearchResult>, AppError> {
        let mut results = self.douban_suggest(query, kind).await.unwrap_or_default();
        if results.is_empty() {
            results = self.douban_search_general(query, kind).await?;
        }
        if results.is_empty() {
            if let Some(prefix) = simplify_query(query) {
                let retry = self.douban_suggest(&prefix, kind).await.unwrap_or_default();
                if !retry.is_empty() {
                    return Ok(retry);
                }
                results = self.douban_search_general(&prefix, kind).await?;
            }
        }
        Ok(results)
    }

    async fn douban_fetch(
        &self,
        kind: &str,
        subject_id: &str,
        media: Option<&str>,
    ) -> Result<ItemPatch, AppError> {
        let clean_id = subject_id.trim();
        if clean_id.is_empty() {
            return Err(AppError::bad_request("缺少豆瓣条目 ID"));
        }
        let cache_key = format!("{kind}:{}:{clean_id}", media.unwrap_or(""));
        if let Some(cached) = Self::cache_get(&self.douban_cache, &cache_key).await {
            return Ok(cached);
        }

        let api_kinds = douban_api_kinds(kind, media);
        let mut last_err = None;
        let mut payload = None;
        let mut resolved_api_kind = api_kinds[0];
        for api_kind in api_kinds {
            let url = format!("https://m.douban.com/rexxar/api/v2/{api_kind}/{clean_id}?for_mobile=1");
            match self.douban_get_json(&url, "https://m.douban.com/").await {
                Ok(data) if !value_str(&data, "title").is_empty() => {
                    resolved_api_kind = api_kind;
                    payload = Some(data);
                    break;
                }
                Ok(_) => last_err = Some(AppError::not_found("豆瓣未找到该条目")),
                Err(e) => last_err = Some(e),
            }
        }
        let data = payload.ok_or_else(|| last_err.unwrap_or_else(|| AppError::not_found("豆瓣未找到该条目")))?;

        let title = value_str(&data, "title");
        let original_title = value_str(&data, "original_title");
        let year = norm_year(&value_str(&data, "year"))
            .or_else(|| norm_year(&value_str(&data, "pubdate")));

        let creator = match resolved_api_kind {
            "book" => extract_douban_names(data.get("author"), 4),
            "game" => extract_douban_names(data.get("developers"), 4),
            _ => {
                let directors = extract_douban_names(data.get("directors"), 3);
                if directors.is_empty() {
                    extract_douban_names(data.get("actors"), 3)
                } else {
                    directors
                }
            }
        };
        let extra = match resolved_api_kind {
            "book" => {
                let mut parts = Vec::new();
                let press = extract_douban_names(data.get("press"), 2);
                if !press.is_empty() {
                    parts.push(press);
                }
                let pages = value_str(&data, "pages");
                if !pages.is_empty() {
                    parts.push(format!("{pages}页"));
                }
                parts.join(" · ")
            }
            "tv" => {
                let eps = value_str(&data, "episodes_count");
                if eps.is_empty() { String::new() } else { format!("{eps}集") }
            }
            "movie" => extract_douban_names(data.get("durations"), 1),
            "game" => extract_douban_names(data.get("platforms"), 4),
            _ => String::new(),
        };
        let country = extract_douban_names(data.get("countries"), 3);
        let genres = clean_tags(&extract_douban_names(data.get("genres"), 6).replace(" / ", ", "));
        let summary = value_str(&data, "intro");
        let cover = extract_douban_cover(&data);
        let link = {
            let u = value_str(&data, "url");
            if u.is_empty() {
                match resolved_api_kind {
                    "book" => format!("https://book.douban.com/subject/{clean_id}/"),
                    "game" => format!("https://www.douban.com/game/{clean_id}/"),
                    _ => format!("https://movie.douban.com/subject/{clean_id}/"),
                }
            } else {
                u
            }
        };
        let ext_rating = data
            .get("rating")
            .and_then(|r| r.get("value"))
            .map(|v| norm_external_rating_str(&v.to_string()))
            .unwrap_or(0.0);

        let patch = ItemPatch {
            r#type: Some(kind.to_string()),
            title: Some(title),
            original_title: Some(original_title),
            year: year.map(Value::from),
            creator: Some(creator),
            extra: Some(extra),
            country: Some(country),
            genres: Some(genres),
            summary: Some(summary),
            cover: Some(cover),
            link: Some(link),
            external_rating: if ext_rating > 0.0 { Some(Value::from(ext_rating)) } else { None },
            source: Some("douban".into()),
            source_id: Some(clean_id.to_string()),
            ..Default::default()
        };
        Self::cache_set(&self.douban_cache, cache_key, patch.clone()).await;
        Ok(patch)
    }

    async fn bgm_search(&self, query: &str, kind: &str) -> Result<Vec<SearchResult>, AppError> {
        Self::throttle(&self.bgm_lock, BGM_THROTTLE).await;
        let subject_type = if kind == "anime" { 2 } else { 1 };
        let url = format!("{BGM_BASE_URL}/v0/search/subjects?limit=20");
        let resp = self
            .client
            .post(&url)
            .header(USER_AGENT, BGM_USER_AGENT)
            .header(ACCEPT, "application/json")
            .json(&json!({
                "keyword": query,
                "filter": { "type": [subject_type] }
            }))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!("Bangumi 返回状态码 {}", resp.status())));
        }
        let data: Value = resp.json().await?;
        let Some(items) = data.get("data").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        let mut matched = Vec::new();
        let mut fallback = Vec::new();
        for item in items {
            let id = value_str(item, "id");
            let name_cn = value_str(item, "name_cn");
            let name = value_str(item, "name");
            let title = if name_cn.is_empty() { name.clone() } else { name_cn };
            if id.is_empty() || title.is_empty() {
                continue;
            }
            let tags = bgm_tag_names(item);
            let cover = value_nested_str(item, &["images", "large"])
                .or_else_non_empty(|| value_nested_str(item, &["images", "common"]))
                .or_else_non_empty(|| value_nested_str(item, &["image"]));
            let score = item
                .get("rating")
                .and_then(|r| r.get("score"))
                .or_else(|| item.get("score"))
                .map(|v| norm_external_rating_str(&v.to_string()))
                .unwrap_or(0.0);
            let res = SearchResult {
                source: "bangumi".into(),
                id: id.clone(),
                r#type: kind.to_string(),
                media: kind.to_string(),
                title,
                subtitle: name,
                year: norm_year(&value_str(item, "date")),
                cover,
                creator: String::new(),
                external_rating: score,
                url: format!("https://bgm.tv/subject/{id}"),
            };
            if bgm_kind_matches_tags(kind, &tags) {
                matched.push(res);
            } else {
                fallback.push(res);
            }
        }
        if matched.is_empty() {
            Ok(fallback)
        } else {
            Ok(matched)
        }
    }

    async fn bgm_fetch(&self, kind: &str, subject_id: &str) -> Result<ItemPatch, AppError> {
        let clean_id = subject_id.trim();
        if clean_id.is_empty() {
            return Err(AppError::bad_request("缺少 Bangumi 条目 ID"));
        }
        let cache_key = format!("{kind}:{clean_id}");
        if let Some(cached) = Self::cache_get(&self.bgm_cache, &cache_key).await {
            return Ok(cached);
        }
        Self::throttle(&self.bgm_lock, BGM_THROTTLE).await;
        let url = format!("{BGM_BASE_URL}/v0/subjects/{clean_id}");
        let resp = self
            .client
            .get(&url)
            .header(USER_AGENT, BGM_USER_AGENT)
            .header(ACCEPT, "application/json")
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!("Bangumi 返回状态码 {}", resp.status())));
        }
        let data: Value = resp.json().await?;
        let name_cn = value_str(&data, "name_cn");
        let name = value_str(&data, "name");
        let title = if name_cn.is_empty() { name.clone() } else { name_cn };
        let year = norm_year(&value_str(&data, "date"));
        let infobox = data.get("infobox");

        let creator = if kind == "anime" {
            let studio = bgm_infobox_values(infobox, &["动画制作", "制作"]);
            let dir = bgm_infobox_values(infobox, &["导演", "监督"]);
            if !studio.is_empty() {
                studio.into_iter().take(2).collect::<Vec<_>>().join(" / ")
            } else {
                dir.into_iter().take(2).collect::<Vec<_>>().join(" / ")
            }
        } else {
            bgm_infobox_values(infobox, &["作者", "原作", "作画"])
                .into_iter()
                .take(3)
                .collect::<Vec<_>>()
                .join(" / ")
        };

        let extra = if kind == "anime" {
            let eps = data.get("eps").and_then(Value::as_u64).unwrap_or(0);
            if eps > 0 {
                format!("{eps}集")
            } else {
                bgm_infobox_values(infobox, &["话数"]).into_iter().next().unwrap_or_default()
            }
        } else {
            let mut parts = Vec::new();
            if let Some(pub_name) = bgm_infobox_values(infobox, &["出版社", "连载杂志"]).into_iter().next() {
                parts.push(pub_name);
            }
            if let Some(vols) = bgm_infobox_values(infobox, &["册数", "话数"]).into_iter().next() {
                parts.push(vols);
            }
            parts.join(" · ")
        };

        let cover = value_nested_str(&data, &["images", "large"])
            .or_else_non_empty(|| value_nested_str(&data, &["images", "common"]));
        let summary = value_str(&data, "summary");
        let genres = bgm_filtered_genres(&data);
        let ext_rating = data
            .get("rating")
            .and_then(|r| r.get("score"))
            .map(|v| norm_external_rating_str(&v.to_string()))
            .unwrap_or(0.0);

        let patch = ItemPatch {
            r#type: Some(kind.to_string()),
            title: Some(title),
            original_title: Some(name),
            year: year.map(Value::from),
            creator: Some(creator),
            extra: Some(extra),
            country: Some("日本".into()),
            genres: Some(genres),
            summary: Some(summary),
            cover: Some(cover),
            link: Some(format!("https://bgm.tv/subject/{clean_id}")),
            external_rating: if ext_rating > 0.0 { Some(Value::from(ext_rating)) } else { None },
            source: Some("bangumi".into()),
            source_id: Some(clean_id.to_string()),
            ..Default::default()
        };
        Self::cache_set(&self.bgm_cache, cache_key, patch.clone()).await;
        Ok(patch)
    }

    pub async fn search_metadata(&self, query: &str, kind: &str) -> Result<SearchResponse, AppError> {
        let q = query.trim();
        if q.is_empty() {
            return Err(AppError::bad_request("请输入搜索关键词"));
        }
        if is_bgm_kind(kind) {
            match self.bgm_search(q, kind).await {
                Ok(results) if !results.is_empty() => {
                    return Ok(SearchResponse {
                        results,
                        source: "bangumi".into(),
                        warning: String::new(),
                    });
                }
                Ok(_) => {
                    let fallback = self.douban_search(q, kind).await.unwrap_or_default();
                    return Ok(SearchResponse {
                        results: fallback,
                        source: "douban".into(),
                        warning: "Bangumi 未命中结果，已自动切换豆瓣检索".into(),
                    });
                }
                Err(err) => {
                    let fallback = self.douban_search(q, kind).await.unwrap_or_default();
                    return Ok(SearchResponse {
                        results: fallback,
                        source: "douban".into(),
                        warning: format!("Bangumi 暂不可用（{err}），已回退豆瓣"),
                    });
                }
            }
        }
        let results = self.douban_search(q, kind).await?;
        Ok(SearchResponse {
            results,
            source: "douban".into(),
            warning: String::new(),
        })
    }

    pub async fn fetch_metadata(
        &self,
        kind: &str,
        subject_id: &str,
        media: Option<&str>,
        source: &str,
    ) -> Result<ItemPatch, AppError> {
        if source.eq_ignore_ascii_case("bangumi") || source.eq_ignore_ascii_case("bgm") {
            self.bgm_fetch(kind, subject_id).await
        } else {
            self.douban_fetch(kind, subject_id, media).await
        }
    }

    pub async fn fetch_cover(&self, raw_url: &str) -> Result<(Vec<u8>, String), AppError> {
        let parsed = Url::parse(raw_url.trim())
            .map_err(|_| AppError::bad_request("无效的封面 URL"))?;
        let host = parsed
            .host_str()
            .ok_or_else(|| AppError::bad_request("缺少封面域名"))?;
        if !is_allowed_cover_host(host) {
            return Err(AppError::bad_request("不支持代理该域名的封面图片"));
        }

        let hash = sha1_hex(parsed.as_str());
        for (ext, mime) in COVER_CACHE_EXTS {
            let p = self.covers_dir.join(format!("{hash}.{ext}"));
            if p.is_file() {
                if let Ok(bytes) = tokio::fs::read(&p).await {
                    if !bytes.is_empty() {
                        return Ok((bytes, (*mime).to_string()));
                    }
                }
            }
        }

        let referer = if host.contains("bgm.tv") || host.contains("bangumi.tv") {
            "https://bgm.tv/"
        } else {
            "https://movie.douban.com/"
        };
        let resp = self
            .client
            .get(parsed.as_str())
            .header(USER_AGENT, DOUBAN_USER_AGENT)
            .header(REFERER, referer)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(AppError::not_found(format!("封面抓取失败 ({})", resp.status())));
        }
        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .to_string();
        if !ct.to_ascii_lowercase().starts_with("image/") {
            return Err(AppError::bad_request("远端返回的不是图片资源"));
        }
        let bytes = resp.bytes().await?;
        if bytes.len() > COVER_MAX_BYTES {
            return Err(AppError::bad_request("封面图片超过 8MB 限制"));
        }

        let ext = ext_from_content_type(&ct);
        let _ = tokio::fs::create_dir_all(&self.covers_dir).await;
        let cache_path = self.covers_dir.join(format!("{hash}.{ext}"));
        let _ = tokio::fs::write(&cache_path, &bytes).await;
        Ok((bytes.to_vec(), ct))
    }

    pub async fn enrich_items(
        &self,
        db: &Database,
        ids: Option<Vec<i64>>,
        limit: usize,
    ) -> Result<EnrichResponse, AppError> {
        let limit = limit.clamp(1, 100);
        let all_items = db.list_items(&ItemQuery::default())?;
        let targets: Vec<MediaItem> = if let Some(id_list) = ids {
            let set: HashSet<i64> = id_list.into_iter().collect();
            all_items.into_iter().filter(|i| set.contains(&i.id)).collect()
        } else {
            all_items
                .into_iter()
                .filter(|i| {
                    i.summary.trim().is_empty()
                        || i.cover.trim().is_empty()
                        || (i.external_rating <= 0.0
                            && matches!(i.source.as_str(), "douban" | "bangumi"))
                })
                .collect()
        };

        let missing = targets.len();
        let batch: Vec<MediaItem> = targets.into_iter().take(limit).collect();
        let remaining = missing.saturating_sub(batch.len());

        let mut updated = 0usize;
        let mut failed = 0usize;
        let mut details = Vec::new();

        for item in batch {
            let fetched_res = if !item.source_id.trim().is_empty()
                && matches!(item.source.as_str(), "douban" | "bangumi")
            {
                self.fetch_metadata(&item.r#type, &item.source_id, None, &item.source)
                    .await
                    .map(|p| (p, item.source.clone(), item.source_id.clone()))
            } else {
                match self.search_metadata(&item.title, &item.r#type).await {
                    Ok(search) => {
                        let target_norm = norm_title_for_match(&item.title);
                        let chosen = search.results.into_iter().find(|r| {
                            let r_norm = norm_title_for_match(&r.title);
                            let title_ok = r_norm == target_norm
                                || r_norm.contains(&target_norm)
                                || target_norm.contains(&r_norm);
                            let year_ok = match (item.year, r.year) {
                                (Some(a), Some(b)) => (a - b).abs() <= 2,
                                _ => true,
                            };
                            title_ok && year_ok
                        });
                        if let Some(hit) = chosen {
                            let media_opt = if hit.media.is_empty() {
                                None
                            } else {
                                Some(hit.media.as_str())
                            };
                            self.fetch_metadata(&item.r#type, &hit.id, media_opt, &hit.source)
                                .await
                                .map(|p| (p, hit.source, hit.id))
                        } else {
                            Err(AppError::not_found("未匹配到同名条目"))
                        }
                    }
                    Err(e) => Err(e),
                }
            };

            match fetched_res {
                Ok((fetched, src, sid)) => {
                    let (patch, fields) = build_enrich_patch(&item, &fetched, &src, &sid);
                    if fields.is_empty() {
                        details.push(EnrichDetail {
                            id: item.id,
                            title: item.title,
                            status: "skipped".into(),
                            fields,
                            message: "信息已完整".into(),
                        });
                    } else {
                        match db.update_item(item.id, &patch) {
                            Ok(_) => {
                                updated += 1;
                                details.push(EnrichDetail {
                                    id: item.id,
                                    title: item.title,
                                    status: "updated".into(),
                                    fields,
                                    message: "补全成功".into(),
                                });
                            }
                            Err(e) => {
                                failed += 1;
                                details.push(EnrichDetail {
                                    id: item.id,
                                    title: item.title,
                                    status: "failed".into(),
                                    fields: Vec::new(),
                                    message: e.to_string(),
                                });
                            }
                        }
                    }
                }
                Err(e) => {
                    failed += 1;
                    details.push(EnrichDetail {
                        id: item.id,
                        title: item.title,
                        status: "failed".into(),
                        fields: Vec::new(),
                        message: e.to_string(),
                    });
                }
            }
        }

        Ok(EnrichResponse {
            updated,
            failed,
            missing,
            remaining,
            details,
        })
    }
}

trait NonEmptyExt {
    fn or_else_non_empty<F: FnOnce() -> String>(self, f: F) -> String;
}

impl NonEmptyExt for String {
    fn or_else_non_empty<F: FnOnce() -> String>(self, f: F) -> String {
        if self.trim().is_empty() { f() } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_parsers() {
        assert_eq!(
            MetadataService::douban_url_to_subject("https://movie.douban.com/subject/1292052/", "movie").unwrap(),
            ("movie".to_string(), "1292052".to_string())
        );
        assert_eq!(
            MetadataService::douban_url_to_subject("https://book.douban.com/subject/6082808/", "movie").unwrap(),
            ("book".to_string(), "6082808".to_string())
        );
        assert_eq!(
            MetadataService::douban_url_to_subject("https://www.douban.com/game/26817171/", "movie").unwrap(),
            ("game".to_string(), "26817171".to_string())
        );
        assert_eq!(
            MetadataService::bgm_url_to_subject("https://bgm.tv/subject/400602", "anime"),
            Some(("anime".to_string(), "400602".to_string()))
        );
        assert!(is_allowed_cover_host("img9.doubanio.com"));
        assert!(is_allowed_cover_host("lain.bgm.tv"));
        assert!(!is_allowed_cover_host("evil.example.com"));
    }
}
