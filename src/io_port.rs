use std::collections::HashMap;

use encoding_rs::{BIG5, GB18030};
use serde_json::{json, Value};

use crate::db::{
    clean_tags, clean_text, extract_source_from_link, norm_date, norm_external_rating_str,
    norm_rating_str, norm_status, norm_type, norm_year, now_iso, Database,
};
use crate::models::{
    status_export_label, type_label, AppError, ImportPreviewRow, ImportResponse, ItemPatch,
    ItemQuery, MediaItem,
};

#[derive(Debug, Clone)]
pub struct ParseMeta {
    pub format: String,
    pub detected_type: String,
    pub source: String,
    pub warnings: Vec<String>,
}

const FIELD_ALIASES: &[(&str, &[&str])] = &[
    (
        "title",
        &[
            "title", "name", "标题", "片名", "书名", "作品", "作品名", "名称", "电影名", "剧名",
            "游戏名",
        ],
    ),
    (
        "original_title",
        &["original_title", "原名", "外文名", "英文名", "副标题", "original title"],
    ),
    ("type", &["type", "类型", "分类", "媒介", "类别", "category"]),
    (
        "year",
        &["year", "年份", "发行年份", "出版年", "上映年份", "year published", "release year"],
    ),
    (
        "creator",
        &["creator", "author", "director", "作者", "导演", "编剧", "制作", "开发商", "作者/导演"],
    ),
    ("extra", &["extra", "出版社", "集数", "时长", "平台", "publisher", "pages"]),
    ("country", &["country", "国家", "地区", "制片国家", "国家/地区"]),
    ("genres", &["genres", "genre", "题材", "流派", "风格"]),
    (
        "status",
        &["status", "状态", "进度", "exclusive shelf", "shelf", "观看状态", "阅读状态"],
    ),
    (
        "rating",
        &["rating", "my rating", "评分", "个人评分", "打分", "星级", "我的评分"],
    ),
    (
        "external_rating",
        &["external_rating", "豆瓣评分", "外部评分", "average rating", "站外评分"],
    ),
    (
        "review",
        &["review", "my review", "短评", "评论", "观后感", "读后感", "笔记", "评价", "comment"],
    ),
    ("summary", &["summary", "intro", "简介", "内容简介", "剧情简介", "description"]),
    ("quote", &["quote", "摘录", "台词", "金句", "书摘"]),
    ("tags", &["tags", "tag", "标签", "bookshelves", "我的标签"]),
    ("cover", &["cover", "封面", "封面图", "海报", "poster", "image"]),
    (
        "link",
        &["link", "url", "链接", "条目链接", "豆瓣链接", "letterboxd uri", "网址"],
    ),
    (
        "watched_at",
        &[
            "watched_at",
            "date",
            "date read",
            "watched date",
            "标记日期",
            "创建时间",
            "日期",
            "观看日期",
            "阅读日期",
            "记录日期",
        ],
    ),
    ("favorite", &["favorite", "喜爱", "喜欢", "特别喜欢", "收藏"]),
    ("source", &["source", "来源"]),
    ("source_id", &["source_id", "id", "条目id", "豆瓣id", "isbn", "isbn13"]),
];

pub fn decode_bytes(raw: &[u8]) -> (String, &'static str) {
    if let Some(stripped) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        if let Ok(s) = std::str::from_utf8(stripped) {
            return (s.to_string(), "utf-8-bom");
        }
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return (s.to_string(), "utf-8");
    }
    let (cow_gb, _, err_gb) = GB18030.decode(raw);
    if !err_gb {
        return (cow_gb.into_owned(), "gb18030");
    }
    let (cow_big5, _, err_big5) = BIG5.decode(raw);
    if !err_big5 {
        return (cow_big5.into_owned(), "big5");
    }
    (String::from_utf8_lossy(raw).into_owned(), "utf-8-lossy")
}

fn map_header_to_field(header: &str) -> Option<&'static str> {
    let norm = header
        .trim()
        .trim_start_matches('\u{feff}')
        .to_ascii_lowercase();
    if norm.is_empty() {
        return None;
    }
    for (field, aliases) in FIELD_ALIASES {
        if aliases.iter().any(|a| *a == norm) {
            return Some(*field);
        }
    }
    None
}

