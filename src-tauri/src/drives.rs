use serde::Serialize;
use std::os::windows::ffi::OsStrExt;
use windows::core::PCWSTR;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW, FILE_ATTRIBUTE_NORMAL,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    StorageDeviceSeekPenaltyProperty, STORAGE_PROPERTY_QUERY,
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
            kind: media_kind(letter as char, kind),
        });
    }
    Ok(drives)
}

fn media_kind(letter: char, drive_type: u32) -> String {
    if drive_type == 4 {
        return "Réseau".into();
    }
    match seek_penalty(letter) {
        Some(false) => "SSD".into(),
        Some(true) => "HDD".into(),
        None if drive_type == 2 => "Amovible".into(),
        None => "Disque".into(),
    }
}

fn seek_penalty(letter: char) -> Option<bool> {
    let path = format!("\\\\.\\{letter}:");
    let wide = wide(&path);
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?
    };
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut penalty = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const STORAGE_PROPERTY_QUERY as *const _),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(&mut penalty as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR as *mut _),
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&mut returned),
            None,
        )
    };
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(handle);
    }
    ok.ok()?;
    Some(penalty.IncursSeekPenalty)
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
