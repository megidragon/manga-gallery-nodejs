//! Serves the app to the embedded webview through the private `app://`
//! protocol. Port of the original Express `server.js`, but without any
//! network socket: nothing listens on a port, so Windows never asks for
//! firewall / network permissions.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::UNIX_EPOCH;

use serde_json::{json, Value};
use wry::http::{header, Method, Request, Response, StatusCode};

use crate::config::Config;

// Front-end assets are embedded in the executable.
const INDEX_HTML: &str = include_str!("../public/index.html");
const SCRIPT_JS: &str = include_str!("../public/script.js");
const STYLE_CSS: &str = include_str!("../public/style.css");
const FAVICON: &[u8] = include_bytes!("../assets/icon.ico");
const FONT_LATIN: &[u8] = include_bytes!("../public/fonts/outfit-latin-wght-normal.woff2");
const FONT_LATIN_EXT: &[u8] = include_bytes!("../public/fonts/outfit-latin-ext-wght-normal.woff2");

pub type Body = Cow<'static, [u8]>;
pub type Shared = Arc<RwLock<Config>>;

/// Routes one request from the webview.
pub fn handle(state: &Shared, request: &Request<Vec<u8>>) -> Response<Body> {
    let path = percent_decode(request.uri().path(), false);
    let query = request.uri().query().unwrap_or("");
    let method = request.method();

    match (method, path.as_str()) {
        (&Method::GET, "/" | "/index.html") => asset("text/html; charset=utf-8", INDEX_HTML.as_bytes()),
        (&Method::GET, "/script.js") => asset("text/javascript; charset=utf-8", SCRIPT_JS.as_bytes()),
        (&Method::GET, "/style.css") => asset("text/css; charset=utf-8", STYLE_CSS.as_bytes()),
        (&Method::GET, "/favicon.ico") => asset("image/x-icon", FAVICON),
        (&Method::GET, "/fonts/outfit-latin-wght-normal.woff2") => asset("font/woff2", FONT_LATIN),
        (&Method::GET, "/fonts/outfit-latin-ext-wght-normal.woff2") => asset("font/woff2", FONT_LATIN_EXT),
        (&Method::GET, "/api/settings") => get_settings(state),
        (&Method::POST, "/api/settings") => post_settings(state, request.body()),
        (&Method::POST, "/api/preferences") => post_preferences(state, request.body()),
        (&Method::GET, "/api/comics") => list_comics(state),
        (&Method::GET, "/api/comic") => get_comic(state, &query_param(query, "path").unwrap_or_default()),
        (&Method::GET, p) if p.starts_with("/comics/") => comic_file(state, &p["/comics/".len()..]),
        _ => status(StatusCode::NOT_FOUND, "text/plain", b"Not found"),
    }
}

fn status(code: StatusCode, content_type: &str, body: impl Into<Body>) -> Response<Body> {
    Response::builder()
        .status(code)
        .header(header::CONTENT_TYPE, content_type)
        .body(body.into())
        .unwrap()
}

fn asset(content_type: &str, body: &'static [u8]) -> Response<Body> {
    status(StatusCode::OK, content_type, body)
}

fn json_response(code: StatusCode, value: Value) -> Response<Body> {
    status(code, "application/json; charset=utf-8", value.to_string().into_bytes())
}

fn error(code: StatusCode, message: &str) -> Response<Body> {
    json_response(code, json!({ "error": message }))
}

// ---------------------------------------------------------------- settings

fn get_settings(state: &Shared) -> Response<Body> {
    let config = state.read().unwrap();
    json_response(
        StatusCode::OK,
        json!({ "path": config.path, "sortBy": config.sort_by, "sortDir": config.sort_dir }),
    )
}

fn post_settings(state: &Shared, body: &[u8]) -> Response<Body> {
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match body.get("path").and_then(Value::as_str) {
        Some(new_path)
            if !new_path.is_empty() && verbatim(&resolve(Path::new(new_path))).exists() =>
        {
            let mut config = state.write().unwrap();
            config.path = new_path.to_string();
            config.save();
            println!("Comics directory updated to: {new_path}");
            json_response(StatusCode::OK, json!({ "success": true, "path": new_path }))
        }
        _ => error(StatusCode::BAD_REQUEST, "Invalid directory path"),
    }
}