fn detect_delimiter(text: &str) -> u8 {
    let sample: String = text.lines().take(5).collect::<Vec<_>>().join("\n");
    let commas = sample.matches(',').count();
    let semis = sample.matches(';').count();
    let tabs = sample.matches('\t').count();
    if tabs > commas && tabs >= semis {
        b'\t'
    } else if semis > commas {
        b';'
    } else {
        b','
    }
}

fn parse_csv(text: &str) -> Result<(Vec<HashMap<String, String>>, Vec<String>), AppError> {
    let delim = detect_delimiter(text);
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());

    let mut all_rows: Vec<Vec<String>> = Vec::new();
    for rec in rdr.records() {
        let rec = rec?;
        let row: Vec<String> = rec.iter().map(|s| s.to_string()).collect();
        if row.iter().any(|c| !c.trim().is_empty()) {
            all_rows.push(row);
        }
    }
    if all_rows.is_empty() {
        return Err(AppError::bad_request("CSV 内容为空"));
    }

    let scan_end = all_rows.len().min(10);
    let mut best_idx = 0usize;
    let mut best_hits = 0usize;
    for (i, row) in all_rows[..scan_end].iter().enumerate() {
        let hits = row.iter().filter(|h| map_header_to_field(h).is_some()).count();
        if hits > best_hits {
            best_hits = hits;
            best_idx = i;
        }
    }

    let headers = all_rows[best_idx].clone();
    let mut out = Vec::new();
    for row in all_rows.into_iter().skip(best_idx + 1) {
        let mut obj = HashMap::new();
        for (idx, h) in headers.iter().enumerate() {
            if let Some(val) = row.get(idx) {
                obj.insert(h.clone(), val.clone());
            }
        }
        out.push(obj);
    }
    Ok((out, headers))
}

fn json_val_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
        Value::Array(arr) => arr
            .iter()
            .map(json_val_to_string)
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(_) => String::new(),
    }
}

fn parse_json(text: &str) -> Result<(Vec<HashMap<String, String>>, Vec<String>), AppError> {
    let val: Value = serde_json::from_str(text)?;
    let arr = if let Some(a) = val.as_array() {
        a.clone()
    } else if let Some(obj) = val.as_object() {
        let mut found = None;
        for k in ["items", "data", "records", "list", "results", "collections"] {
            if let Some(Value::Array(a)) = obj.get(k) {
                found = Some(a.clone());
                break;
            }
        }
        found.ok_or_else(|| AppError::bad_request("JSON 中未找到记录数组"))?
    } else {
        return Err(AppError::bad_request("不支持的 JSON 顶层结构"));
    };

    let mut headers = Vec::new();
    let mut rows = Vec::new();
    for entry in arr {
        let Some(map) = entry.as_object() else {
            continue;
        };
        let mut flat = HashMap::new();
        if let Some(Value::Object(inner)) = map.get("item") {
            for (k, v) in inner {
                flat.insert(k.clone(), json_val_to_string(v));
            }
        }
        for (k, v) in map {
            if k == "item" {
                continue;
            }
            flat.insert(k.clone(), json_val_to_string(v));
        }
        if headers.is_empty() {
            headers = flat.keys().cloned().collect();
        }
        rows.push(flat);
    }
    Ok((rows, headers))
}

fn detect_type(filename: &str, headers: &[String]) -> String {
    let f = filename.to_ascii_lowercase();
    let h_joined = headers.join(" ").to_ascii_lowercase();
    if f.contains("book") || filename.contains("书") || h_joined.contains("isbn") || h_joined.contains("exclusive shelf") {
        return "book".into();
    }
    if f.contains("game") || filename.contains("游戏") {
        return "game".into();
    }
    if f.contains("anime") || filename.contains("番") || filename.contains("动漫") {
        return "anime".into();
    }
    if f.contains("manga") || filename.contains("漫画") {
        return "manga".into();
    }
    if f.contains("lightnovel") || filename.contains("轻小说") {
        return "lightnovel".into();
    }
    if f.contains("tv") || filename.contains("剧") {
        return "tv".into();
    }
    "movie".into()
}

