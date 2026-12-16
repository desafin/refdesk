//! The Windows side of [`crate::platform`] (WP-103: the shell, the console, the icon and the
//! task bar identity).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};

use eframe::egui;
use windows_sys::Win32::Foundation::{
    FALSE, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, RPC_E_CHANGED_MODE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    SetStdHandle,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    SetCurrentProcessExplicitAppUserModelID, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// The application icon, the same file the executable carries as a resource (`build.rs`).
const ICO: &[u8] = include_bytes!("../../../../assets/refdesk.ico");

/// The size of the window icon taken from [`ICO`]; Windows scales it for the title bar and
/// Alt+Tab.
const WINDOW_ICON_SIZE: u32 = 256;

/// `text` as a NUL-terminated UTF-16 string.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// COM for this thread while it lives, as `ShellExecuteExW` wants (shell extensions may use it).
struct ComApartment(bool);

impl ComApartment {
    fn enter() -> ComApartment {
        // SAFETY: no reserved pointer; the flags are valid. A thread already in another
        // apartment gets RPC_E_CHANGED_MODE and is left as it is.
        let hr = unsafe {
            CoInitializeEx(
                std::ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        ComApartment(hr >= 0 && hr != RPC_E_CHANGED_MODE)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx of `enter` on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

pub(super) fn open_with_default(target: &OsStr) -> Result<(), String> {
    let text = target.to_string_lossy();
    super::shell_target(&text)?;
    let file = wide(target);
    let verb = wide(OsStr::new("open"));
    let _com = ComApartment::enter();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // Wait for the launch before this thread ends; report errors instead of showing
        // Windows' own message boxes.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: `info` is initialised with its size; the strings outlive the call.
    if unsafe { ShellExecuteExW(&mut info) } == FALSE {
        let err = std::io::Error::last_os_error();
        return Err(format!("{text}: {err}"));
    }
    Ok(())
}

/// `explorer.exe` in the Windows folder (not whatever `PATH` finds first).
fn explorer_exe() -> PathBuf {
    let windows = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .filter(|v| !v.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    windows.join("explorer.exe")
}

pub(super) fn show_in_file_manager(file: &Path) -> Result<(), String> {
    let path = file
        .to_str()
        .ok_or_else(|| format!("cannot show {} in Explorer", file.display()))?;
    let argument = super::explorer_select_argument(path)?;
    // Explorer exits with 1 even when it worked; only starting it can fail.
    Command::new(explorer_exe())
        .raw_arg(argument)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| format!("explorer.exe: {e}"))
}

pub(super) fn set_app_identity() {
    let id = wide(OsStr::new(super::APP_USER_MODEL_ID));
    // SAFETY: `id` is a NUL-terminated wide string that outlives the call.
    let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
    if hr < 0 {
        log::warn!("could not set the AppUserModelID: HRESULT {hr:#010x}");
    }
}

/// The window icon, decoded once; the same `Arc` every time so that egui sees no change.
fn window_icon() -> Option<Arc<egui::IconData>> {
    static ICON: OnceLock<Option<Arc<egui::IconData>>> = OnceLock::new();
    ICON.get_or_init(|| {
        let png = super::ico_png_entry(ICO, WINDOW_ICON_SIZE)?;
        match eframe::icon_data::from_png_bytes(png) {
            Ok(icon) => Some(Arc::new(icon)),
            Err(err) => {
                log::warn!("cannot read the window icon: {err}");
                None
            }
        }
    })
    .clone()
}

pub(super) fn with_app_identity(builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    match window_icon() {
        Some(icon) => builder.with_icon(icon),
        None => builder,
    }
}

pub(super) fn attach_console() {
    // SAFETY: plain call; fails harmlessly when there is no parent console or one is attached.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == FALSE {
        return;
    }
    // A GUI program starts without standard handles, and attaching does not give it any: point
    // the missing ones at the console. Handles the parent redirected (a file, a pipe) stay.
    let conout = wide(OsStr::new("CONOUT$"));
    for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: plain query of this process's standard handle.
        let current = unsafe { GetStdHandle(which) };
        if !current.is_null() && current != INVALID_HANDLE_VALUE {
            continue;
        }
        // SAFETY: `conout` is a NUL-terminated wide string; no security attributes or template.
        let handle = unsafe {
            CreateFileW(
                conout.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            // SAFETY: `handle` is a console handle this process keeps open for its lifetime.
            unsafe { SetStdHandle(which, handle) };
        }
    }
}

pub(super) fn wayland_session() -> bool {
    false
}
