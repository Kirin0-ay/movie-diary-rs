use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::db::Database;
use crate::io_port;
use crate::metadata::MetadataService;
use crate::models::{AppError, ItemPatch, ItemQuery};

const INDEX_HTML: &str = include_str!("../web/index.html");
const STYLE_CSS: &str = include_str!("../web/style.css");
const APP_JS: &str = include_str!("../web/app.js");

const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Database>,
    pub metadata: Arc<MetadataService>,
    pub data_dir: PathBuf,
}

pub fn build_router(state: AppState) -> Router {
    let import_route = post(import_items).layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES));

    Router::new()
        .route("/", get(serve_index))
        .route("/index.html", get(serve_index))
        .route("/style.css", get(serve_css))
        .route("/app.js", get(serve_js))
        .route("/api/items", get(list_items).post(create_item))
        .route(
            "/api/items/:id",
            get(get_item).put(update_item).delete(delete_item),
        )
        .route("/api/stats", get(get_stats))
        .route(
            "/api/genres",
            get(list_genres)
                .post(add_genre)
                .put(rename_genre)
                .delete(delete_genre),
        )
        .route("/api/douban/search", get(douban_search))
        .route("/api/douban/subject", get(douban_subject))
        .route("/api/cover", get(get_cover))
        .route("/api/enrich", post(enrich_items))
        .route("/api/import", import_route)
        .route("/api/export", get(export_items))
        .route("/api/demo", post(seed_demo))
        .with_state(state)
}

async fn serve_index() -> impl IntoResponse {
    Html(INDEX_HTML)
}

async fn serve_css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE_CSS)
}

async fn serve_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        APP_JS,
    )
}

async fn list_items(
    State(state): State<AppState>,
    Query(query): Query<ItemQuery>,
) -> Result<Response, AppError> {
    let db = state.db.clone();
    let items = tokio::task::spawn_blocking(move || db.list_items(&query))
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    Ok(Json(json!({ "items": items, "count": items.len() })).into_response())
}

async fn get_item(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let db = state.db.clone();
    let item = tokio::task::spawn_blocking(move || db.get_item(id))
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    match item {
        Some(v) => Ok(Json(v).into_response()),
        None => Err(AppError::not_found(format!("未找到记录 #{id}"))),
    }
}

async fn create_item(
    State(state): State<AppState>,
    Json(patch): Json<ItemPatch>,
) -> Result<Response, AppError> {
    let db = state.db.clone();
    let created = tokio::task::spawn_blocking(move || db.insert_item(&patch))
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    Ok((StatusCode::CREATED, Json(created)).into_response())
}

async fn update_item(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(patch): Json<ItemPatch>,
) -> Result<Response, AppError> {
    let db = state.db.clone();
    let updated = tokio::task::spawn_blocking(move || db.update_item(id, &patch))
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    match updated {
        Some(v) => Ok(Json(v).into_response()),
        None => Err(AppError::not_found(format!("未找到记录 #{id}"))),
    }
}

async fn delete_item(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let db = state.db.clone();
    let deleted = tokio::task::spawn_blocking(move || db.delete_item(id))
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    if deleted {
        Ok(Json(json!({ "ok": true, "id": id })).into_response())
    } else {
        Err(AppError::not_found(format!("未找到记录 #{id}")))
    }
}

async fn get_stats(State(state): State<AppState>) -> Result<Response, AppError> {
    let db = state.db.clone();
    let stats = tokio::task::spawn_blocking(move || db.compute_stats())
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    Ok(Json(stats).into_response())
}

#[derive(Debug, Deserialize)]
struct GenreNameBody {
    name: String,
}

#[derive(Debug, Deserialize)]
struct GenreRenameBody {
    #[serde(alias = "old")]
    old_name: String,
    #[serde(alias = "new")]
    new_name: String,
}

#[derive(Debug, Deserialize)]
struct GenreDeleteQuery {
    name: Option<String>,
}

async fn list_genres(State(state): State<AppState>) -> Result<Response, AppError> {
    let db = state.db.clone();
    let genres = tokio::task::spawn_blocking(move || db.list_genres())
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    Ok(Json(json!({ "genres": genres })).into_response())
}