fn detect_source(filename: &str, headers: &[String]) -> String {
    let f = filename.to_ascii_lowercase();
    let h = headers.join(" ").to_ascii_lowercase();
    if h.contains("exclusive shelf") || h.contains("my rating") || f.contains("goodreads") {
        return "goodreads".into();
    }
    if h.contains("letterboxd uri") || f.contains("letterboxd") {
        return "letterboxd".into();
    }
    if f.contains("neodb") || h.contains("neodb") {
        return "neodb".into();
    }
    if filename.contains("豆瓣") || filename.contains("豆伴") || f.contains("douban") || h.contains("豆瓣") {
        return "douban".into();
    }
    "import".into()
}

pub fn parse_records(
    text: &str,
    filename: &str,
    forced_type: &str,
    forced_status: &str,
) -> Result<(Vec<ItemPatch>, ParseMeta), AppError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(AppError::bad_request("导入内容为空"));
    }
    let is_json = filename.to_ascii_lowercase().ends_with(".json")
        || trimmed.starts_with('[')
        || trimmed.starts_with('{');

    let (raw_rows, headers) = if is_json {
        parse_json(trimmed)?
    } else {
        parse_csv(trimmed)?
    };

    let detected_type = if !forced_type.trim().is_empty() && forced_type != "auto" {
        norm_type(forced_type, "movie")
    } else {
        detect_type(filename, &headers)
    };
    let default_status = if !forced_status.trim().is_empty() && forced_status != "auto" {
        norm_status(forced_status, "done")
    } else {
        "done".to_string()
    };
    let source = detect_source(filename, &headers);
    let mut warnings = Vec::new();
    let mut records = Vec::new();

    for raw in raw_rows {
        let mut mapped: HashMap<&'static str, String> = HashMap::new();
        for (k, v) in raw {
            if let Some(field) = map_header_to_field(&k) {
                let val = v.trim();
                if !val.is_empty() {
                    mapped.entry(field).or_insert_with(|| val.to_string());
                }
            }
        }
        let Some(title) = mapped.get("title").map(|s| clean_text(s, 240)) else {
            continue;
        };
        if title.is_empty() {
            continue;
        }
        let row_type = if !forced_type.trim().is_empty() && forced_type != "auto" {
            detected_type.clone()
        } else if let Some(t) = mapped.get("type") {
            norm_type(t, &detected_type)
        } else {
            detected_type.clone()
        };
        let row_status = if !forced_status.trim().is_empty() && forced_status != "auto" {
            default_status.clone()
        } else if let Some(s) = mapped.get("status") {
            norm_status(s, &default_status)
        } else {
            default_status.clone()
        };
        let link = mapped.get("link").cloned().unwrap_or_default();
        let (inferred_src, inferred_id) = extract_source_from_link(&link);
        let row_source = mapped
            .get("source")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| if !inferred_src.is_empty() { Some(inferred_src) } else { None })
            .unwrap_or_else(|| source.clone());
        let row_source_id = mapped
            .get("source_id")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or(inferred_id);

        records.push(ItemPatch {
            r#type: Some(row_type),
            title: Some(title),
            original_title: mapped.get("original_title").cloned(),
            year: mapped.get("year").and_then(|s| norm_year(s)).map(Value::from),
            creator: mapped.get("creator").cloned(),
            extra: mapped.get("extra").cloned(),
            country: mapped.get("country").cloned(),
            genres: mapped.get("genres").map(|s| clean_tags(s)),
            status: Some(row_status),
            rating: mapped.get("rating").map(|s| Value::from(norm_rating_str(s))),
            external_rating: mapped
                .get("external_rating")
                .map(|s| Value::from(norm_external_rating_str(s))),
            review: mapped.get("review").cloned(),
            summary: mapped.get("summary").cloned(),
            quote: mapped.get("quote").cloned(),
            tags: mapped.get("tags").map(|s| clean_tags(s)),
            cover: mapped.get("cover").cloned(),
            link: if link.is_empty() { None } else { Some(link) },
            watched_at: mapped.get("watched_at").map(|s| norm_date(s)),
            favorite: mapped.get("favorite").map(|s| Value::from(s.clone())),
            source: Some(row_source),
            source_id: if row_source_id.is_empty() { None } else { Some(row_source_id) },
        });
    }

    if records.is_empty() {
        warnings.push("未解析到有效记录，请检查表头是否包含「标题/片名/书名/Title」列".into());
    }

    Ok((
        records,
        ParseMeta {
            format: if is_json { "json".into() } else { "csv".into() },
            detected_type,
            source,
            warnings,
        },
    ))
}

