use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::protect::{self, Protection};

const DIR: u16 = 1;
const HIDDEN: u16 = 2;
const NOACCESS: u16 = 8;
const REPARSE: u16 = 16;
const DELETED: u16 = 32;
const NO_AUTO: u16 = 64;
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const NONE_BUCKET: u8 = 255;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Category {
    Folder = 0,
    Image = 1,
    Video = 2,
    Audio = 3,
    Document = 4,
    Archive = 5,
    Executable = 6,
    Uninstaller = 7,
    Other = 8,
}

pub struct Node {
    parent: u32,
    name_off: u32,
    name_len: u16,
    ext_off: u32,
    ext_len: u16,
    flags: u16,
    protection: u8,
    category: u8,
    bucket: u8,
    size: u64,
    mtime: u64,
    atime: u64,
}

pub struct ScanIndex {
    pub drive: String,
    pub root: String,
    bytes: Vec<u8>,
    nodes: Vec<Node>,
    kids: Vec<Vec<u32>>,
    by_cat: [Vec<u32>; 9],
    buckets: [Vec<u32>; 4],
    denied_dirs: u64,
    ignored_dirs: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatStat {
    pub id: String,
    pub label: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BucketStat {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub drive: String,
    pub total_size: u64,
    pub file_count: u64,
    pub dir_count: u64,
    pub denied_dirs: u64,
    pub ignored_dirs: u64,
    pub system_bytes: u64,
    pub microsoft_bytes: u64,
    pub sensitive_bytes: u64,
    pub categories: Vec<CatStat>,
    pub buckets: Vec<BucketStat>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub drive: String,
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub current: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryView {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub extension: String,
    pub size: u64,
    pub is_dir: bool,
    pub hidden: bool,
    pub protection: String,
    pub category: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    pub id: u32,
    pub name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListPage {
    pub total: u64,
    pub total_size: u64,
    pub entries: Vec<EntryView>,
    pub crumbs: Vec<Crumb>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateFile {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub category: String,
    pub kept: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub name: String,
    pub size: u64,
    pub files: Vec<DuplicateFile>,
}

pub struct EntryQuery {
    pub name: String,
    pub path: String,
    pub min_size: u64,
    pub max_size: u64,
    pub recent_days: u32,
}

struct PreparedQuery {
    name: String,
    path: String,
    min_size: u64,
    max_size: u64,
    recent_days: u32,
    now: u64,
    global: bool,
}

fn prepare_query(query: &EntryQuery) -> PreparedQuery {
    let name = query.name.trim().to_lowercase();
    let path = query.path.trim().to_lowercase();
    let (min_size, max_size) = if query.max_size > 0 && query.min_size > query.max_size {
        (query.max_size, query.min_size)
    } else {
        (query.min_size, query.max_size)
    };
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let global = !path.is_empty() || min_size > 0 || max_size > 0 || query.recent_days > 0;
    PreparedQuery {
        name,
        path,
        min_size,
        max_size,
        recent_days: query.recent_days,
        now,
        global,
    }
}

pub struct Inspected {
    pub entry: EntryView,
    pub modified: u64,
    pub child_count: u32,
    pub preview: PreviewRequest,
}

pub enum PreviewRequest {
    Image(PathBuf),
    Icon(PathBuf),
    None,
}

pub struct Built {
    pub index: ScanIndex,
    pub summary: ScanSummary,
}

struct Builder {
    drive: String,
    root: String,
    bytes: Vec<u8>,
    nodes: Vec<Node>,
    kids: Vec<Vec<u32>>,
    buckets: [Vec<u32>; 4],
    denied_dirs: u64,
    ignored_dirs: u64,
    ignored: Vec<String>,
    files: u64,
    dirs: u64,
    seen_bytes: u64,
    last_emit: Instant,
}

pub fn build(app: &AppHandle, letter: &str, cancel: &AtomicBool, ignored: &[String]) -> Result<Built, String> {
    let (drive, root) = root_from_letter(letter)?;
    let mut builder = Builder {
        drive: drive.clone(),
        root: root.to_string_lossy().to_string(),
        bytes: Vec::new(),
        nodes: Vec::new(),
        kids: Vec::new(),
        buckets: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
        denied_dirs: 0,
        ignored_dirs: 0,
        ignored: crate::ignored::prepared(ignored),
        files: 0,
        dirs: 0,
        seen_bytes: 0,
        last_emit: Instant::now(),
    };
    emit(app, &builder, &root);
    ingest_dir(&mut builder, app, &root, u32::MAX, true, 0, cancel)?;
    let _ = app.emit(
        "scan-progress",
        ScanProgress {
            drive: builder.drive.clone(),
            files: builder.files,
            dirs: builder.dirs,
            bytes: builder.seen_bytes,
            current: "Classement des fichiers…".into(),
        },
    );
    builder.mark_duplicates();
    let mut index = builder.finish();
    index.sort_categories();
    let summary = index.summarize();
    Ok(Built { index, summary })
}

fn root_from_letter(letter: &str) -> Result<(String, PathBuf), String> {
    let ch = letter
        .chars()
        .find(|c| c.is_ascii_alphabetic())
        .ok_or("Disque invalide.")?;
    let drive = format!("{}:", ch.to_ascii_uppercase());
    let root = PathBuf::from(format!("{drive}\\"));
    if !root.exists() {
        return Err("Ce disque n'est pas prêt.".into());
    }
    Ok((drive, root))
}

fn ingest_dir(
    builder: &mut Builder,
    app: &AppHandle,
    path: &Path,
    parent: u32,
    is_root: bool,
    depth: u32,
    cancel: &AtomicBool,
) -> Result<u32, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Analyse interrompue.".into());
    }
    let name = if is_root {
        builder.drive.clone()
    } else {
        path.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let id = builder.push_node(parent, &name, "", 0, DIR, Protection::Libre, Category::Folder, 0, 0);
    builder.dirs += 1;
    let protection = if is_root {
        Protection::Libre
    } else {
        protect::classify(path)
    };
    builder.nodes[id as usize].protection = protection.code();
    if is_hidden_name(&name, 0) {
        builder.nodes[id as usize].flags |= HIDDEN;
    }
    if depth > 64 {
        return Ok(id);
    }
    let read = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => {
            builder.nodes[id as usize].flags |= NOACCESS;
            builder.denied_dirs += 1;
            return Ok(id);
        }
    };

    let mut children = Vec::new();
    let mut total = 0u64;
    for entry in read {
        if cancel.load(Ordering::Relaxed) {
            return Err("Analyse interrompue.".into());
        }
        let Ok(entry) = entry else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        let attrs = meta.file_attributes();
        let child_path = entry.path();
        let child_name = entry.file_name().to_string_lossy().into_owned();
        let is_reparse = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        let is_dir = meta.is_dir();
        if is_dir && !is_reparse {
            if crate::ignored::covers(&child_path, &builder.ignored) {
                builder.ignored_dirs += 1;
                continue;
            }
            let cid = ingest_dir(builder, app, &child_path, id, false, depth + 1, cancel)?;
            if attrs & FILE_ATTRIBUTE_HIDDEN != 0 {
                builder.nodes[cid as usize].flags |= HIDDEN;
            }
            builder.nodes[cid as usize].mtime = modified_secs(&meta);
            builder.nodes[cid as usize].atime = accessed_secs(&meta);
            total = total.saturating_add(builder.nodes[cid as usize].size);
            children.push(cid);
        } else {
            let size = if is_dir { 0 } else { meta.len() };
            let mtime = modified_secs(&meta);
            let atime = accessed_secs(&meta);
            let flags = if is_dir { DIR } else { 0 }
                | if is_hidden_name(&child_name, attrs) { HIDDEN } else { 0 }
                | if is_reparse { REPARSE } else { 0 }
                | if !is_dir && protect::under_program_files(&child_path) {
                    NO_AUTO
                } else {
                    0
                };
            let class = protect::classify(&child_path);
            let category = if is_dir {
                Category::Folder
            } else {
                category_of(&child_name)
            };
            let ext = if is_dir { String::new() } else { extension_of(&child_name) };
            let cid = builder.push_node(id, &child_name, &ext, size, flags, class, category, mtime, atime);
            if !is_dir {
                builder.files += 1;
                builder.seen_bytes = builder.seen_bytes.saturating_add(size);
                if let Some(bucket) = cleanup_bucket(&child_path, &child_name, &ext, size, category, class)
                {
                    builder.nodes[cid as usize].bucket = bucket as u8;
                    builder.buckets[bucket].push(cid);
                }
            }
            total = total.saturating_add(size);
            children.push(cid);
            if builder.files % 64 == 0 {
                touch_progress(app, builder, path);
            }
        }
    }
    builder.kids[id as usize] = children;
    builder.nodes[id as usize].size = total;
    Ok(id)
}

impl Builder {
    fn push_node(
        &mut self,
        parent: u32,
        name: &str,
        ext: &str,
        size: u64,
        flags: u16,
        protection: Protection,
        category: Category,
        mtime: u64,
        atime: u64,
    ) -> u32 {
        let (name_off, name_len) = intern(&mut self.bytes, name);
        let (ext_off, ext_len) = intern(&mut self.bytes, ext);
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            parent,
            name_off,
            name_len,
            ext_off,
            ext_len,
            flags,
            protection: protection.code(),
            category: category as u8,
            bucket: NONE_BUCKET,
            size,
            mtime,
            atime,
        });
        self.kids.push(Vec::new());
        id
    }

    fn mark_duplicates(&mut self) {
        let mut pending = Vec::new();
        for (id, node) in self.nodes.iter().enumerate().skip(1) {
            if node.flags & DIR != 0
                || node.flags & NO_AUTO != 0
                || node.protection != 0
                || node.size < 1024 * 1024
                || node.bucket != NONE_BUCKET
            {
                continue;
            }
            pending.push((id as u32, node.size, node.mtime, node.name_off, node.name_len));
        }
        let mut groups: HashMap<(u64, String), Vec<(u32, u64)>> = HashMap::new();
        for (id, size, mtime, off, len) in pending {
            let key = (size, text(&self.bytes, off, len).to_lowercase());
            groups.entry(key).or_default().push((id, mtime));
        }
        for mut group in groups.into_values() {
            if group.len() < 2 {
                continue;
            }
            group.sort_by_key(|item| item.1);
            group.pop();
            for (id, _) in group {
                self.nodes[id as usize].bucket = 3;
                self.buckets[3].push(id);
            }
        }
    }

    fn finish(self) -> ScanIndex {
        ScanIndex {
            drive: self.drive,
            root: self.root,
            bytes: self.bytes,
            nodes: self.nodes,
            kids: self.kids,
            by_cat: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
            buckets: self.buckets,
            denied_dirs: self.denied_dirs,
            ignored_dirs: self.ignored_dirs,
        }
    }
}

impl ScanIndex {
    fn sort_categories(&mut self) {
        let mut by_cat: [Vec<u32>; 9] = Default::default();
        for (id, node) in self.nodes.iter().enumerate().skip(1) {
            if node.flags & DIR != 0 {
                continue;
            }
            let cat = node.category as usize;
            if cat < by_cat.len() {
                by_cat[cat].push(id as u32);
            }
        }
        for list in &mut by_cat {
            list.sort_by(|&a, &b| {
                self.nodes[b as usize]
                    .size
                    .cmp(&self.nodes[a as usize].size)
                    .then(a.cmp(&b))
            });
        }
        self.by_cat = by_cat;
    }