async fn add_genre(
    State(state): State<AppState>,
    Json(body): Json<GenreNameBody>,
) -> Result<Response, AppError> {
    let db = state.db.clone();
    let (added, genres) = tokio::task::spawn_blocking(move || {
        let added = db.add_genre(&body.name)?;
        let genres = db.list_genres()?;
        Ok::<_, AppError>((added, genres))
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))??;
    Ok((StatusCode::CREATED, Json(json!({ "name": added, "genres": genres }))).into_response())
}

async fn rename_genre(
    State(state): State<AppState>,
    Json(body): Json<GenreRenameBody>,
) -> Result<Response, AppError> {
    let db = state.db.clone();
    let (updated, genres) = tokio::task::spawn_blocking(move || {
        let updated = db.rename_genre(&body.old_name, &body.new_name)?;
        let genres = db.list_genres()?;
        Ok::<_, AppError>((updated, genres))
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))??;
    Ok(Json(json!({ "updated": updated, "genres": genres })).into_response())
}

async fn delete_genre(
    State(state): State<AppState>,
    Query(query): Query<GenreDeleteQuery>,
    body: Bytes,
) -> Result<Response, AppError> {
    let name = if let Some(q) = query.name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        q
    } else if !body.is_empty() {
        let parsed: GenreNameBody = serde_json::from_slice(&body)?;
        parsed.name.trim().to_string()
    } else {
        return Err(AppError::bad_request("缺少要删除的题材名称"));
    };
    let db = state.db.clone();
    let (still_used, genres) = tokio::task::spawn_blocking(move || {
        let still_used = db.delete_genre(&name)?;
        let genres = db.list_genres()?;
        Ok::<_, AppError>((still_used, genres))
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))??;
    Ok(Json(json!({ "still_used": still_used, "genres": genres })).into_response())
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    q: Option<String>,
    #[serde(rename = "type", alias = "kind")]
    kind: Option<String>,
}

async fn douban_search(
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Response, AppError> {
    let q = params.q.unwrap_or_default();
    let kind = params.kind.unwrap_or_else(|| "movie".into());
    let resp = state.metadata.search_metadata(&q, &kind).await?;
    Ok(Json(resp).into_response())
}

#[derive(Debug, Deserialize)]
struct SubjectParams {
    url: Option<String>,
    id: Option<String>,
    #[serde(rename = "type", alias = "kind")]
    kind: Option<String>,
    media: Option<String>,
    source: Option<String>,
}

async fn douban_subject(
    State(state): State<AppState>,
    Query(params): Query<SubjectParams>,
) -> Result<Response, AppError> {
    let kind = params.kind.unwrap_or_else(|| "movie".into());
    if let Some(url) = params.url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        let (resolved_kind, subject_id, source) =
            if let Some((k, id)) = MetadataService::bgm_url_to_subject(&url, &kind) {
                (k, id, "bangumi")
            } else {
                let (k, id) = MetadataService::douban_url_to_subject(&url, &kind)?;
                (k, id, "douban")
            };
        let subject = state
            .metadata
            .fetch_metadata(&resolved_kind, &subject_id, params.media.as_deref(), source)
            .await?;
        return Ok(Json(subject).into_response());
    }
    let id = params
        .id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::bad_request("缺少 id 或 url 参数"))?;
    let source = params.source.unwrap_or_else(|| "douban".into());
    let subject = state
        .metadata
        .fetch_metadata(&kind, &id, params.media.as_deref(), &source)
        .await?;
    Ok(Json(subject).into_response())
}

#[derive(Debug, Deserialize)]
struct CoverParams {
    url: String,
}

async fn get_cover(
    State(state): State<AppState>,
    Query(params): Query<CoverParams>,
) -> Result<Response, AppError> {
    let (bytes, content_type) = state.metadata.fetch_cover(&params.url).await?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "public, max-age=604800")
        .body(axum::body::Body::from(bytes))
        .map_err(|e| AppError::internal(e.to_string()))
}

#[derive(Debug, Deserialize, Default)]
struct EnrichBody {
    ids: Option<Vec<i64>>,
    limit: Option<usize>,
}

