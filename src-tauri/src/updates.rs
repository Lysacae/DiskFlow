use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tauri::AppHandle;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

const GITHUB_REPO: &str = "Lysacae/DiskFlow";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestUpdate {
    pub version: Option<String>,
    pub notes: String,
    pub download_url: Option<String>,
    pub filename: Option<String>,
}

type Version = (u32, u32, u32, u32);

const DISPLAY_VERSION: &str = "0.1.0.01";

struct ListedRelease {
    version: Version,
    label: String,
    body: String,
    download_url: Option<String>,
    filename: Option<String>,
}

#[tauri::command]
pub fn app_version() -> String {
    DISPLAY_VERSION.to_string()
}

#[tauri::command]
pub fn latest_update(current_version: Option<String>) -> Result<LatestUpdate, String> {
    let current = current_version
        .as_deref()
        .and_then(parse_semver)
        .or_else(|| parse_semver(DISPLAY_VERSION))
        .unwrap_or((0, 0, 0, 0));
    let raw = fetch_github_releases()?;
    let releases: Vec<ListedRelease> = raw.iter().filter_map(parse_listed_release).collect();
    let Some(latest) = releases.iter().max_by(|a, b| a.version.cmp(&b.version)) else {
        return Ok(empty_update());
    };
    if latest.download_url.is_none() {
        return Ok(empty_update());
    }
    Ok(LatestUpdate {
        version: Some(latest.label.clone()),
        notes: aggregate_newer_notes(current, &releases),
        download_url: latest.download_url.clone(),
        filename: latest.filename.clone(),
    })
}

#[tauri::command]
pub fn open_update_url(url: String) -> Result<(), String> {
    crate::actions::open_project_url(&url)
}

#[tauri::command]
pub async fn download_and_run_update(app: AppHandle, url: String) -> Result<(), String> {
    if !url.starts_with("https://github.com/Lysacae/DiskFlow/releases/download/")
        && !url.starts_with("https://github.com/Lysacae/DiskFlow/releases/latest/download/")
    {
        return Err("Adresse de mise à jour non autorisée.".into());
    }
    let installed = is_installed_copy();
    let (path, run_setup) = download_update_file(&url, installed).await?;
    if run_setup {
        schedule_nsis_upgrade(&path)?;
    } else {
        let current = std::env::current_exe().map_err(|e| e.to_string())?;
        schedule_portable_replace(&path, &current)?;
    }
    let app_for_exit = app.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(700));
        app_for_exit.exit(0);
    });
    Ok(())
}

async fn download_update_file(url: &str, installed: bool) -> Result<(PathBuf, bool), String> {
    if installed || !looks_like_setup(url) {
        let path = save_download(url).await?;
        return Ok((path, looks_like_setup(url) || installed));
    }
    let portable_url = portable_asset_url(url);
    match save_download(&portable_url).await {
        Ok(path) => Ok((path, false)),
        Err(_) => {
            let path = save_download(url).await?;
            Ok((path, true))
        }
    }
}

async fn save_download(url: &str) -> Result<PathBuf, String> {
    let url_owned = url.to_string();
    let bytes = tauri::async_runtime::spawn_blocking(move || download_bytes(&url_owned))
        .await
        .map_err(|e| e.to_string())??;
    let mut path = std::env::temp_dir();
    path.push(safe_file_name(url));
    let mut file = fs::File::create(&path).map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

fn download_bytes(url: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(600))
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "diskflow-desktop/1.0")
        .call()
        .map_err(|e| format!("Téléchargement impossible : {e}"))?;
    let mut reader = response.into_reader();
    let mut bytes = Vec::new();
    std::io::copy(&mut reader, &mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() < 1024 {
        return Err("Fichier de mise à jour vide ou incomplet.".into());
    }
    Ok(bytes)
}

fn fetch_github_releases() -> Result<Vec<Value>, String> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases?per_page=100");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let response = agent
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "diskflow-desktop/1.0")
        .call();
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(404, _)) => return Ok(Vec::new()),
        Err(e) => return Err(format!("Impossible de vérifier les mises à jour ({e})")),
    };
    if !(200..300).contains(&response.status()) {
        return Err(format!("GitHub Releases indisponible ({})", response.status()));
    }
    let data: Value = response
        .into_json()
        .map_err(|e| format!("Réponse GitHub invalide : {e}"))?;
    data.as_array()
        .cloned()
        .ok_or_else(|| "Réponse GitHub invalide.".into())
}

fn parse_listed_release(data: &Value) -> Option<ListedRelease> {
    if data.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
        return None;
    }
    if data.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false) {
        return None;
    }
    let tag = data.get("tag_name").and_then(|v| v.as_str())?;
    let version = parse_semver(tag)?;
    let label = format!(
        "{}.{}.{}.{:02}",
        version.0, version.1, version.2, version.3
    );
    let body = data.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (download_url, filename) = pick_setup_asset(data);
    Some(ListedRelease {
        version,
        label,
        body,
        download_url,
        filename,
    })
}