    pub fn summarize(&self) -> ScanSummary {
        let mut file_count = 0u64;
        let mut dir_count = 0u64;
        let mut system_bytes = 0u64;
        let mut microsoft_bytes = 0u64;
        let mut sensitive_bytes = 0u64;
        let mut cat_files = [0u64; 9];
        let mut cat_bytes = [0u64; 9];
        for node in self.nodes.iter().skip(1) {
            if node.flags & DELETED != 0 {
                continue;
            }
            if node.flags & DIR != 0 {
                dir_count += 1;
                continue;
            }
            file_count += 1;
            let cat = node.category as usize;
            if cat < 9 {
                cat_files[cat] += 1;
                cat_bytes[cat] = cat_bytes[cat].saturating_add(node.size);
            }
            match node.protection {
                1 => system_bytes = system_bytes.saturating_add(node.size),
                2 => microsoft_bytes = microsoft_bytes.saturating_add(node.size),
                3 => sensitive_bytes = sensitive_bytes.saturating_add(node.size),
                _ => {}
            }
        }
        let exe_files = cat_files[6] + cat_files[7];
        let exe_bytes = cat_bytes[6].saturating_add(cat_bytes[7]);
        ScanSummary {
            drive: self.drive.clone(),
            total_size: self.nodes.first().map(|n| n.size).unwrap_or(0),
            file_count,
            dir_count,
            denied_dirs: self.denied_dirs,
            ignored_dirs: self.ignored_dirs,
            system_bytes,
            microsoft_bytes,
            sensitive_bytes,
            categories: vec![
                stat("images", "Images", cat_files[1], cat_bytes[1]),
                stat("videos", "Vidéos", cat_files[2], cat_bytes[2]),
                stat("audio", "Audio", cat_files[3], cat_bytes[3]),
                stat("documents", "Documents", cat_files[4], cat_bytes[4]),
                stat("archives", "Archives", cat_files[5], cat_bytes[5]),
                stat("executables", "Exécutables", exe_files, exe_bytes),
                stat("uninstallers", "Désinstalleurs", cat_files[7], cat_bytes[7]),
            ],
            buckets: vec![
                self.bucket_stat(0, "temporaires", "Temporaires", "Fichiers temporaires et dossiers Temp."),
                self.bucket_stat(1, "caches", "Caches", "Caches d'applications, hors dossiers système."),
                self.bucket_stat(
                    2,
                    "installateurs",
                    "Installateurs",
                    "Installateurs de plus de 5 Mo. Les uninstall.exe sont exclus.",
                ),
                self.bucket_stat(
                    3,
                    "doublons",
                    "Doublons",
                    "Même nom et même taille, au-dessus de 1 Mo. La copie la plus récente est conservée.",
                ),
            ],
        }
    }

