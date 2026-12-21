use std::mem::transmute;
use std::path::Path;

use thiserror::Error;
use windows::Win32::Foundation::{HANDLE, HMODULE};
use windows::Win32::System::Console::{COORD, HPCON};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HRESULT, HSTRING, Owned, PCWSTR, s};

const CREATE_PSUEDOCONSOLE_FN_NAME: &str = "CreatePsuedoConsole";
const RESIZE_PSUEDOCONSOLE_FN_NAME: &str = "ResizePsuedoConsole";
const CLOSE_PSUEDOCONSOLE_FN_NAME: &str = "ClosePsuedoConsole";
const SHOW_HIDE_PSUEDOCONSOLE_FN_NAME: &str = "ShowHidePseudoConsole";
const RELEASE_PSUEDOCONSOLE_FN_NAME: &str = "ReleasePseudoConsole";

type CreatePseudoConsoleFn =
    unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> HRESULT;
type ResizePseudoConsoleFn = unsafe extern "system" fn(HPCON, COORD) -> HRESULT;
type ClosePseudoConsoleFn = unsafe extern "system" fn(HPCON);
type ShowHidePseudoConsoleFn = unsafe extern "system" fn(HPCON, bool) -> HRESULT;
type ReleasePseudoConsoleFn = unsafe extern "system" fn(HPCON) -> HRESULT;

pub struct ConptyApi {
    _module: Owned<HMODULE>,
    /// Function pointer for CreatePseudoConsole.
    create: CreatePseudoConsoleFn,
    /// Function pointer for ResizePseudoConsole.
    resize: ResizePseudoConsoleFn,
    /// Function pointer for ClosePseudoConsole.
    close: ClosePseudoConsoleFn,
    /// Function pointer for ShowHidePseudoConsole.
    show_hide: ShowHidePseudoConsoleFn,
    /// Function pointer for ReleasePseudoConsole.
    release: ReleasePseudoConsoleFn,
}

// DLL handles are process-wide. The function pointers cannot outlive this owning reference.
unsafe impl Send for ConptyApi {}
unsafe impl Sync for ConptyApi {}

#[derive(Error, Debug)]
pub enum ConptyApiError {
    #[error("Failed to construct target directory: {0}")]
    NoTargetDirectory(#[from] std::io::Error),
    #[error(
        "Failed to load ConPTY library module: {windows_error:#}. DLL file exists: {dll_file_exists:?}"
    )]
    LoadLibraryFailed {
        #[source]
        windows_error: windows::core::Error,
        dll_file_exists: Result<bool, std::io::Error>,
    },
    #[error("Failed to get procedure address for {fn_name:?}")]
    GetProcAddressFailed { fn_name: String },
}

impl ConptyApi {
    pub(super) unsafe fn load() -> Result<Self, ConptyApiError> {
        let path = std::env::current_exe()?.with_file_name("conpty.dll");
        unsafe { Self::load_from(&path) }
    }

    pub(super) unsafe fn load_from(path: &Path) -> Result<Self, ConptyApiError> {
        type LoadedFn = unsafe extern "system" fn() -> isize;

        let hstring = HSTRING::from(path.as_os_str());
        let dll_file_path = PCWSTR::from_raw(hstring.as_ptr());

        let conpty_module = match unsafe {
            LoadLibraryExW(
                dll_file_path,
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        } {
            Ok(conpty_module) => conpty_module,
            Err(windows_error) => {
                let dll_file_exists = path.try_exists();
                return Err(ConptyApiError::LoadLibraryFailed {
                    windows_error,
                    dll_file_exists,
                });
            }
        };
        let module = unsafe { Owned::new(conpty_module) };
        let Some(create) = unsafe { GetProcAddress(conpty_module, s!("CreatePseudoConsole")) }
            .map(|create_fn| unsafe { transmute::<LoadedFn, CreatePseudoConsoleFn>(create_fn) })
        else {
            return Err(ConptyApiError::GetProcAddressFailed {
                fn_name: CREATE_PSUEDOCONSOLE_FN_NAME.to_string(),
            });
        };
        let Some(resize) = unsafe { GetProcAddress(conpty_module, s!("ResizePseudoConsole")) }
            .map(|resize_fn| unsafe { transmute::<LoadedFn, ResizePseudoConsoleFn>(resize_fn) })
        else {
            return Err(ConptyApiError::GetProcAddressFailed {
                fn_name: RESIZE_PSUEDOCONSOLE_FN_NAME.to_string(),
            });
        };
        let Some(close) = unsafe { GetProcAddress(conpty_module, s!("ClosePseudoConsole")) }
            .map(|close_fn| unsafe { transmute::<LoadedFn, ClosePseudoConsoleFn>(close_fn) })
        else {
            return Err(ConptyApiError::GetProcAddressFailed {
                fn_name: CLOSE_PSUEDOCONSOLE_FN_NAME.to_string(),
            });
        };
        let Some(show_hide) =
            unsafe { GetProcAddress(conpty_module, s!("ConptyShowHidePseudoConsole")) }.map(
                |show_hide_fn| unsafe {
                    transmute::<LoadedFn, ShowHidePseudoConsoleFn>(show_hide_fn)
                },
            )
        else {
            return Err(ConptyApiError::GetProcAddressFailed {
                fn_name: SHOW_HIDE_PSUEDOCONSOLE_FN_NAME.to_string(),
            });
        };
        let Some(release) =
            unsafe { GetProcAddress(conpty_module, s!("ConptyReleasePseudoConsole")) }.map(
                |release_fn| unsafe { transmute::<LoadedFn, ReleasePseudoConsoleFn>(release_fn) },
            )
        else {
            return Err(ConptyApiError::GetProcAddressFailed {
                fn_name: RELEASE_PSUEDOCONSOLE_FN_NAME.to_string(),
            });
        };
        Ok(ConptyApi {
            _module: module,
            create,
            resize,
            close,
            show_hide,
            release,
        })
    }

    pub(super) unsafe fn create(
        &self,
        size: COORD,
        mut pipe: HANDLE,
        flags: u32,
    ) -> Result<HPCON, windows::core::Error> {
        let mut pty_handle = HPCON::default();
        let result = unsafe { (self.create)(size, pipe, pipe, flags, &mut pty_handle) }
            .ok()
            .map(|_| pty_handle);
        // Explicitly free our end of the pipe, giving the pseudoconsole sole
        // ownership of it.
        unsafe {
            windows::core::Free::free(&mut pipe);
        }
        result
    }

    pub(super) unsafe fn resize(
        &self,
        pty_handle: HPCON,
        size: COORD,
    ) -> Result<(), windows::core::Error> {
        unsafe { (self.resize)(pty_handle, size).ok() }
    }

    pub(super) unsafe fn close(&self, pty_handle: HPCON) {
        unsafe { (self.close)(pty_handle) }
    }

    pub(super) unsafe fn show_hide(
        &self,
        pty_handle: HPCON,
        visible: bool,
    ) -> windows::core::Result<()> {
        unsafe { (self.show_hide)(pty_handle, visible).ok() }
    }

    pub(super) unsafe fn release(&self, pty_handle: HPCON) -> windows::core::Result<()> {
        unsafe { (self.release)(pty_handle).ok() }
    }
}
