use windows::core::w;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, FOS_FORCEFILESYSTEM,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

pub fn pick_folder() -> Result<Option<String>, String> {
    with_com(|| unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        dialog
            .SetTitle(w!("Dossier à ignorer"))
            .map_err(|e| e.to_string())?;
        dialog
            .SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .map_err(|e| e.to_string())?;
        if shown(dialog.Show(None))?.is_none() {
            return Ok(None);
        }
        let item = dialog.GetResult().map_err(|e| e.to_string())?;
        Ok(Some(shell_path(&item)?))
    })
}

pub fn pick_csv() -> Result<Option<String>, String> {
    with_com(|| unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        dialog.SetFileName(w!("DiskFlow.csv")).map_err(|e| e.to_string())?;
        dialog.SetDefaultExtension(w!("csv")).map_err(|e| e.to_string())?;
        dialog.SetTitle(w!("Exporter le résultat")).map_err(|e| e.to_string())?;
        if shown(dialog.Show(None))?.is_none() {
            return Ok(None);
        }
        let item = dialog.GetResult().map_err(|e| e.to_string())?;
        Ok(Some(shell_path(&item)?))
    })
}

fn with_com<T>(body: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let started = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let uninit = started.is_ok();
    let result = body();
    if uninit {
        unsafe { CoUninitialize() };
    }
    result
}

fn shown(result: windows::core::Result<()>) -> Result<Option<()>, String> {
    match result {
        Ok(()) => Ok(Some(())),
        Err(error) if error.code().0 == 0x800704C7u32 as i32 => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

unsafe fn shell_path(item: &windows::Win32::UI::Shell::IShellItem) -> Result<String, String> {
    let name = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(|e| e.to_string())?;
    let path = name.to_string().unwrap_or_default();
    CoTaskMemFree(Some(name.0 as *const _));
    if path.is_empty() {
        Err("Chemin introuvable.".into())
    } else {
        Ok(path)
    }
}