    fn bucket_stat(&self, index: usize, id: &str, label: &str, detail: &str) -> BucketStat {
        let mut files = 0u64;
        let mut bytes = 0u64;
        for id in &self.buckets[index] {
            let node = &self.nodes[*id as usize];
            if node.flags & DELETED != 0 {
                continue;
            }
            files += 1;
            bytes = bytes.saturating_add(node.size);
        }
        BucketStat {
            id: id.into(),
            label: label.into(),
            detail: detail.into(),
            files,
            bytes,
        }
    }

    pub fn list(
        &self,
        parent: u32,
        category: &str,
        show_hidden: bool,
        sort: &str,
        query: &EntryQuery,
        offset: usize,
        limit: usize,
    ) -> Result<ListPage, String> {
        if self.nodes.is_empty() {
            return Err("Aucune analyse.".into());
        }
        let mut ids = self.collect_ids(parent, category, show_hidden, query)?;
        self.sort_ids(&mut ids, category, sort);
        let total = ids.len() as u64;
        let total_size = ids.iter().fold(0u64, |acc, id| {
            acc.saturating_add(self.nodes[*id as usize].size)
        });
        let start = offset.min(ids.len());
        let end = (start + limit).min(ids.len());
        let entries = ids[start..end]
            .iter()
            .map(|id| self.entry(*id))
            .collect();
        let crumbs = if category == "tout" {
            self.crumbs(parent.min((self.nodes.len() - 1) as u32))
        } else {
            Vec::new()
        };
        Ok(ListPage {
            total,
            total_size,
            entries,
            crumbs,
        })
    }

