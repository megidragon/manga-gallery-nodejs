//! HTTP server: port of the original Express `server.js`.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::UNIX_EPOCH;

use axum::body::Bytes;
use axum::extract::{Query, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};
use tower::ServiceExt;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

const DEFAULT_COMICS_DIR: &str = "D:\\manga";

// Front-end assets are embedded in the executable.
const INDEX_HTML: &str = include_str!("../public/index.html");
const SCRIPT_JS: &str = include_str!("../public/script.js");
const STYLE_CSS: &str = include_str!("../public/style.css");
const FAVICON: &[u8] = include_bytes!("../assets/icon.ico");

type ComicsDir = Arc<RwLock<String>>;

pub fn run(listener: std::net::TcpListener) {
    let dir: ComicsDir = Arc::new(RwLock::new(DEFAULT_COMICS_DIR.to_string()));

    // `/comics/*` serves files from the *current* comics directory.
    let comics_dir = dir.clone();
    let comics_files = tower::service_fn(move |req: Request| {
        let root = verbatim(&resolve(Path::new(&*comics_dir.read().unwrap())));
        ServeDir::new(root).oneshot(req)
    });

    let app = Router::new()
        .route("/", get(|| asset("text/html; charset=utf-8", INDEX_HTML)))
        .route("/index.html", get(|| asset("text/html; charset=utf-8", INDEX_HTML)))
        .route("/script.js", get(|| asset("text/javascript; charset=utf-8", SCRIPT_JS)))
        .route("/style.css", get(|| asset("text/css; charset=utf-8", STYLE_CSS)))
        .route("/favicon.ico", get(|| asset("image/x-icon", FAVICON)))
        .route("/api/settings", get(get_settings).post(post_settings))
        .route("/api/comics", get(list_comics))
        .route("/api/comic", get(get_comic))
        .nest_service("/comics", comics_files)
        .layer(CorsLayer::permissive())
        .with_state(dir);

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    runtime.block_on(async move {
        listener.set_nonblocking(true).expect("nonblocking listener");
        let listener = tokio::net::TcpListener::from_std(listener).expect("tokio listener");
        println!("Server is running on http://localhost:{}", listener.local_addr().unwrap().port());
        axum::serve(listener, app).await.expect("server error");
    });
}

async fn asset(content_type: &'static str, body: impl Into<Bytes>) -> Response {
    ([(header::CONTENT_TYPE, content_type)], body.into()).into_response()
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

// ---------------------------------------------------------------- settings

async fn get_settings(State(dir): State<ComicsDir>) -> Json<Value> {
    Json(json!({ "path": *dir.read().unwrap() }))
}

async fn post_settings(State(dir): State<ComicsDir>, body: Bytes) -> Response {
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match body.get("path").and_then(Value::as_str) {
        Some(new_path)
            if !new_path.is_empty() && verbatim(&resolve(Path::new(new_path))).exists() =>
        {
            *dir.write().unwrap() = new_path.to_string();
            println!("Comics directory updated to: {new_path}");
            Json(json!({ "success": true, "path": new_path })).into_response()
        }
        _ => error(StatusCode::BAD_REQUEST, "Invalid directory path"),
    }
}

// ------------------------------------------------------------------ comics

async fn list_comics(State(dir): State<ComicsDir>) -> Response {
    let root = verbatim(&resolve(Path::new(&*dir.read().unwrap())));
    match tokio::task::spawn_blocking(move || {
        let mut results = Vec::new();
        find_comics(&root, "", &mut results);
        results
    })
    .await
    {
        Ok(comics) => Json(comics).into_response(),
        Err(e) => {
            eprintln!("Error scanning comics: {e}");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Failed to list comics")
        }
    }
}

/// Recursively finds every folder that directly contains images.
/// `relative` is the URL-style (forward slash) path from the comics root.
fn find_comics(dir: &Path, relative: &str, results: &mut Vec<Value>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("Could not read directory {}: {e}", dir.display());
            return;
        }
    };

    let mut images = Vec::new();
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            subdirs.push(name);
        } else if is_image(&name) {
            images.push(name);
        }
    }

    if !images.is_empty() {
        images.sort_by(|a, b| natural_compare(a, b));
        let mtime = fs::metadata(dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        results.push(json!({
            "name": base_name(dir),
            "path": relative,
            "cover": image_url(relative, &images[0]),
            "pageCount": images.len(),
            "mtime": mtime,
        }));
    }

    for subdir in subdirs {
        let sub_relative = if relative.is_empty() {
            subdir.clone()
        } else {
            format!("{relative}/{subdir}")
        };
        find_comics(&dir.join(&subdir), &sub_relative, results);
    }
}

