use std::fs;
use std::path::{Path, PathBuf};

pub fn load() -> Vec<String> {
    let Ok(text) = fs::read_to_string(store_path()) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&text)
        .unwrap_or_default()
        .into_iter()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty() && !is_drive_root(path))
        .collect()
}

pub fn save(paths: &[String]) -> Result<(), String> {
    let path = store_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(paths).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| e.to_string())
}

pub fn normalize(path: &str) -> String {
    let mut value = path.trim().trim_matches('"').replace('/', "\\");
    while value.len() > 3 && value.ends_with('\\') {
        value.pop();
    }
    value.to_lowercase()
}

pub fn is_drive_root(path: &str) -> bool {
    let value = normalize(path);
    let bytes = value.as_bytes();
    bytes.len() == 2 && bytes[1] == b':' || bytes.len() == 3 && bytes[1] == b':' && bytes[2] == b'\\'
}

pub fn prepared(paths: &[String]) -> Vec<String> {
    paths.iter().map(|path| normalize(path)).collect()
}

pub fn covers(path: &Path, ignored: &[String]) -> bool {
    if ignored.is_empty() {
        return false;
    }
    let current = normalize(&path.to_string_lossy());
    ignored.iter().any(|item| {
        current == *item
            || current.len() > item.len()
                && current.as_bytes()[item.len()] == b'\\'
                && current.starts_with(item.as_str())
    })
}

fn store_path() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| std::env::temp_dir().display().to_string());
    PathBuf::from(base).join("DiskFlow").join("ignored.json")
}
