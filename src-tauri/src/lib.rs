mod actions;
mod dialogs;
mod drives;
mod ignored;
mod playback;
mod preview;
mod protect;
mod scan;
mod updates;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use scan::ScanIndex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    index: Mutex<Option<ScanIndex>>,
    cancel: Arc<AtomicBool>,
    scanning: Arc<AtomicBool>,
    previews: Mutex<Vec<(u32, String)>>,
    playback: Mutex<playback::Hub>,
    ignored: Mutex<Vec<String>>,
}

struct FlagReset(Arc<AtomicBool>);

impl Drop for FlagReset {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn lock<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DetailsDto {
    id: u32,
    name: String,
    path: String,
    extension: String,
    size: u64,
    is_dir: bool,
    hidden: bool,
    protection: String,
    category: String,
    modified: u64,
    child_count: u32,
    preview: Option<String>,
}

#[tauri::command]
fn list_drives() -> Result<Vec<drives::DriveInfo>, String> {
    drives::list_drives()
}

#[tauri::command]
fn scan_drive(app: AppHandle, letter: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.scanning.swap(true, Ordering::SeqCst) {
        return Err("Une analyse est déjà en cours.".into());
    }
    state.cancel.store(false, Ordering::SeqCst);
    *lock(&state.index) = None;
    lock(&state.previews).clear();
    let cancel = state.cancel.clone();
    let scanning = state.scanning.clone();
    let ignored = lock(&state.ignored).clone();
    let worker = app.clone();
    std::thread::Builder::new()
        .name("diskflow-scan".into())
        .spawn(move || {
            let _reset = FlagReset(scanning);
            let state = worker.state::<AppState>();
            match scan::build(&worker, &letter, &cancel, &ignored) {
                Ok(built) => {
                    let summary = built.summary.clone();
                    *lock(&state.index) = Some(built.index);
                    let _ = worker.emit("scan-done", summary);
                }
                Err(message) => {
                    let _ = worker.emit("scan-error", message);
                }
            }
        })
        .map_err(|err| {
            state.scanning.store(false, Ordering::SeqCst);
            err.to_string()
        })?;
    Ok(())
}

#[tauri::command]
fn cancel_scan(state: State<AppState>) {
    state.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn list_entries(
    state: State<AppState>,
    parent: u32,
    category: String,
    show_hidden: bool,
    sort: String,
    name: String,
    path: String,
    min_size: u64,
    max_size: u64,
    recent_days: u32,
    offset: u32,
    limit: u32,
) -> Result<scan::ListPage, String> {
    let guard = lock(&state.index);
    let index = guard.as_ref().ok_or("Aucune analyse.")?;
    let limit = (limit as usize).clamp(1, 2000);
    index.list(
        parent,
        &category,
        show_hidden,
        &sort,
        &scan::EntryQuery {
            name,
            path,
            min_size,
            max_size,
            recent_days,
        },
        offset as usize,
        limit,
    )
}

#[tauri::command]
fn list_duplicates(state: State<AppState>) -> Result<Vec<scan::DuplicateGroup>, String> {
    let guard = lock(&state.index);
    let index = guard.as_ref().ok_or("Aucune analyse.")?;
    Ok(index.duplicate_groups())
}

#[tauri::command]
fn entry_details(state: State<AppState>, id: u32) -> Result<DetailsDto, String> {
    let inspected = {
        let guard = lock(&state.index);
        let index = guard.as_ref().ok_or("Aucune analyse.")?;
        index.inspect(id)?
    };
    let cached = lock(&state.previews)
        .iter()
        .find(|(cached_id, _)| *cached_id == id)
        .map(|(_, data)| data.clone());
    let preview = if let Some(data) = cached {
        Some(data)
    } else {
        preview::load(&inspected.preview).map(|data| {
            let mut cache = lock(&state.previews);
            if cache.len() >= 24 {
                cache.remove(0);
            }
            cache.push((id, data.clone()));
            data
        })
    };
    let entry = inspected.entry;
    Ok(DetailsDto {
        id: entry.id,
        name: entry.name,
        path: entry.path,
        extension: entry.extension,
        size: entry.size,
        is_dir: entry.is_dir,
        hidden: entry.hidden,
        protection: entry.protection,
        category: entry.category,
        modified: inspected.modified,
        child_count: inspected.child_count,
        preview,
    })
}

#[tauri::command]
fn delete_entries(
    state: State<AppState>,
    ids: Vec<u32>,
    confirmed: bool,
    allow_sensitive: bool,
    allow_microsoft: bool,
    allow_system: bool,
) -> Result<actions::MutateResult, String> {
    let mut guard = lock(&state.index);
    let index = guard.as_mut().ok_or("Aucune analyse.")?;
    let result = actions::delete_ids(
        index,
        &ids,
        confirmed,
        allow_sensitive,
        allow_microsoft,
        allow_system,
    )?;
    if result.deleted > 0 {
        lock(&state.previews).clear();
    }
    Ok(result)
}

#[tauri::command]
fn cleanup_run(state: State<AppState>, buckets: Vec<String>) -> Result<actions::MutateResult, String> {
    let mut guard = lock(&state.index);
    let index = guard.as_mut().ok_or("Aucune analyse.")?;
    let result = actions::cleanup(index, &buckets)?;
    if result.deleted > 0 {
        lock(&state.previews).clear();
    }
    Ok(result)
}

#[tauri::command]
fn list_ignored(state: State<AppState>) -> Vec<String> {
    lock(&state.ignored).clone()
}

#[tauri::command]
fn ignore_folder(state: State<AppState>) -> Result<Vec<String>, String> {
    let Some(path) = dialogs::pick_folder()? else {
        return Ok(lock(&state.ignored).clone());
    };
    if ignored::is_drive_root(&path) {
        return Err("Le disque entier ne peut pas être ignoré.".into());
    }
    let mut paths = lock(&state.ignored);
    let key = ignored::normalize(&path);
    if !paths.iter().any(|item| ignored::normalize(item) == key) {
        paths.push(path);
        ignored::save(&paths)?;
    }
    Ok(paths.clone())
}

#[tauri::command]
fn forget_folder(state: State<AppState>, path: String) -> Result<Vec<String>, String> {
    let key = ignored::normalize(&path);
    let mut paths = lock(&state.ignored);
    paths.retain(|item| ignored::normalize(item) != key);
    ignored::save(&paths)?;
    Ok(paths.clone())
}

#[tauri::command]
fn pick_csv_path() -> Result<Option<String>, String> {
    dialogs::pick_csv()
}

#[tauri::command]
async fn export_scan(app: AppHandle, path: String) -> Result<u64, String> {
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("Choisissez un fichier.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let guard = lock(&state.index);
        let index = guard.as_ref().ok_or("Aucune analyse.")?;
        index.export_csv(std::path::Path::new(&path))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn launch_entry(state: State<AppState>, id: u32) -> Result<(), String> {
    let guard = lock(&state.index);
    let index = guard.as_ref().ok_or("Aucune analyse.")?;
    actions::launch(index, id)
}

#[tauri::command]
fn reveal_entry(state: State<AppState>, id: u32) -> Result<(), String> {
    let guard = lock(&state.index);
    let index = guard.as_ref().ok_or("Aucune analyse.")?;
    actions::reveal(index, id)
}

#[tauri::command]
fn open_playback(state: State<AppState>, path: String) -> Result<playback::PlaybackOpen, String> {
    playback::open(&mut lock(&state.playback), &path)
}

#[tauri::command]
fn configure_playback(state: State<AppState>, id: u64, audio: bool) -> Result<(), String> {
    playback::configure(&mut lock(&state.playback), id, audio)
}

#[tauri::command]
fn seek_playback(state: State<AppState>, id: u64, ms: u64) -> Result<(), String> {
    playback::seek(&mut lock(&state.playback), id, ms)
}

#[tauri::command]
fn pull_playback(state: State<AppState>, id: u64) -> Result<tauri::ipc::Response, String> {
    let bytes = playback::pull(&mut lock(&state.playback), id)?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn close_playback(state: State<AppState>, id: u64) {
    playback::close(&mut lock(&state.playback), id);
}

#[tauri::command]
fn open_containing_folder(state: State<AppState>, id: u32) -> Result<(), String> {
    let guard = lock(&state.index);
    let index = guard.as_ref().ok_or("Aucune analyse.")?;
    actions::open_containing_folder(index, id)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState {
            index: Mutex::new(None),
            cancel: Arc::new(AtomicBool::new(false)),
            scanning: Arc::new(AtomicBool::new(false)),
            previews: Mutex::new(Vec::new()),
            playback: Mutex::new(playback::Hub::new()),
            ignored: Mutex::new(ignored::load()),
        })
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_icon(tauri::include_image!("icons/128x128.png"));
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_drives,
            scan_drive,
            cancel_scan,
            list_entries,
            list_duplicates,
            list_ignored,
            ignore_folder,
            forget_folder,
            pick_csv_path,
            export_scan,
            entry_details,
            delete_entries,
            cleanup_run,
            launch_entry,
            reveal_entry,
            open_containing_folder,
            open_playback,
            configure_playback,
            seek_playback,
            pull_playback,
            close_playback,
            updates::app_version,
            updates::latest_update,
            updates::open_update_url,
            updates::download_and_run_update
        ])
        .run(tauri::generate_context!())
        .expect("DiskFlow n'a pas pu démarrer");
}