    fn collect_ids(
        &self,
        parent: u32,
        category: &str,
        show_hidden: bool,
        query: &EntryQuery,
    ) -> Result<Vec<u32>, String> {
        let prepared = prepare_query(query);
        let mut ids = Vec::new();
        let global = prepared.global;
        match category {
            "tout" if global => {
                for id in 1..self.nodes.len() as u32 {
                    if self.visible(id, show_hidden, &prepared) {
                        ids.push(id);
                    }
                }
            }
            "tout" => {
                if parent as usize >= self.nodes.len() {
                    return Err("Dossier introuvable.".into());
                }
                let children = self.kids[parent as usize].clone();
                for id in children {
                    if self.visible(id, show_hidden, &prepared) {
                        ids.push(id);
                    }
                }
            }
            "proteges" => {
                for id in 1..self.nodes.len() as u32 {
                    if self.is_protection_root(id) && self.matches_query(id, &prepared) {
                        ids.push(id);
                    }
                }
            }
            _ => {
                let cats = categories_for(category).ok_or("Type inconnu.")?;
                for cat in cats {
                    for id in &self.by_cat[cat as usize] {
                        if self.visible(*id, show_hidden, &prepared) {
                            ids.push(*id);
                        }
                    }
                }
            }
        }
        Ok(ids)
    }

