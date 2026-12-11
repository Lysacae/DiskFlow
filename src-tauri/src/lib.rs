mod actions;
mod drives;
mod preview;
mod protect;
mod scan;
mod updates;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use scan::ScanIndex;
use serde::Serialize;
use tauri::State;

struct AppState {
    index: Mutex<Option<ScanIndex>>,
    cancel: Arc<AtomicBool>,
    scanning: Arc<AtomicBool>,
    previews: Mutex<Vec<(u32, String)>>,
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
fn scan_drive(app: tauri::AppHandle, state: State<AppState>, letter: String) -> Result<scan::ScanSummary, String> {
    if state.scanning.swap(true, Ordering::SeqCst) {
        return Err("Une analyse est déjà en cours.".into());
    }
    let _reset = FlagReset(state.scanning.clone());
    state.cancel.store(false, Ordering::SeqCst);
    *lock(&state.index) = None;
    lock(&state.previews).clear();
    let built = scan::build(&app, &letter, &state.cancel)?;
    let summary = built.summary.clone();
    *lock(&state.index) = Some(built.index);
    Ok(summary)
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
    search: String,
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
        &search,
        offset as usize,
        limit,
    )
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
) -> Result<actions::MutateResult, String> {
    let mut guard = lock(&state.index);
    let index = guard.as_mut().ok_or("Aucune analyse.")?;
    let result = actions::delete_ids(index, &ids, confirmed, allow_sensitive, allow_microsoft)?;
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState {
            index: Mutex::new(None),
            cancel: Arc::new(AtomicBool::new(false)),
            scanning: Arc::new(AtomicBool::new(false)),
            previews: Mutex::new(Vec::new()),
        })
        .invoke_handler(tauri::generate_handler![
            list_drives,
            scan_drive,
            cancel_scan,
            list_entries,
            entry_details,
            delete_entries,
            cleanup_run,
            launch_entry,
            reveal_entry,
            updates::app_version,
            updates::latest_update,
            updates::open_update_url,
            updates::download_and_run_update
        ])
        .run(tauri::generate_context!())
        .expect("DiskFlow n'a pas pu démarrer");
}