fn dedupe_key(item_type: &str, title: &str, year: Option<i32>) -> (String, String, Option<i32>) {
    let norm_title: String = title
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect();
    (item_type.to_string(), norm_title, year)
}

fn merge_empty_only(existing: &MediaItem, incoming: &ItemPatch) -> Option<ItemPatch> {
    let mut patch = ItemPatch::default();
    let mut changed = false;

    macro_rules! fill_str {
        ($field:ident) => {
            if existing.$field.trim().is_empty() {
                if let Some(ref v) = incoming.$field {
                    if !v.trim().is_empty() {
                        patch.$field = Some(v.clone());
                        changed = true;
                    }
                }
            }
        };
    }

    fill_str!(original_title);
    fill_str!(creator);
    fill_str!(extra);
    fill_str!(country);
    fill_str!(genres);
    fill_str!(review);
    fill_str!(summary);
    fill_str!(quote);
    fill_str!(tags);
    fill_str!(cover);
    fill_str!(link);
    fill_str!(source_id);

    if existing.year.is_none() && incoming.year.is_some() {
        patch.year = incoming.year.clone();
        changed = true;
    }
    if existing.rating <= 0.0 {
        if let Some(ref v) = incoming.rating {
            let r = norm_rating_str(&ItemPatch::value_to_string(v));
            if r > 0.0 {
                patch.rating = Some(Value::from(r));
                changed = true;
            }
        }
    }
    if existing.external_rating <= 0.0 {
        if let Some(ref v) = incoming.external_rating {
            let r = norm_external_rating_str(&ItemPatch::value_to_string(v));
            if r > 0.0 {
                patch.external_rating = Some(Value::from(r));
                changed = true;
            }
        }
    }
    if changed { Some(patch) } else { None }
}