    fn sort_ids(&self, ids: &mut Vec<u32>, category: &str, sort: &str) {
        match sort {
            "nom" => {
                let mut keyed: Vec<(u32, String)> = ids
                    .iter()
                    .map(|id| (*id, self.name(*id).to_lowercase()))
                    .collect();
                keyed.sort_by(|a, b| {
                    let folders = if category == "tout" || category == "proteges" {
                        self.is_dir(b.0).cmp(&self.is_dir(a.0))
                    } else {
                        std::cmp::Ordering::Equal
                    };
                    folders.then(a.1.cmp(&b.1))
                });
                *ids = keyed.into_iter().map(|(id, _)| id).collect();
            }
            "extension" => {
                let mut keyed: Vec<(u32, String, String)> = ids
                    .iter()
                    .map(|id| (*id, self.ext(*id).to_lowercase(), self.name(*id).to_lowercase()))
                    .collect();
                keyed.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.cmp(&b.2)));
                *ids = keyed.into_iter().map(|(id, _, _)| id).collect();
            }
            _ => ids.sort_by(|&a, &b| {
                self.nodes[b as usize]
                    .size
                    .cmp(&self.nodes[a as usize].size)
                    .then(a.cmp(&b))
            }),
        }
    }

    fn visible(&self, id: u32, show_hidden: bool, query: &PreparedQuery) -> bool {
        let node = &self.nodes[id as usize];
        if node.flags & DELETED != 0 {
            return false;
        }
        if !show_hidden && node.flags & HIDDEN != 0 {
            return false;
        }
        self.matches_query(id, query)
    }

    fn matches_query(&self, id: u32, query: &PreparedQuery) -> bool {
        if !query.name.is_empty() && !self.name(id).to_lowercase().contains(&query.name) {
            return false;
        }
        let node = &self.nodes[id as usize];
        if query.min_size > 0 && node.size < query.min_size {
            return false;
        }
        if query.max_size > 0 && node.size > query.max_size {
            return false;
        }
        if query.recent_days > 0 {
            let stamp = node.mtime.max(node.atime);
            let window = query.recent_days as u64 * 86_400;
            if stamp == 0 || query.now.saturating_sub(stamp) > window {
                return false;
            }
        }
        if !query.path.is_empty() {
            let path = self.path_of(id).to_string_lossy().to_lowercase();
            if !path.contains(&query.path) {
                return false;
            }
        }
        true
    }

    fn is_protection_root(&self, id: u32) -> bool {
        let node = &self.nodes[id as usize];
        if node.flags & DELETED != 0 || node.protection == 0 {
            return false;
        }
        let parent = node.parent;
        if parent == u32::MAX || parent as usize >= self.nodes.len() {
            return true;
        }
        self.nodes[parent as usize].protection != node.protection
    }

    pub fn entry(&self, id: u32) -> EntryView {
        let node = &self.nodes[id as usize];
        let extension = if node.flags & DIR != 0 {
            "dossier".into()
        } else {
            let ext = self.ext(id);
            if ext.is_empty() {
                "—".into()
            } else {
                format!(".{ext}")
            }
        };
        EntryView {
            id,
            name: self.name(id).to_string(),
            path: self.path_of(id).display().to_string(),
            extension,
            size: node.size,
            is_dir: node.flags & DIR != 0,
            hidden: node.flags & HIDDEN != 0,
            protection: prot_str(node.protection).into(),
            category: cat_str(node.category).into(),
        }
    }

    pub fn inspect(&self, id: u32) -> Result<Inspected, String> {
        if id as usize >= self.nodes.len() || self.nodes[id as usize].flags & DELETED != 0 {
            return Err("Élément introuvable.".into());
        }
        let node = &self.nodes[id as usize];
        let child_count = self.kids[id as usize]
            .iter()
            .filter(|cid| self.nodes[**cid as usize].flags & DELETED == 0)
            .count() as u32;
        let preview = if node.flags & DIR != 0 {
            if let Some(image) = self.folder_image(id) {
                PreviewRequest::Image(image)
            } else {
                PreviewRequest::Icon(self.path_of(id))
            }
        } else if node.category == Category::Image as u8 || node.category == Category::Video as u8 {
            PreviewRequest::Image(self.path_of(id))
        } else {
            PreviewRequest::Icon(self.path_of(id))
        };
        Ok(Inspected {
            entry: self.entry(id),
            modified: node.mtime,
            child_count,
            preview,
        })
    }

    fn folder_image(&self, id: u32) -> Option<PathBuf> {
        let children = self.kids[id as usize].clone();
        let mut best: Option<(u8, u64, u32)> = None;
        for cid in children {
            let flags = self.nodes[cid as usize].flags;
            let category = self.nodes[cid as usize].category;
            let size = self.nodes[cid as usize].size;
            if flags & DELETED != 0 || category != Category::Image as u8 {
                continue;
            }
            if size < 1024 || size > 25 * 1024 * 1024 {
                continue;
            }
            let rank = image_rank(self.name(cid));
            let replace = match best {
                None => true,
                Some((best_rank, best_size, _)) => {
                    rank < best_rank || (rank == best_rank && size > best_size)
                }
            };
            if replace {
                best = Some((rank, size, cid));
            }
        }
        best.map(|(_, _, cid)| self.path_of(cid))
    }

    pub fn crumbs(&self, id: u32) -> Vec<Crumb> {
        let mut crumbs = Vec::new();
        let mut cur = id.min((self.nodes.len() - 1) as u32);
        let mut guard = 0;
        loop {
            crumbs.push(Crumb {
                id: cur,
                name: if cur == 0 {
                    self.drive.clone()
                } else {
                    self.name(cur).to_string()
                },
            });
            if cur == 0 || guard > 64 {
                break;
            }
            cur = self.nodes[cur as usize].parent;
            if cur == u32::MAX {
                break;
            }
            guard += 1;
        }
        crumbs.reverse();
        crumbs
    }

    pub fn path_of(&self, id: u32) -> PathBuf {
        if id == 0 || id as usize >= self.nodes.len() {
            return PathBuf::from(&self.root);
        }
        let mut names = Vec::new();
        let mut cur = id;
        let mut guard = 0;
        while cur != 0 && (cur as usize) < self.nodes.len() && guard < 64 {
            names.push(self.name(cur).to_string());
            cur = self.nodes[cur as usize].parent;
            guard += 1;
        }
        names.reverse();
        let mut path = PathBuf::from(&self.root);
        for name in names {
            path.push(name);
        }
        path
    }

    pub fn name(&self, id: u32) -> &str {
        let node = &self.nodes[id as usize];
        text(&self.bytes, node.name_off, node.name_len)
    }

    pub fn ext(&self, id: u32) -> &str {
        let node = &self.nodes[id as usize];
        text(&self.bytes, node.ext_off, node.ext_len)
    }

    pub fn is_dir(&self, id: u32) -> bool {
        self.nodes[id as usize].flags & DIR != 0
    }

    pub fn protection_of(&self, id: u32) -> u8 {
        self.nodes[id as usize].protection
    }

    pub fn flags_of(&self, id: u32) -> u16 {
        self.nodes[id as usize].flags
    }

    pub fn parent_of(&self, id: u32) -> u32 {
        self.nodes[id as usize].parent
    }

    pub fn size_of(&self, id: u32) -> u64 {
        self.nodes[id as usize].size
    }

    pub fn kids_of(&self, id: u32) -> &[u32] {
        &self.kids[id as usize]
    }

    pub fn mark_deleted(&mut self, id: u32) {
        if id as usize >= self.nodes.len() || self.nodes[id as usize].flags & DELETED != 0 {
            return;
        }
        let size = self.nodes[id as usize].size;
        let mut parent = self.nodes[id as usize].parent;
        while parent != u32::MAX && (parent as usize) < self.nodes.len() {
            self.nodes[parent as usize].size = self.nodes[parent as usize].size.saturating_sub(size);
            if parent == 0 {
                break;
            }
            parent = self.nodes[parent as usize].parent;
        }
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            self.nodes[cur as usize].flags |= DELETED;
            stack.extend(self.kids[cur as usize].iter().copied());
        }
    }

    pub fn subtree_flags(&self, id: u32) -> (bool, bool, bool) {
        let mut system = false;
        let mut microsoft = false;
        let mut sensitive = false;
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if cur as usize >= self.nodes.len() {
                continue;
            }
            match self.nodes[cur as usize].protection {
                1 => system = true,
                2 => microsoft = true,
                3 => sensitive = true,
                _ => {}
            }
            if system && microsoft && sensitive {
                break;
            }
            stack.extend(self.kids[cur as usize].iter().copied());
        }
        (system, microsoft, sensitive)
    }

    pub fn duplicate_groups(&self) -> Vec<DuplicateGroup> {
        let mut grouped: HashMap<(u64, String), Vec<(u32, u64)>> = HashMap::new();
        for (id, node) in self.nodes.iter().enumerate().skip(1) {
            if node.flags & (DIR | DELETED | NO_AUTO) != 0 {
                continue;
            }
            if node.protection != 0 || node.size < 1024 * 1024 {
                continue;
            }
            if node.bucket != NONE_BUCKET && node.bucket != 3 {
                continue;
            }
            let key = (
                node.size,
                text(&self.bytes, node.name_off, node.name_len).to_lowercase(),
            );
            grouped.entry(key).or_default().push((id as u32, node.mtime));
        }
        let mut groups = Vec::new();
        for ((size, _), mut members) in grouped {
            if members.len() < 2 {
                continue;
            }
            members.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
            let kept = members[0].0;
            let files: Vec<DuplicateFile> = members
                .into_iter()
                .map(|(id, _)| DuplicateFile {
                    kept: id == kept,
                    name: self.name(id).to_string(),
                    path: self.path_of(id).display().to_string(),
                    size,
                    category: cat_str(self.nodes[id as usize].category).into(),
                    id,
                })
                .collect();
            let name = files.first().map(|file| file.name.clone()).unwrap_or_default();
            groups.push(DuplicateGroup { name, size, files });
        }
        groups.sort_by(|left, right| right.size.cmp(&left.size).then(left.name.cmp(&right.name)));
        groups
    }

    pub fn export_csv(&self, path: &Path) -> Result<u64, String> {
        use std::io::Write;
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut out = std::io::BufWriter::new(file);
        out.write_all(&[0xEF, 0xBB, 0xBF]).map_err(|e| e.to_string())?;
        writeln!(out, "Chemin;Nom;Extension;Taille;Catégorie;Protection").map_err(|e| e.to_string())?;
        let mut count = 0u64;
        for index in 1..self.nodes.len() {
            let node = &self.nodes[index];
            if node.flags & (DIR | DELETED) != 0 {
                continue;
            }
            let id = index as u32;
            let full = self.path_of(id);
            writeln!(
                out,
                "{};{};{};{};{};{}",
                csv_cell(&full.display().to_string()),
                csv_cell(self.name(id)),
                csv_cell(self.ext(id)),
                node.size,
                cat_label(node.category),
                prot_label(node.protection),
            )
            .map_err(|e| e.to_string())?;
            count += 1;
        }
        out.flush().map_err(|e| e.to_string())?;
        Ok(count)
    }

    pub fn bucket_ids(&self, name: &str) -> Option<&[u32]> {
        let index = match name {
            "temporaires" => 0,
            "caches" => 1,
            "installateurs" => 2,
            "doublons" => 3,
            _ => return None,
        };
        Some(&self.buckets[index])
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }
}