fn pick_setup_asset(release: &Value) -> (Option<String>, Option<String>) {
    let assets = release
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let asset = assets
        .iter()
        .find(|a| {
            a.get("name").and_then(|n| n.as_str()).is_some_and(|n| {
                let lower = n.to_lowercase();
                lower.contains("setup") && lower.ends_with(".exe")
            })
        })
        .or_else(|| {
            assets.iter().find(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .is_some_and(|n| n.to_lowercase().ends_with(".exe"))
            })
        });
    let download_url = asset
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let filename = asset
        .and_then(|a| a.get("name"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    (download_url, filename)
}

fn aggregate_newer_notes(current: Version, releases: &[ListedRelease]) -> String {
    let mut newer: Vec<&ListedRelease> = releases.iter().filter(|rel| rel.version > current).collect();
    newer.sort_by(|a, b| a.version.cmp(&b.version));
    newer
        .into_iter()
        .filter_map(|rel| {
            let body = rel.body.trim();
            if body.is_empty() {
                None
            } else {
                Some(format!("Version {}\n\n{body}", rel.label))
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn parse_semver(raw: &str) -> Option<Version> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let trimmed = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut nums = [0u32; 4];
    let mut count = 0usize;
    for part in trimmed.split('.') {
        if count >= 4 {
            break;
        }
        if part.is_empty() {
            return None;
        }
        nums[count] = part.parse().ok()?;
        count += 1;
    }
    if count < 2 {
        return None;
    }
    Some((nums[0], nums[1], nums[2], nums[3]))
}

fn empty_update() -> LatestUpdate {
    LatestUpdate {
        version: None,
        notes: String::new(),
        download_url: None,
        filename: None,
    }
}

fn looks_like_setup(url: &str) -> bool {
    let name = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    name.contains("setup") && name.ends_with(".exe")
}

fn portable_asset_url(setup_url: &str) -> String {
    match setup_url.rsplit_once('/') {
        Some((base, _)) => format!("{base}/DiskFlow.exe"),
        None => setup_url.to_string(),
    }
}

fn safe_file_name(url: &str) -> String {
    let name = url
        .split('/')
        .next_back()
        .unwrap_or("DiskFlow-update.exe")
        .split('?')
        .next()
        .unwrap_or("DiskFlow-update.exe");
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.to_ascii_lowercase().ends_with(".exe") {
        cleaned
    } else {
        "DiskFlow-update.exe".into()
    }
}

fn ps_quote(value: &str) -> String {
    value.replace('\'', "''")
}

fn schedule_nsis_upgrade(installer: &Path) -> Result<(), String> {
    let installer = ps_quote(&installer.display().to_string());
    let pid = std::process::id();
    let script = format!(
        r#"$targetPid = {pid}
while (Get-Process -Id $targetPid -ErrorAction SilentlyContinue) {{
  Start-Sleep -Milliseconds 300
}}
Start-Sleep -Seconds 1
Start-Process -FilePath '{installer}' -ArgumentList '/S' -Wait
"#
    );
    spawn_powershell(&script)
}

fn schedule_portable_replace(downloaded: &Path, current_exe: &Path) -> Result<(), String> {
    let source = ps_quote(&downloaded.display().to_string());
    let dest = ps_quote(&current_exe.display().to_string());
    let pid = std::process::id();
    let script = format!(
        r#"$targetPid = {pid}
while (Get-Process -Id $targetPid -ErrorAction SilentlyContinue) {{
  Start-Sleep -Milliseconds 300
}}
Start-Sleep -Seconds 1
Copy-Item -LiteralPath '{source}' -Destination '{dest}' -Force
Start-Process -FilePath '{dest}'
"#
    );
    spawn_powershell(&script)
}

fn spawn_powershell(script: &str) -> Result<(), String> {
    let mut script_path = std::env::temp_dir();
    script_path.push(format!("diskflow-update-{}.ps1", std::process::id()));
    fs::write(&script_path, script).map_err(|e| e.to_string())?;
    let mut cmd = Command::new("cmd.exe");
    cmd.args([
        "/C",
        "start",
        "",
        "/MIN",
        "powershell.exe",
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ]);
    cmd.arg(&script_path);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map_err(|e| format!("Impossible de lancer l'installateur : {e}"))?;
    Ok(())
}

fn is_installed_copy() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };
    let Some(install) = registry_install_dir() else {
        return false;
    };
    norm_dir(dir) == norm_dir(&install)
}

fn norm_dir(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('/', "\\")
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

fn registry_install_dir() -> Option<PathBuf> {
    const KEYS: [&str; 2] = [
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskFlow",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\DiskFlow",
    ];
    KEYS.iter().find_map(|key| registry_value(key))
}

fn registry_value(key: &str) -> Option<PathBuf> {
    let mut cmd = Command::new("reg");
    cmd.args(["query", key, "/v", "InstallLocation"]);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().find(|line| line.contains("InstallLocation"))?;
    let value = line.split("REG_SZ").nth(1)?.trim().trim_matches('"').trim();
    if value.is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}
