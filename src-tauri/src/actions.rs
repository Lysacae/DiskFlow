use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    SHFileOperationW, SHFILEOPSTRUCTW, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::protect::{self, Protection};
use crate::scan::{ScanIndex, ScanSummary};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MutateResult {
    pub deleted: u32,
    pub failed: u32,
    pub bytes: u64,
    pub blocked_reason: Option<String>,
    pub need_sensitive: bool,
    pub need_microsoft: bool,
    pub summary: Option<ScanSummary>,
}

pub fn delete_ids(
    index: &mut ScanIndex,
    ids: &[u32],
    confirmed: bool,
    allow_sensitive: bool,
    allow_microsoft: bool,
    allow_system: bool,
) -> Result<MutateResult, String> {
    let selected = unique_ids(index, ids);
    if selected.is_empty() {
        return Err("Aucun élément à supprimer.".into());
    }
    let mut need_sensitive = false;
    let mut need_microsoft = false;
    let mut planned = Vec::new();
    for id in &selected {
        if covered(&selected, index, *id) {
            continue;
        }
        if *id == 0 {
            return blocked("Le disque lui-même ne peut pas être supprimé.");
        }
        let (system, microsoft, sensitive) = index.subtree_flags(*id);
        if !allow_system && (system || fresh_class(index, *id) == Protection::System) {
            return blocked("Un élément système est dans la sélection. DiskFlow le laisse isolé.");
        }
        if sensitive {
            need_sensitive = true;
        }
        if microsoft {
            need_microsoft = true;
        }
        let path = index.path_of(*id);
        if protects_running_app(&path) {
            return blocked("DiskFlow ne se supprime pas lui-même.");
        }
        planned.push((*id, path, index.size_of(*id)));
    }
    if need_sensitive && !allow_sensitive || need_microsoft && !allow_microsoft || !confirmed {
        return Ok(MutateResult {
            deleted: 0,
            failed: 0,
            bytes: 0,
            blocked_reason: None,
            need_sensitive,
            need_microsoft,
            summary: None,
        });
    }
    recycle_planned(index, planned)
}

pub fn cleanup(index: &mut ScanIndex, buckets: &[String]) -> Result<MutateResult, String> {
    let mut seen = HashSet::new();
    let mut planned = Vec::new();
    for name in buckets {
        let Some(ids) = index.bucket_ids(name) else {
            return Err("Filtre inconnu.".into());
        };
        let ids = ids.to_vec();
        for id in ids {
            if !seen.insert(id) || index.flags_of(id) & 32 != 0 {
                continue;
            }
            let path = index.path_of(id);
            if protect::classify(&path) != Protection::Libre || protects_running_app(&path) {
                continue;
            }
            if index.is_dir(id) {
                continue;
            }
            planned.push((id, path, index.size_of(id)));
        }
    }
    if planned.is_empty() {
        return Err("Aucun fichier ne correspond à ces filtres.".into());
    }
    recycle_planned(index, planned)
}

fn recycle_planned(index: &mut ScanIndex, planned: Vec<(u32, PathBuf, u64)>) -> Result<MutateResult, String> {
    let mut deleted = 0u32;
    let mut failed = 0u32;
    let mut bytes = 0u64;
    for chunk in planned.chunks(40) {
        let paths: Vec<PathBuf> = chunk.iter().map(|item| item.1.clone()).collect();
        if recycle_many(&paths) {
            for (id, _, size) in chunk {
                index.mark_deleted(*id);
                deleted += 1;
                bytes = bytes.saturating_add(*size);
            }
            continue;
        }
        for (id, path, size) in chunk {
            if recycle_many(std::slice::from_ref(path)) {
                index.mark_deleted(*id);
                deleted += 1;
                bytes = bytes.saturating_add(*size);
            } else if !path.exists() {
                index.mark_deleted(*id);
                deleted += 1;
            } else {
                failed += 1;
            }
        }
    }
    Ok(MutateResult {
        deleted,
        failed,
        bytes,
        blocked_reason: None,
        need_sensitive: false,
        need_microsoft: false,
        summary: Some(index.summarize()),
    })
}