/// Remembers the gallery's sort order: `{ "sortBy": "...", "sortDir": "asc|desc" }`.
fn post_preferences(state: &Shared, body: &[u8]) -> Response<Body> {
    let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let sort_by = body.get("sortBy").and_then(Value::as_str);
    let sort_dir = body.get("sortDir").and_then(Value::as_str);
    let valid_by = sort_by.is_none_or(|v| ["name", "mtime", "pageCount"].contains(&v));
    let valid_dir = sort_dir.is_none_or(|v| ["asc", "desc"].contains(&v));
    if !valid_by || !valid_dir {
        return error(StatusCode::BAD_REQUEST, "Invalid preferences");
    }
    let mut config = state.write().unwrap();
    if let Some(v) = sort_by {
        config.sort_by = v.to_string();
    }
    if let Some(v) = sort_dir {
        config.sort_dir = v.to_string();
    }
    config.save();
    json_response(StatusCode::OK, json!({ "success": true }))
}

// ------------------------------------------------------------------ comics

fn comics_root(state: &Shared) -> PathBuf {
    resolve(Path::new(&state.read().unwrap().path))
}

fn list_comics(state: &Shared) -> Response<Body> {
    let mut results = Vec::new();
    find_comics(&verbatim(&comics_root(state)), "", &mut results);
    json_response(StatusCode::OK, Value::Array(results))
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

fn get_comic(state: &Shared, relative: &str) -> Response<Body> {
    let Some(comic_path) = inside_root(&comics_root(state), relative) else {
        return error(StatusCode::BAD_REQUEST, "Invalid path");
    };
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
    json_response(StatusCode::OK, json!({ "name": base_name(&comic_path), "images": images }))
}

/// Serves an image (or any file) from the current comics directory.
fn comic_file(state: &Shared, relative: &str) -> Response<Body> {
    let not_found = || status(StatusCode::NOT_FOUND, "text/plain", b"Not found".as_slice());
    let Some(path) = inside_root(&comics_root(state), relative) else {
        return not_found();
    };
    match fs::read(&path) {
        Ok(bytes) => Response::builder()
            .header(header::CONTENT_TYPE, mime_type(relative))
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::Owned(bytes))
            .unwrap(),
        Err(_) => not_found(),
    }
}

/// Joins `relative` to `root` and returns the (verbatim) path only if it stays
/// inside `root`: prevents directory traversal while still allowing names
/// that contain "..." (e.g. "Barete Ite...").
fn inside_root(root: &Path, relative: &str) -> Option<PathBuf> {
    let path = resolve(&root.join(relative));
    path.starts_with(root).then(|| verbatim(&path))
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

const IMAGE_TYPES: [(&str, &str); 6] = [
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("png", "image/png"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("svg", "image/svg+xml"),
];

fn extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, ext)| ext)
}

/// Equivalent of `/\.(jpg|jpeg|png|gif|webp|svg)$/i`.
fn is_image(name: &str) -> bool {
    let ext = extension(name);
    IMAGE_TYPES.iter().any(|(e, _)| ext.eq_ignore_ascii_case(e))
}

fn mime_type(name: &str) -> &'static str {
    let ext = extension(name);
    IMAGE_TYPES
        .iter()
        .find(|(e, _)| ext.eq_ignore_ascii_case(e))
        .map_or("application/octet-stream", |(_, mime)| mime)
}

