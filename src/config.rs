//! Settings remembered between runs, stored as JSON in
//! `%APPDATA%\manga-gallery\config.json`.

use std::fs;
use std::path::PathBuf;

use serde_json::{json, Value};

const DEFAULT_COMICS_DIR: &str = "D:\\manga";

pub struct Config {
    /// Folder scanned for comics.
    pub path: String,
    /// Gallery sort key: `name`, `mtime` or `pageCount`.
    pub sort_by: String,
    /// Gallery sort direction: `asc` or `desc`.
    pub sort_dir: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            path: DEFAULT_COMICS_DIR.to_string(),
            sort_by: "mtime".to_string(),
            sort_dir: "desc".to_string(),
        }
    }
}

fn config_file() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").or_else(|| std::env::var_os("LOCALAPPDATA"))?;
    Some(PathBuf::from(base).join("manga-gallery").join("config.json"))
}

impl Config {
    /// Loads the saved settings; anything missing or invalid keeps its default.
    pub fn load() -> Self {
        let mut config = Self::default();
        let saved: Value = config_file()
            .and_then(|file| fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null);
        let text = |key: &str| saved.get(key).and_then(Value::as_str).filter(|v| !v.is_empty());

        if let Some(path) = text("path") {
            config.path = path.to_string();
        }
        if let Some(v) = text("sortBy").filter(|v| ["name", "mtime", "pageCount"].contains(v)) {
            config.sort_by = v.to_string();
        }
        if let Some(v) = text("sortDir").filter(|v| ["asc", "desc"].contains(v)) {
            config.sort_dir = v.to_string();
        }
        config
    }

    pub fn save(&self) {
        let Some(file) = config_file() else { return };
        let data = json!({ "path": self.path, "sortBy": self.sort_by, "sortDir": self.sort_dir });
        let result = fs::create_dir_all(file.parent().unwrap()).and_then(|_| {
            // Write to a temp file first so a crash never leaves a broken config.
            let tmp = file.with_extension("json.tmp");
            fs::write(&tmp, serde_json::to_vec_pretty(&data).unwrap())?;
            fs::rename(&tmp, &file)
        });
        if let Err(e) = result {
            eprintln!("Could not save settings to {}: {e}", file.display());
        }
    }
}