pub fn import_records(
    db: &Database,
    records: Vec<ItemPatch>,
    mode: &str,
    dry_run: bool,
    meta: ParseMeta,
) -> Result<ImportResponse, AppError> {
    let mode = match mode {
        "update" | "merge" => "update",
        "duplicate" => "duplicate",
        _ => "skip",
    };

    let existing = db.list_items(&ItemQuery::default())?;
    let mut by_source_id: HashMap<(String, String), MediaItem> = HashMap::new();
    let mut by_key: HashMap<(String, String, Option<i32>), MediaItem> = HashMap::new();
    for item in existing {
        if !item.source_id.trim().is_empty() {
            by_source_id.insert((item.source.clone(), item.source_id.clone()), item.clone());
        }
        by_key.insert(dedupe_key(&item.r#type, &item.title, item.year), item);
    }

    let total = records.len();
    let mut created = 0usize;
    let mut updated = 0usize;
    let mut skipped = 0usize;
    let mut preview = Vec::new();

    for rec in records {
        let title = rec.title.clone().unwrap_or_default();
        let item_type = rec.r#type.clone().unwrap_or_else(|| meta.detected_type.clone());
        let status = rec.status.clone().unwrap_or_else(|| "done".into());
        let rating = rec
            .rating
            .as_ref()
            .map(|v| norm_rating_str(&ItemPatch::value_to_string(v)))
            .unwrap_or(0.0);
        let year = rec
            .year
            .as_ref()
            .and_then(|v| norm_year(&ItemPatch::value_to_string(v)));
        let creator = rec.creator.clone().unwrap_or_default();
        let src = rec.source.clone().unwrap_or_default();
        let sid = rec.source_id.clone().unwrap_or_default();

        let matched = if !sid.is_empty() {
            by_source_id.get(&(src.clone(), sid.clone())).cloned()
        } else {
            None
        }
        .or_else(|| by_key.get(&dedupe_key(&item_type, &title, year)).cloned());

        let action = match (matched, mode) {
            (Some(_), "skip") => {
                skipped += 1;
                "skip"
            }
            (Some(exist), "update") => {
                if let Some(patch) = merge_empty_only(&exist, &rec) {
                    if !dry_run {
                        let _ = db.update_item(exist.id, &patch)?;
                    }
                    updated += 1;
                    "update"
                } else {
                    skipped += 1;
                    "skip"
                }
            }
            _ => {
                if !dry_run {
                    let ins = db.insert_item(&rec)?;
                    if !ins.source_id.is_empty() {
                        by_source_id.insert((ins.source.clone(), ins.source_id.clone()), ins.clone());
                    }
                    by_key.insert(dedupe_key(&ins.r#type, &ins.title, ins.year), ins);
                }
                created += 1;
                "create"
            }
        };

        if preview.len() < 12 {
            preview.push(ImportPreviewRow {
                title,
                r#type: item_type,
                status,
                rating,
                year,
                creator,
                action: action.to_string(),
            });
        }
    }

    let type_lbl = type_label(&meta.detected_type).to_string();
    Ok(ImportResponse {
        total,
        created,
        updated,
        skipped,
        mode: mode.to_string(),
        dry_run,
        preview,
        format: meta.format,
        r#type: meta.detected_type,
        type_label: type_lbl,
        source: meta.source,
        warnings: meta.warnings,
    })
}

pub fn export_csv(items: &[MediaItem]) -> Result<Vec<u8>, AppError> {
    let mut buf = Vec::new();
    buf.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    {
        let mut wtr = csv::Writer::from_writer(&mut buf);
        wtr.write_record([
            "标题",
            "原名",
            "类型",
            "年份",
            "作者/导演",
            "附加信息",
            "国家/地区",
            "题材",
            "状态",
            "个人评分",
            "外部评分",
            "观后感",
            "简介",
            "摘录",
            "标签",
            "封面",
            "链接",
            "记录日期",
            "特别喜欢",
            "来源",
        ])?;
        for item in items {
            wtr.write_record([
                item.title.as_str(),
                item.original_title.as_str(),
                type_label(&item.r#type),
                &item.year.map(|y| y.to_string()).unwrap_or_default(),
                item.creator.as_str(),
                item.extra.as_str(),
                item.country.as_str(),
                item.genres.as_str(),
                status_export_label(&item.r#type, &item.status),
                &if item.rating > 0.0 { format!("{:.1}", item.rating) } else { String::new() },
                &if item.external_rating > 0.0 { format!("{:.1}", item.external_rating) } else { String::new() },
                item.review.as_str(),
                item.summary.as_str(),
                item.quote.as_str(),
                item.tags.as_str(),
                item.cover.as_str(),
                item.link.as_str(),
                item.watched_at.as_str(),
                if item.favorite != 0 { "是" } else { "" },
                item.source.as_str(),
            ])?;
        }
        wtr.flush()?;
    }
    Ok(buf)
}

pub fn export_json(items: &[MediaItem]) -> Result<Vec<u8>, AppError> {
    let payload = json!({
        "exported_at": now_iso(),
        "count": items.len(),
        "items": items,
    });
    Ok(serde_json::to_vec_pretty(&payload)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_and_parse_csv() {
        let csv_str = "\u{feff}书名,作者,评分,状态,年份\n百年孤独,马尔克斯,力荐,读过,1967\n";
        let (decoded, enc) = decode_bytes(csv_str.as_bytes());
        assert_eq!(enc, "utf-8-bom");
        let (recs, meta) = parse_records(&decoded, "books.csv", "", "").unwrap();
        assert_eq!(meta.detected_type, "book");
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].title.as_deref(), Some("百年孤独"));
        assert_eq!(recs[0].status.as_deref(), Some("done"));
    }

    #[test]
    fn test_parse_json_and_export() {
        let json_str = r#"{"items":[{"title":"一一","type":"movie","rating":5,"status":"done"}]}"#;
        let (recs, meta) = parse_records(json_str, "export.json", "", "").unwrap();
        assert_eq!(meta.format, "json");
        assert_eq!(recs.len(), 1);

        let dir = std::env::temp_dir().join(format!("medialog_io_test_{}", std::process::id()));
        let db = Database::new(dir.clone());
        db.init_db().unwrap();
        let report = import_records(&db, recs, "skip", false, meta).unwrap();
        assert_eq!(report.created, 1);

        let items = db.list_items(&ItemQuery::default()).unwrap();
        let csv_bytes = export_csv(&items).unwrap();
        assert!(csv_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let json_bytes = export_json(&items).unwrap();
        assert!(String::from_utf8(json_bytes).unwrap().contains("一一"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