async fn enrich_items(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Response, AppError> {
    let req: EnrichBody = if body.is_empty() {
        EnrichBody::default()
    } else {
        serde_json::from_slice(&body)?
    };
    let report = state
        .metadata
        .enrich_items(&state.db, req.ids, req.limit.unwrap_or(20))
        .await?;
    Ok(Json(report).into_response())
}

#[derive(Debug, Deserialize, Default)]
struct ImportParams {
    dry_run: Option<bool>,
    #[serde(rename = "type")]
    item_type: Option<String>,
    status: Option<String>,
    mode: Option<String>,
    filename: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct ImportJsonBody {
    content: Option<String>,
    text: Option<String>,
    filename: Option<String>,
    dry_run: Option<bool>,
    #[serde(rename = "type")]
    item_type: Option<String>,
    status: Option<String>,
    mode: Option<String>,
    records: Option<Vec<Value>>,
}

async fn import_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ImportParams>,
    body: Bytes,
) -> Result<Response, AppError> {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_json = ct.contains("application/json");
    let db = state.db.clone();

    let report = tokio::task::spawn_blocking(move || -> Result<_, AppError> {
        let mut dry_run = params.dry_run.unwrap_or(false);
        let mut forced_type = params.item_type.unwrap_or_default();
        let mut forced_status = params.status.unwrap_or_default();
        let mut mode = params.mode.unwrap_or_else(|| "skip".into());
        let mut filename = params.filename.unwrap_or_else(|| "import.csv".into());

        let text = if is_json {
            let val: Value = serde_json::from_slice(&body)?;
            if val.is_array() {
                if !filename.to_ascii_lowercase().ends_with(".json") {
                    filename = "import.json".into();
                }
                serde_json::to_string(&val)?
            } else {
                let wrap: ImportJsonBody = serde_json::from_value(val)?;
                if let Some(v) = wrap.dry_run {
                    dry_run = v;
                }
                if let Some(v) = wrap.item_type.filter(|s| !s.trim().is_empty()) {
                    forced_type = v;
                }
                if let Some(v) = wrap.status.filter(|s| !s.trim().is_empty()) {
                    forced_status = v;
                }
                if let Some(v) = wrap.mode.filter(|s| !s.trim().is_empty()) {
                    mode = v;
                }
                if let Some(v) = wrap.filename.filter(|s| !s.trim().is_empty()) {
                    filename = v;
                }
                if let Some(recs) = wrap.records {
                    filename = "import.json".into();
                    serde_json::to_string(&recs)?
                } else {
                    wrap.content.or(wrap.text).unwrap_or_default()
                }
            }
        } else {
            let (decoded, _) = io_port::decode_bytes(&body);
            decoded
        };

        let (records, meta) = io_port::parse_records(&text, &filename, &forced_type, &forced_status)?;
        io_port::import_records(&db, records, &mode, dry_run, meta)
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))??;

    Ok(Json(report).into_response())
}

#[derive(Debug, Deserialize)]
struct ExportParams {
    format: Option<String>,
}

async fn export_items(
    State(state): State<AppState>,
    Query(params): Query<ExportParams>,
) -> Result<Response, AppError> {
    let fmt = params
        .format
        .unwrap_or_else(|| "csv".into())
        .trim()
        .to_ascii_lowercase();
    let db = state.db.clone();
    let (bytes, ct, filename) = tokio::task::spawn_blocking(move || -> Result<_, AppError> {
        let items = db.list_items(&ItemQuery::default())?;
        if fmt == "json" {
            Ok((
                io_port::export_json(&items)?,
                "application/json; charset=utf-8",
                "medialog-export.json",
            ))
        } else {
            Ok((
                io_port::export_csv(&items)?,
                "text/csv; charset=utf-8",
                "medialog-export.csv",
            ))
        }
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))??;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, ct)
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .body(axum::body::Body::from(bytes))
        .map_err(|e| AppError::internal(e.to_string()))
}

async fn seed_demo(State(state): State<AppState>) -> Result<Response, AppError> {
    let db = state.db.clone();
    let added = tokio::task::spawn_blocking(move || db.seed_demo())
        .await
        .map_err(|e| AppError::internal(e.to_string()))??;
    Ok(Json(json!({ "ok": true, "added": added })).into_response())
}