fn stat(id: &str, label: &str, files: u64, bytes: u64) -> CatStat {
    CatStat {
        id: id.into(),
        label: label.into(),
        files,
        bytes,
    }
}

fn categories_for(category: &str) -> Option<Vec<Category>> {
    match category {
        "images" => Some(vec![Category::Image]),
        "videos" => Some(vec![Category::Video]),
        "audio" => Some(vec![Category::Audio]),
        "documents" => Some(vec![Category::Document]),
        "archives" => Some(vec![Category::Archive]),
        "executables" => Some(vec![Category::Executable, Category::Uninstaller]),
        "uninstallers" => Some(vec![Category::Uninstaller]),
        _ => None,
    }
}

fn prot_str(code: u8) -> &'static str {
    match code {
        1 => "systeme",
        2 => "microsoft",
        3 => "sensible",
        _ => "libre",
    }
}

fn cat_label(code: u8) -> &'static str {
    match code {
        1 => "Image",
        2 => "Vidéo",
        3 => "Audio",
        4 => "Document",
        5 => "Archive",
        6 => "Exécutable",
        7 => "Désinstalleur",
        _ => "Autre",
    }
}

fn prot_label(code: u8) -> &'static str {
    match code {
        1 => "Système",
        2 => "Microsoft",
        3 => "Sensible",
        _ => "Libre",
    }
}