async fn get_comic(
    State(dir): State<ComicsDir>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let relative = query.get("path").cloned().unwrap_or_default();
    let root = dir.read().unwrap().clone();
    tokio::task::spawn_blocking(move || comic_details(&root, &relative))
        .await
        .unwrap_or_else(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Failed to get comic details"))
}

fn comic_details(root: &str, relative: &str) -> Response {
    // Resolve lexically (like Node's path.resolve) and make sure the result
    // stays inside the comics directory, to prevent directory traversal.
    // Names containing "..." (e.g. "Barete Ite...") remain valid.
    let root = resolve(Path::new(root));
    let comic_path = resolve(&root.join(relative));
    if !comic_path.starts_with(&root) {
        return error(StatusCode::BAD_REQUEST, "Invalid path");
    }
    let comic_path = verbatim(&comic_path);
    if !comic_path.exists() {
        return error(StatusCode::NOT_FOUND, "Comic not found");
    }

    let entries = match fs::read_dir(&comic_path) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("Error reading comic directory: {e}");
            return error(StatusCode::INTERNAL_SERVER_ERROR, "Failed to get comic details");
        }
    };
    let mut files: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| is_image(name))
        .collect();
    files.sort_by(|a, b| natural_compare(a, b));

    let url_path = relative.replace('\\', "/");
    let images: Vec<String> = files.iter().map(|f| image_url(&url_path, f)).collect();
    Json(json!({ "name": base_name(&comic_path), "images": images })).into_response()
}

// ----------------------------------------------------------------- helpers

/// Lexically resolves `path` to an absolute, normalized path (like Node's
/// `path.resolve`), without touching the file system. Unlike
/// `std::path::absolute` it keeps trailing dots in names ("Barete Ite...").
fn resolve(path: &Path) -> PathBuf {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Converts an absolute path to its verbatim (`\\?\`) form so Windows does
/// not "fix" names ending in dots or spaces when we access them.
fn verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if !cfg!(windows) || text.starts_with(r"\\?\") {
        path.to_path_buf()
    } else if let Some(unc) = text.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{unc}"))
    } else {
        PathBuf::from(format!(r"\\?\{text}"))
    }
}

fn image_url(url_path: &str, file: &str) -> String {
    if url_path.is_empty() {
        format!("/comics/{file}")
    } else {
        format!("/comics/{url_path}/{file}")
    }
}

fn base_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Equivalent of `/\.(jpg|jpeg|png|gif|webp|svg)$/i`.
fn is_image(name: &str) -> bool {
    const EXTENSIONS: [&str; 6] = ["jpg", "jpeg", "png", "gif", "webp", "svg"];
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Natural (numeric-aware, case-insensitive) ordering so pages go
/// 1, 2, ... 9, 10, 11 ... 100 instead of 1, 10, 100, 11, 2 ...
/// Mirrors `Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })`:
/// whitespace < punctuation < digits < letters.
fn natural_compare(a: &str, b: &str) -> Ordering {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (start_a, start_b) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() { i += 1; }
            while j < b.len() && b[j].is_ascii_digit() { j += 1; }
            let num_a = trim_zeros(&a[start_a..i]);
            let num_b = trim_zeros(&b[start_b..j]);
            let ord = num_a.len().cmp(&num_b.len()).then_with(|| num_a.cmp(num_b));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = char_key(a[i]).cmp(&char_key(b[j]));
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn trim_zeros(digits: &[char]) -> &[char] {
    let first = digits.iter().position(|&c| c != '0').unwrap_or(digits.len());
    &digits[first..]
}

fn char_key(c: char) -> (u8, char) {
    let class = if c.is_whitespace() {
        0
    } else if c.is_ascii_punctuation() {
        1
    } else if c.is_ascii_digit() {
        2
    } else {
        3
    };
    (class, c.to_lowercase().next().unwrap_or(c))
}
