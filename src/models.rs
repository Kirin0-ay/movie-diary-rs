use std::collections::BTreeMap;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const TYPES: [&str; 7] = [
    "movie",
    "tv",
    "anime",
    "manga",
    "lightnovel",
    "book",
    "game",
];

pub const STATUSES: [&str; 4] = ["wish", "doing", "done", "dropped"];

pub fn type_label(t: &str) -> &'static str {
    match t {
        "movie" => "电影",
        "tv" => "剧集",
        "anime" => "动漫",
        "manga" => "漫画",
        "lightnovel" => "轻小说",
        "book" => "书籍",
        "game" => "游戏",
        _ => "其他",
    }
}

pub fn status_export_label(item_type: &str, status: &str) -> &'static str {
    match (item_type, status) {
        ("book" | "manga" | "lightnovel", "wish") => "想读",
        ("book" | "manga" | "lightnovel", "doing") => "在读",
        ("book" | "manga" | "lightnovel", "done") => "读过",
        ("game", "wish") => "想玩",
        ("game", "doing") => "在玩",
        ("game", "done") => "玩过",
        (_, "wish") => "想看",
        (_, "doing") => "在看",
        (_, "done") => "看过",
        (_, "dropped") => "搁置",
        _ => "其他",
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Internal(String),
}

impl AppError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Internal(format!("数据库错误: {err}"))
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::Internal(format!("IO 错误: {err}"))
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        Self::BadRequest(format!("JSON 解析错误: {err}"))
    }
}

impl From<reqwest::Error> for AppError {
    fn from(err: reqwest::Error) -> Self {
        Self::Internal(format!("网络请求失败: {err}"))
    }
}

impl From<csv::Error> for AppError {
    fn from(err: csv::Error) -> Self {
        Self::BadRequest(format!("CSV 解析错误: {err}"))
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match self {
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(json!({ "error": self.to_string() }))).into_response()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: i64,
    #[serde(rename = "type")]
    pub r#type: String,
    pub title: String,
    pub original_title: String,
    pub year: Option<i32>,
    pub creator: String,
    pub extra: String,
    pub country: String,
    pub genres: String,
    pub status: String,
    pub rating: f64,
    pub review: String,
    pub summary: String,
    pub quote: String,
    pub external_rating: f64,
    pub tags: String,
    pub cover: String,
    pub link: String,
    pub source: String,
    pub source_id: String,
    pub watched_at: String,
    pub favorite: i32,
    pub created_at: String,
    pub updated_at: String,
    pub tag_list: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ItemPatch {
    #[serde(rename = "type", default)]
    pub r#type: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub original_title: Option<String>,
    #[serde(default)]
    pub year: Option<Value>,
    #[serde(default)]
    pub creator: Option<String>,
    #[serde(default)]
    pub extra: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub genres: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub rating: Option<Value>,
    #[serde(default)]
    pub review: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub quote: Option<String>,
    #[serde(default)]
    pub external_rating: Option<Value>,
    #[serde(default)]
    pub tags: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub watched_at: Option<String>,
    #[serde(default)]
    pub favorite: Option<Value>,
}

impl ItemPatch {
    pub fn value_to_string(v: &Value) -> String {
        match v {
            Value::Null => String::new(),
            Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }

    pub fn favorite_value(&self) -> Option<i32> {
        self.favorite.as_ref().map(|v| match v {
            Value::Bool(b) => i32::from(*b),
            Value::Number(n) => i32::from(n.as_i64().unwrap_or(0) != 0),
            Value::String(s) => {
                let lc = s.trim().to_ascii_lowercase();
                i32::from(matches!(lc.as_str(), "1" | "true" | "yes" | "是" | "★" | "❤"))
            }
            _ => 0,
        })
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ItemQuery {
    #[serde(rename = "type")]
    pub r#type: Option<String>,
    pub status: Option<String>,
    pub tag: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
    pub limit: Option<usize>,
    pub favorite: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenreInfo {
    pub name: String,
    pub count: usize,
    pub preset: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatingBucket {
    pub rating: f64,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YearBucket {
    pub year: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagBucket {
    pub tag: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatsResponse {
    pub total: usize,
    pub by_type: BTreeMap<String, usize>,
    pub by_status: BTreeMap<String, usize>,
    pub rated: usize,
    pub average_rating: f64,
    pub review_chars: usize,
    pub favorites: usize,
    pub rating_dist: Vec<RatingBucket>,
    pub years: Vec<YearBucket>,
    pub top_tags: Vec<TagBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub source: String,
    pub id: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub media: String,
    pub title: String,
    pub subtitle: String,
    pub year: Option<i32>,
    pub cover: String,
    pub creator: String,
    pub external_rating: f64,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub results: Vec<SearchResult>,
    pub source: String,
    pub warning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPreviewRow {
    pub title: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub status: String,
    pub rating: f64,
    pub year: Option<i32>,
    pub creator: String,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResponse {
    pub total: usize,
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub mode: String,
    pub dry_run: bool,
    pub preview: Vec<ImportPreviewRow>,
    pub format: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub type_label: String,
    pub source: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichDetail {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub fields: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichResponse {
    pub updated: usize,
    pub failed: usize,
    pub missing: usize,
    pub remaining: usize,
    pub details: Vec<EnrichDetail>,
}
