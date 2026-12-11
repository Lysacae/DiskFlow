use serde::Serialize;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW,
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    pub letter: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub used: u64,
    pub kind: String,
}

pub fn list_drives() -> Result<Vec<DriveInfo>, String> {
    let mut drives = Vec::new();
    for letter in b'A'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        let wide = wide(&root);
        let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if !matches!(kind, 2 | 3 | 4 | 6) {
            continue;
        }
        let mut free_avail = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free_avail),
                Some(&mut total),
                Some(&mut total_free),
            )
        };
        if ok.is_err() || total == 0 {
            continue;
        }
        drives.push(DriveInfo {
            letter: format!("{}:", letter as char),
            label: volume_label(&wide),
            total,
            free: free_avail,
            used: total.saturating_sub(free_avail),
            kind: match kind {
                2 => "Amovible".into(),
                3 => "Disque local".into(),
                4 => "Réseau".into(),
                _ => "Disque".into(),
            },
        });
    }
    Ok(drives)
}

fn volume_label(root: &[u16]) -> String {
    let mut buf = [0u16; 128];
    let ok = unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            Some(&mut buf),
            None,
            None,
            None,
            None,
        )
    };
    if ok.is_err() {
        return String::new();
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len]).trim().to_string()
}

fn wide(value: &str) -> Vec<u16> {
    let mut encoded: Vec<u16> = std::ffi::OsStr::new(value).encode_wide().collect();
    encoded.push(0);
    encoded
}