fn csv_cell(value: &str) -> String {
    if value.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn cat_str(code: u8) -> &'static str {
    match code {
        0 => "dossier",
        1 => "image",
        2 => "video",
        3 => "audio",
        4 => "document",
        5 => "archive",
        6 => "executable",
        7 => "desinstalleur",
        _ => "autre",
    }
}

fn intern(bytes: &mut Vec<u8>, value: &str) -> (u32, u16) {
    let mut end = value.len().min(u16::MAX as usize);
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    let off = bytes.len() as u32;
    bytes.extend_from_slice(value[..end].as_bytes());
    (off, end as u16)
}

fn text(bytes: &[u8], off: u32, len: u16) -> &str {
    let start = off as usize;
    let end = start + len as usize;
    if end > bytes.len() {
        return "";
    }
    std::str::from_utf8(&bytes[start..end]).unwrap_or("")
}

fn extension_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty() && !ext.is_empty() && ext.len() <= 12 && !ext.contains(' ') =>
        {
            ext.to_lowercase()
        }
        _ => String::new(),
    }
}

fn category_of(name: &str) -> Category {
    let lower = name.to_lowercase();
    if is_uninstaller(&lower) {
        return Category::Uninstaller;
    }
    match extension_of(&lower).as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "heif"
        | "raw" | "cr2" | "nef" | "svg" | "ico" | "jfif" => Category::Image,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "flv" | "m4v" | "mpeg" | "mpg" | "ts" => {
            Category::Video
        }
        "mp3" | "flac" | "wav" | "aac" | "ogg" | "m4a" | "wma" | "opus" => Category::Audio,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "odt" | "rtf"
        | "csv" | "md" => Category::Document,
        "zip" | "rar" | "7z" | "iso" | "tar" | "gz" | "bz2" | "xz" | "cab" | "vhd" | "vhdx" => {
            Category::Archive
        }
        "exe" | "msi" | "bat" | "cmd" | "com" | "msix" => Category::Executable,
        _ => Category::Other,
    }
}