fn blocked(reason: &str) -> Result<MutateResult, String> {
    Ok(MutateResult {
        deleted: 0,
        failed: 0,
        bytes: 0,
        blocked_reason: Some(reason.into()),
        need_sensitive: false,
        need_microsoft: false,
        summary: None,
    })
}

fn unique_ids(index: &ScanIndex, ids: &[u32]) -> Vec<u32> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        if *id as usize >= index.len() || !seen.insert(*id) {
            continue;
        }
        if index.flags_of(*id) & 32 != 0 {
            continue;
        }
        out.push(*id);
    }
    out
}

fn covered(selected: &[u32], index: &ScanIndex, id: u32) -> bool {
    let set: HashSet<u32> = selected.iter().copied().collect();
    let mut parent = index.parent_of(id);
    let mut guard = 0;
    while parent != u32::MAX && guard < 64 {
        if set.contains(&parent) {
            return true;
        }
        if parent == 0 {
            break;
        }
        parent = index.parent_of(parent);
        guard += 1;
    }
    false
}

fn fresh_class(index: &ScanIndex, id: u32) -> Protection {
    protect::classify(&index.path_of(id))
}

fn protects_running_app(path: &Path) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = norm(&exe);
    let path = norm(path);
    exe == path || exe.starts_with(&(path.clone() + "\\"))
}

fn norm(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

pub fn launch(index: &ScanIndex, id: u32) -> Result<(), String> {
    if id as usize >= index.len() || index.flags_of(id) & 32 != 0 {
        return Err("Élément introuvable.".into());
    }
    if index.is_dir(id) {
        return Err("Choisissez un fichier à lancer.".into());
    }
    let path = index.path_of(id);
    if !path.exists() {
        return Err("Le fichier n'est plus là.".into());
    }
    shell_open(&path)
}

pub fn open_containing_folder(index: &ScanIndex, id: u32) -> Result<(), String> {
    if id as usize >= index.len() {
        return Err("Élément introuvable.".into());
    }
    let path = index.path_of(id);
    let folder = if index.is_dir(id) {
        path
    } else {
        path.parent()
            .map(|parent| parent.to_path_buf())
            .ok_or_else(|| "Dossier introuvable.".to_string())?
    };
    Command::new("explorer")
        .arg(&folder)
        .spawn()
        .map_err(|e| format!("Explorateur indisponible : {e}"))?;
    Ok(())
}

pub fn reveal(index: &ScanIndex, id: u32) -> Result<(), String> {
    if id as usize >= index.len() {
        return Err("Élément introuvable.".into());
    }
    let path = index.path_of(id);
    let arg = format!("/select,{}", path.display());
    Command::new("explorer")
        .arg(arg)
        .spawn()
        .map_err(|e| format!("Explorateur indisponible : {e}"))?;
    Ok(())
}

pub fn shell_open(path: &Path) -> Result<(), String> {
    let wide = wide_null(&path.display().to_string());
    let open = wide_null("open");
    let code = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(open.as_ptr()),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (code.0 as isize) <= 32 {
        return Err("Windows n'a pas pu ouvrir cet élément.".into());
    }
    Ok(())
}

pub fn open_project_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://github.com/Lysacae/DiskFlow")
        && url != "https://github.com/Lysacae"
        && url != "https://github.com/Lysacae/"
    {
        return Err("Adresse non autorisée.".into());
    }
    shell_open(Path::new(url))
}

fn recycle_many(paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return true;
    }
    let mut buffer = Vec::new();
    for path in paths {
        let text = path.display().to_string();
        let text = if text.starts_with("\\\\?\\") || text.len() < 240 {
            text
        } else {
            format!("\\\\?\\{text}")
        };
        buffer.extend(wide_chars(&text));
        buffer.push(0);
    }
    buffer.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND(std::ptr::null_mut()),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(buffer.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0) as u16,
        fAnyOperationsAborted: BOOL(0),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    unsafe { SHFileOperationW(&mut op) == 0 }
}

fn wide_null(value: &str) -> Vec<u16> {
    let mut wide = wide_chars(value);
    wide.push(0);
    wide
}

fn wide_chars(value: &str) -> Vec<u16> {
    std::ffi::OsStr::new(value).encode_wide().collect()
}
