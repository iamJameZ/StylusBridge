//! Windows' own window for where to save a file. rfd's tries first whether the file can be made.
//! If Windows keeps the app from that to protect the folder, it says "File not found" and nothing
//! else. This one leaves it to the app, which can say what's the matter.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FOS_NOTESTFILECREATE, FileSaveDialog, IFileSaveDialog, SIGDN_FILESYSPATH};
use windows::core::{HSTRING, PCWSTR, Result};

/// Gives the path that was chosen, or none if it was cancelled.
pub fn ask(parent: &impl HasWindowHandle, about: &str, ending: &str, name: &str) -> Result<Option<PathBuf>> {
    let parent = match parent.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => Some(HWND(h.hwnd.get() as _)),
        _ => None,
    };
    let (about, pattern) = (HSTRING::from(about), HSTRING::from(format!("*.{ending}")));
    let kinds = [COMDLG_FILTERSPEC { pszName: PCWSTR(about.as_ptr()), pszSpec: PCWSTR(pattern.as_ptr()) }];
    // SAFETY: the texts outlive the calls, and the path it gives is freed once
    unsafe {
        // the window's thread has COM already
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        d.SetOptions(d.GetOptions()? | FOS_NOTESTFILECREATE)?;
        d.SetFileTypes(&kinds)?;
        d.SetDefaultExtension(&HSTRING::from(ending))?;
        d.SetFileName(&HSTRING::from(name))?;
        match d.Show(parent) {
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
            r => r?,
        }
        let path = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let chosen = PathBuf::from(windows::core::HSTRING::from_wide(path.as_wide()).to_os_string());
        CoTaskMemFree(Some(path.0 as _));
        Ok(Some(chosen))
    }
}