fn is_uninstaller(lower_name: &str) -> bool {
    lower_name == "uninstall.exe"
        || lower_name == "unins000.exe"
        || lower_name == "uninstaller.exe"
        || (lower_name.starts_with("unins") && lower_name.ends_with(".exe"))
}

fn cleanup_bucket(
    path: &Path,
    name: &str,
    ext: &str,
    size: u64,
    category: Category,
    protection: Protection,
) -> Option<usize> {
    if protection != Protection::Libre || category == Category::Uninstaller {
        return None;
    }
    if protect::under_program_files(path) {
        return None;
    }
    let lower = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if ext == "tmp" || ext == "temp" || lower.contains("\\temp\\") || lower.contains("\\tmp\\") {
        return Some(0);
    }
    if lower.contains("\\cache\\")
        || lower.contains("\\gpucache\\")
        || lower.contains("\\code cache\\")
        || lower.contains("\\inetcache\\")
        || lower.contains("\\shadercache\\")
        || lower.contains("\\npm-cache\\")
    {
        return Some(1);
    }
    let installer_ext = ext == "exe" || ext == "msi" || ext == "iso";
    let installer_name = name.to_lowercase();
    let named = installer_name.contains("setup") || installer_name.contains("install");
    let in_downloads = lower.contains("\\downloads\\")
        || lower.contains("\\téléchargements\\")
        || lower.contains("\\telechargements\\");
    if installer_ext && size >= 5 * 1024 * 1024 && (named || in_downloads) {
        return Some(2);
    }
    None
}

fn image_rank(name: &str) -> u8 {
    let lower = name.to_lowercase();
    if lower == "folder.jpg" || lower == "folder.jpeg" || lower == "folder.png" {
        0
    } else if lower.contains("cover") || lower.contains("poster") || lower.contains("album") || lower.contains("thumb")
    {
        1
    } else {
        2
    }
}

fn is_hidden_name(name: &str, attrs: u32) -> bool {
    attrs & FILE_ATTRIBUTE_HIDDEN != 0 || (name.starts_with('.') && name != "." && name != "..")
}

fn modified_secs(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn accessed_secs(meta: &std::fs::Metadata) -> u64 {
    meta.accessed()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn touch_progress(app: &AppHandle, builder: &mut Builder, path: &Path) {
    if builder.last_emit.elapsed() < Duration::from_millis(250) {
        return;
    }
    builder.last_emit = Instant::now();
    emit(app, builder, path);
}

fn emit(app: &AppHandle, builder: &Builder, path: &Path) {
    let _ = app.emit(
        "scan-progress",
        ScanProgress {
            drive: builder.drive.clone(),
            files: builder.files,
            dirs: builder.dirs,
            bytes: builder.seen_bytes,
            current: tail(&path.display().to_string()),
        },
    );
}

fn tail(path: &str) -> String {
    let count = path.chars().count();
    if count <= 96 {
        return path.to_string();
    }
    let mut tail: String = path.chars().skip(count - 96).collect();
    tail.insert(0, '…');
    tail
}
