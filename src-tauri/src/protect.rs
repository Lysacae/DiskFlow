use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Protection {
    Libre,
    System,
    Microsoft,
    Sensitive,
}

impl Protection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Libre => "libre",
            Self::System => "systeme",
            Self::Microsoft => "microsoft",
            Self::Sensitive => "sensible",
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::Libre => 0,
            Self::System => 1,
            Self::Microsoft => 2,
            Self::Sensitive => 3,
        }
    }
}

pub fn classify(path: &Path) -> Protection {
    let raw = path.to_string_lossy();
    let lower = raw.replace('/', "\\").to_lowercase();
    let rest = strip_drive(&lower);
    if is_system(rest, file_name(&lower)) {
        return Protection::System;
    }
    if is_sensitive(&lower, file_name(&lower)) {
        return Protection::Sensitive;
    }
    if is_microsoft(&lower) {
        return Protection::Microsoft;
    }
    Protection::Libre
}

fn strip_drive(lower: &str) -> &str {
    let bytes = lower.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        return &lower[2..];
    }
    lower
}

fn file_name(lower: &str) -> &str {
    lower.rsplit('\\').next().unwrap_or(lower)
}

fn starts_dir(rest: &str, prefix: &str) -> bool {
    rest == prefix || rest.starts_with(&format!("{prefix}\\"))
}

fn is_system(rest: &str, name: &str) -> bool {
    if rest == "\\program files" || rest == "\\program files (x86)" {
        return true;
    }
    const PREFIXES: &[&str] = &[
        "\\windows",
        "\\programdata",
        "\\$recycle.bin",
        "\\system volume information",
        "\\recovery",
        "\\perflogs",
        "\\boot",
        "\\windows.old",
        "\\$winreagent",
        "\\documents and settings",
    ];
    if PREFIXES.iter().any(|prefix| starts_dir(rest, prefix)) {
        return true;
    }
    matches!(
        name,
        "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "dumpstack.log"
    )
}

fn is_sensitive(lower: &str, name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    const EXTS: &[&str] = &["kdbx", "kdb", "pfx", "p12", "pem", "ppk", "key", "wallet"];
    if EXTS.contains(&ext) && !name.starts_with('.') {
        return true;
    }
    if name == ".env"
        || name.starts_with(".env.")
        || name == "id_rsa"
        || name == "id_ed25519"
        || name == "id_ecdsa"
        || name == "credentials.json"
        || name == "secrets.json"
    {
        return true;
    }
    const SEGS: &[&str] = &[
        "\\.ssh\\",
        "\\.gnupg\\",
        "\\wallets\\",
        "\\electrum\\",
        "\\exodus\\",
        "\\keepass\\",
        "\\keepassxc\\",
        "\\google\\chrome\\user data\\",
        "\\microsoft\\edge\\user data\\",
        "\\mozilla\\firefox\\profiles\\",
        "\\brave-browser\\user data\\",
    ];
    if SEGS.iter().any(|seg| lower.contains(seg)) {
        return true;
    }
    lower.ends_with("\\.ssh")
        || lower.ends_with("\\.gnupg")
        || lower.ends_with("\\google\\chrome\\user data")
        || lower.ends_with("\\microsoft\\edge\\user data")
}

pub fn under_program_files(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let lower = raw.replace('/', "\\").to_lowercase();
    let rest = strip_drive(&lower);
    starts_dir(rest, "\\program files") || starts_dir(rest, "\\program files (x86)")
}

fn is_microsoft(lower: &str) -> bool {
    lower.contains("\\microsoft\\")
        || lower.ends_with("\\microsoft")
        || lower.contains("\\windowsapps\\")
        || lower.ends_with("\\windowsapps")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_files_root_stays_system() {
        assert_eq!(classify(Path::new(r"C:\Program Files")), Protection::System);
        assert_eq!(
            classify(Path::new(r"C:\Program Files (x86)")),
            Protection::System
        );
    }

    #[test]
    fn program_files_contents_can_be_selected() {
        assert_eq!(
            classify(Path::new(r"C:\Program Files\VideoLAN\VLC\vlc.exe")),
            Protection::Libre
        );
        assert_eq!(
            classify(Path::new(r"C:\Program Files (x86)\Foo\uninstall.exe")),
            Protection::Libre
        );
    }

    #[test]
    fn windows_is_system() {
        assert_eq!(
            classify(Path::new(r"C:\Windows\System32\cmd.exe")),
            Protection::System
        );
    }

    #[test]
    fn downloads_stay_free() {
        assert_eq!(
            classify(Path::new(r"D:\Téléchargements\setup_old.exe")),
            Protection::Libre
        );
    }

    #[test]
    fn vault_is_sensitive() {
        assert_eq!(
            classify(Path::new(r"D:\Docs\vault.kdbx")),
            Protection::Sensitive
        );
    }

    #[test]
    fn teams_is_microsoft() {
        assert_eq!(
            classify(Path::new(r"C:\Users\a\AppData\Local\Microsoft\Teams\foo")),
            Protection::Microsoft
        );
    }

    #[test]
    fn edge_profile_is_sensitive() {
        assert_eq!(
            classify(Path::new(
                r"C:\Users\a\AppData\Local\Microsoft\Edge\User Data\Default\Cookies"
            )),
            Protection::Sensitive
        );
    }
}