/// Decodes `%XX` escapes (and `+` as space in query strings) as UTF-8.
fn percent_decode(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' if plus_as_space => out.push(b' '),
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(k, true) == key).then(|| percent_decode(v, true))
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    fn call(state: &Shared, method: &str, uri: &str, body: &str) -> (u16, String) {
        let request = Request::builder()
            .method(method)
            .uri(format!("app://localhost{uri}"))
            .body(body.as_bytes().to_vec())
            .unwrap();
        let response = handle(state, &request);
        (response.status().as_u16(), String::from_utf8_lossy(response.body()).into_owned())
    }

    fn library() -> (PathBuf, Shared) {
        let root = std::env::temp_dir().join(format!("manga-gallery-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["Serie A/Vol 2", "Barete Ite...", "日本語 ñandú", "vacio"] {
            fs::create_dir_all(verbatim(&resolve(&root.join(dir)))).unwrap();
        }
        for page in ["10.jpg", "2.jpg", "1.jpg", "notes.txt"] {
            fs::write(root.join("Serie A/Vol 2").join(page), page).unwrap();
        }
        fs::write(verbatim(&root.join("Barete Ite...").join("p1.png")), "png").unwrap();
        fs::write(root.join("日本語 ñandú/001.webp"), "webp").unwrap();
        fs::write(root.with_extension("secret"), "secret").unwrap();
        // Keep the user's real settings untouched.
        std::env::set_var("APPDATA", root.join("appdata"));
        let config = Config { path: root.to_string_lossy().into_owned(), ..Config::default() };
        (root, Arc::new(RwLock::new(config)))
    }

    #[test]
    fn api_matches_original_server() {
        let (root, state) = library();

        let (code, body) = call(&state, "GET", "/api/comics", "");
        assert_eq!(code, 200);
        let comics: Value = serde_json::from_str(&body).unwrap();
        let names: Vec<&str> = comics.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"Vol 2") && names.contains(&"Barete Ite...") && names.contains(&"日本語 ñandú"));
        let vol2 = comics.as_array().unwrap().iter().find(|c| c["name"] == "Vol 2").unwrap();
        assert_eq!(vol2["cover"], "/comics/Serie A/Vol 2/1.jpg");
        assert_eq!(vol2["pageCount"], 3);
        assert_eq!(vol2["path"], "Serie A/Vol 2");

        let (code, body) = call(&state, "GET", "/api/comic?path=Serie%20A%2FVol%202", "");
        assert_eq!(code, 200);
        assert_eq!(body, r#"{"name":"Vol 2","images":["/comics/Serie A/Vol 2/1.jpg","/comics/Serie A/Vol 2/2.jpg","/comics/Serie A/Vol 2/10.jpg"]}"#);
        assert_eq!(call(&state, "GET", "/api/comic?path=Barete%20Ite...", "").0, 200);
        assert_eq!(call(&state, "GET", "/api/comic?path=vacio", "").1, r#"{"name":"vacio","images":[]}"#);
        assert_eq!(call(&state, "GET", "/api/comic?path=..", "").0, 400);
        assert_eq!(call(&state, "GET", "/api/comic?path=..%2F..%2F", "").0, 400);
        assert_eq!(call(&state, "GET", "/api/comic?path=C%3A%5CWindows", "").0, 400);
        assert_eq!(call(&state, "GET", "/api/comic?path=nope", "").0, 404);

        // Image files, including names the browser percent-encodes.
        assert_eq!(call(&state, "GET", "/comics/Serie%20A/Vol%202/10.jpg", "").1, "10.jpg");
        assert_eq!(call(&state, "GET", "/comics/Barete%20Ite.../p1.png", "").1, "png");
        assert_eq!(call(&state, "GET", "/comics/%E6%97%A5%E6%9C%AC%E8%AA%9E%20%C3%B1and%C3%BA/001.webp", "").1, "webp");
        let secret = format!("/comics/..%2F{}", root.with_extension("secret").file_name().unwrap().to_string_lossy());
        assert_eq!(call(&state, "GET", &secret, "").0, 404);

        // Static assets.
        assert_eq!(call(&state, "GET", "/", "").0, 200);
        assert_eq!(call(&state, "GET", "/script.js", "").0, 200);
        assert_eq!(call(&state, "GET", "/fonts/outfit-latin-wght-normal.woff2", "").0, 200);
        assert!(!call(&state, "GET", "/", "").1.contains("googleapis"));
        assert_eq!(call(&state, "GET", "/nope", "").0, 404);

        // Settings: invalid paths are rejected, valid ones are saved to disk.
        assert_eq!(call(&state, "POST", "/api/settings", r#"{"path":"Z:/nope"}"#).0, 400);
        assert_eq!(call(&state, "POST", "/api/settings", "garbage").0, 400);
        let sub = root.join("Serie A").to_string_lossy().replace('\\', "/");
        assert_eq!(call(&state, "POST", "/api/settings", &format!(r#"{{"path":"{sub}"}}"#)).0, 200);
        assert_eq!(call(&state, "POST", "/api/preferences", r#"{"sortBy":"pageCount","sortDir":"asc"}"#).0, 200);
        assert_eq!(call(&state, "POST", "/api/preferences", r#"{"sortBy":"evil"}"#).0, 400);

        let reloaded = Config::load();
        assert_eq!(reloaded.path, sub);
        assert_eq!((reloaded.sort_by.as_str(), reloaded.sort_dir.as_str()), ("pageCount", "asc"));
        let (_, body) = call(&state, "GET", "/api/settings", "");
        assert_eq!(body, format!(r#"{{"path":"{sub}","sortBy":"pageCount","sortDir":"asc"}}"#));

        let _ = fs::remove_dir_all(verbatim(&root));
        let _ = fs::remove_file(root.with_extension("secret"));
    }

    #[test]
    fn natural_sort() {
        let mut names = vec!["10.jpg", "2.jpg", "Page 3.jpg", "1.jpg", "page 20.jpg", "100.jpg", "_c.jpg"];
        names.sort_by(|a, b| natural_compare(a, b));
        assert_eq!(names, ["_c.jpg", "1.jpg", "2.jpg", "10.jpg", "100.jpg", "Page 3.jpg", "page 20.jpg"]);
    }
}
