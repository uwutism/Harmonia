//! Native OS folder picker and music library directory validation helpers for Desktop.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderValidationError {
    Empty,
    NotFound(String),
    NotADirectory(String),
    Unreadable(String, String),
    SystemOrRoot(String),
    InternalAppDir(String),
}

/// Strip Windows verbatim `\\?\` prefix for clean UI display while keeping UNC `\\?\UNC\`.
pub fn normalize_display_path(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let s = path.to_string_lossy();
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{}", unc));
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path.to_path_buf()
}

/// Validates a locally visible directory before selecting or submitting it as a Harmonia music folder.
pub fn validate_music_folder_local(
    raw_path: &str,
    blocked_dirs: &[&Path],
) -> Result<PathBuf, FolderValidationError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err(FolderValidationError::Empty);
    }

    let path = Path::new(trimmed);
    let meta = std::fs::metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            FolderValidationError::NotFound(trimmed.to_string())
        } else {
            FolderValidationError::Unreadable(trimmed.to_string(), e.to_string())
        }
    })?;

    if !meta.is_dir() {
        return Err(FolderValidationError::NotADirectory(trimmed.to_string()));
    }

    std::fs::read_dir(path)
        .map_err(|e| FolderValidationError::Unreadable(trimmed.to_string(), e.to_string()))?;

    let canonical = std::fs::canonicalize(path)
        .map(|p| normalize_display_path(&p))
        .unwrap_or_else(|_| normalize_display_path(path));
    let disp = canonical.to_string_lossy().to_string();

    if canonical.parent().is_none() {
        return Err(FolderValidationError::SystemOrRoot(disp));
    }

    let lower = disp.to_lowercase();
    #[cfg(target_os = "windows")]
    for env_key in [
        "WINDIR",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ] {
        if let Some(sys_val) = std::env::var_os(env_key).and_then(|v| v.into_string().ok()) {
            let sys_canon = std::fs::canonicalize(&sys_val)
                .map(|p| normalize_display_path(&p))
                .unwrap_or_else(|_| PathBuf::from(&sys_val));
            let sys_lower = sys_canon.to_string_lossy().to_lowercase();
            if !sys_lower.is_empty()
                && (lower == sys_lower || lower.starts_with(&format!("{sys_lower}\\")))
            {
                return Err(FolderValidationError::SystemOrRoot(disp));
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    for sys_dir in [
        "/proc", "/sys", "/dev", "/boot", "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64",
    ] {
        if disp == sys_dir || disp.starts_with(&format!("{sys_dir}/")) {
            return Err(FolderValidationError::SystemOrRoot(disp));
        }
    }

    for blocked in blocked_dirs {
        let blk_canon = std::fs::canonicalize(blocked)
            .map(|p| normalize_display_path(&p))
            .unwrap_or_else(|_| normalize_display_path(blocked));
        let blk_lower = blk_canon.to_string_lossy().to_lowercase();
        if !blk_lower.is_empty()
            && (lower == blk_lower
                || lower.starts_with(&format!("{blk_lower}\\"))
                || lower.starts_with(&format!("{blk_lower}/")))
        {
            return Err(FolderValidationError::InternalAppDir(disp));
        }
    }

    let abs_display = std::path::absolute(path)
        .map(|p| normalize_display_path(&p))
        .unwrap_or_else(|_| normalize_display_path(path));
    Ok(abs_display)
}

/// Opens a native OS folder selection dialog asynchronously on an STA worker thread on Windows.
/// Returns `Ok(None)` if the user canceled the dialog.
pub fn pick_music_folder_native(
    title: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    pick_native_dialog(title, initial_dir, true)
}

/// Opens a native OS image file selection dialog (`.png`, `.jpg`, `.jpeg`, `.webp`).
/// Returns `Ok(None)` if the user canceled the dialog.
pub fn pick_image_file_native(
    title: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    pick_native_dialog(title, initial_dir, false)
}

fn pick_native_dialog(
    title: &str,
    initial_dir: Option<&Path>,
    pick_folders: bool,
) -> Result<Option<PathBuf>, String> {
    #[cfg(target_os = "windows")]
    {
        let title_owned = title.to_string();
        let initial_owned = initial_dir.map(Path::to_path_buf);
        let handle = std::thread::spawn(move || {
            win32_open_dialog(&title_owned, initial_owned.as_deref(), pick_folders)
        });
        handle
            .join()
            .map_err(|_| "File picker dialog thread panicked".to_string())?
    }

    #[cfg(not(target_os = "windows"))]
    {
        unix_open_dialog(title, initial_dir, pick_folders)
    }
}

#[cfg(not(target_os = "windows"))]
fn unix_open_dialog(
    title: &str,
    initial_dir: Option<&Path>,
    pick_folders: bool,
) -> Result<Option<PathBuf>, String> {
    use std::process::Command;

    let init_arg = initial_dir
        .filter(|p| p.exists() && p.is_dir())
        .map(|p| p.to_string_lossy().to_string());

    // 1. Try zenity (GNOME, XFCE, Cinnamon, MATE, most GTK desktops)
    for bin in ["zenity", "qarma"] {
        let mut cmd = Command::new(bin);
        cmd.arg("--file-selection").arg(format!("--title={title}"));
        if pick_folders {
            cmd.arg("--directory");
        } else {
            cmd.arg("--file-filter=Images | *.png *.jpg *.jpeg *.webp *.PNG *.JPG *.JPEG *.WEBP");
        }
        if let Some(ref dir) = init_arg {
            let sep = if dir.ends_with('/') { "" } else { "/" };
            cmd.arg(format!("--filename={dir}{sep}"));
        }
        if let Ok(output) = cmd.output() {
            if output.status.success() {
                let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
                return Ok((!raw.is_empty()).then(|| PathBuf::from(raw)));
            }
            if output.status.code() == Some(1) {
                return Ok(None);
            }
        }
    }

    // 2. Try kdialog (KDE Plasma, SteamOS)
    let mut kcmd = Command::new("kdialog");
    kcmd.arg("--title").arg(title);
    if pick_folders {
        kcmd.arg("--getexistingdirectory")
            .arg(init_arg.as_deref().unwrap_or("."));
    } else {
        kcmd.arg("--getopenfilename")
            .arg(init_arg.as_deref().unwrap_or("."))
            .arg("*.png *.jpg *.jpeg *.webp|Images (*.png *.jpg *.jpeg *.webp)");
    }
    if let Ok(output) = kcmd.output() {
        if output.status.success() {
            let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
            return Ok((!raw.is_empty()).then(|| PathBuf::from(raw)));
        }
        if output.status.code() == Some(1) {
            return Ok(None);
        }
    }

    Err("No native file dialog helper found (install zenity or kdialog)".to_string())
}

#[cfg(target_os = "windows")]
fn win32_open_dialog(
    title: &str,
    initial_dir: Option<&Path>,
    pick_folders: bool,
) -> Result<Option<PathBuf>, String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::ptr::null_mut;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct ComdlgFilterspec {
        psz_name: *const u16,
        psz_spec: *const u16,
    }

    const CLSID_FILE_OPEN_DIALOG: Guid = Guid {
        data1: 0xDC1C_5A9C,
        data2: 0xE88A,
        data3: 0x4DDE,
        data4: [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7],
    };
    const IID_IFILE_OPEN_DIALOG: Guid = Guid {
        data1: 0xD57C_7288,
        data2: 0xD4AD,
        data3: 0x4768,
        data4: [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60],
    };
    const IID_ISHELL_ITEM: Guid = Guid {
        data1: 0x4382_6D1E,
        data2: 0xE718,
        data3: 0x42EE,
        data4: [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE],
    };

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const FOS_NOCHANGEDIR: u32 = 0x0000_0008;
    const FOS_PICKFOLDERS: u32 = 0x0000_0020;
    const FOS_FORCEFILESYSTEM: u32 = 0x0000_0040;
    const FOS_PATHMUSTEXIST: u32 = 0x0000_0800;
    const SIGDN_FILESYSPATH: i32 = 0x8005_8000u32 as i32;
    const HRESULT_CANCELLED: i32 = 0x8007_04C7u32 as i32;
    const S_OK: i32 = 0;
    const S_FALSE: i32 = 1;

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
        fn CoTaskMemFree(pv: *mut c_void);
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHCreateItemFromParsingName(
            psz_path: *const u16,
            pbc: *mut c_void,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
    }

    struct ComScope(bool);
    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct ComObject(*mut c_void);
    impl ComObject {
        #[inline]
        unsafe fn vtable_fn(&self, idx: usize) -> *const c_void {
            let vtbl = *(self.0 as *const *const *const c_void);
            *vtbl.add(idx)
        }
    }
    impl Drop for ComObject {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                    let release: ReleaseFn = std::mem::transmute(self.vtable_fn(2));
                    release(self.0);
                }
            }
        }
    }

    unsafe {
        let init_hr = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);
        let needs_uninit = init_hr == S_OK || init_hr == S_FALSE;
        let _com_scope = ComScope(needs_uninit);
        if init_hr < 0 && init_hr != -2147417850i32 {
            // 0x80010106 == RPC_E_CHANGED_MODE
            return Err(format!("CoInitializeEx failed: 0x{:08X}", init_hr as u32));
        }

        let mut dlg_ptr: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            &CLSID_FILE_OPEN_DIALOG,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IFILE_OPEN_DIALOG,
            &mut dlg_ptr,
        );
        if hr < 0 || dlg_ptr.is_null() {
            return Err(format!(
                "IFileOpenDialog creation failed: 0x{:08X}",
                hr as u32
            ));
        }
        let dialog = ComObject(dlg_ptr);

        type ShowFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
        type SetFileTypesFn =
            unsafe extern "system" fn(*mut c_void, u32, *const ComdlgFilterspec) -> i32;
        type GetOptionsFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
        type SetOptionsFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        type SetTitleFn = unsafe extern "system" fn(*mut c_void, *const u16) -> i32;
        type SetFolderFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
        type GetResultFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
        type GetDisplayNameFn = unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> i32;

        let show: ShowFn = std::mem::transmute(dialog.vtable_fn(3));
        let set_file_types: SetFileTypesFn = std::mem::transmute(dialog.vtable_fn(4));
        let get_options: GetOptionsFn = std::mem::transmute(dialog.vtable_fn(10));
        let set_options: SetOptionsFn = std::mem::transmute(dialog.vtable_fn(9));
        let set_title: SetTitleFn = std::mem::transmute(dialog.vtable_fn(17));
        let set_folder: SetFolderFn = std::mem::transmute(dialog.vtable_fn(12));
        let get_result: GetResultFn = std::mem::transmute(dialog.vtable_fn(20));

        let mut opts = 0u32;
        let _ = get_options(dialog.0, &mut opts);
        let extra = if pick_folders {
            FOS_PICKFOLDERS
        } else {
            0x0000_1000 // FOS_FILEMUSTEXIST
        };
        let hr_opts = set_options(
            dialog.0,
            opts | extra | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR,
        );
        if hr_opts < 0 {
            return Err(format!("SetOptions failed: 0x{:08X}", hr_opts as u32));
        }

        let _keep_filter_bufs;
        if !pick_folders {
            let name_w: Vec<u16> = "Images (*.png;*.jpg;*.jpeg;*.webp)"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let spec_w: Vec<u16> = "*.png;*.jpg;*.jpeg;*.webp"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let spec = ComdlgFilterspec {
                psz_name: name_w.as_ptr(),
                psz_spec: spec_w.as_ptr(),
            };
            let _ = set_file_types(dialog.0, 1, &spec);
            _keep_filter_bufs = Some((name_w, spec_w));
        } else {
            _keep_filter_bufs = None;
        }

        let wide_title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = set_title(dialog.0, wide_title.as_ptr());

        if let Some(init_path) = initial_dir.filter(|p| p.exists() && p.is_dir()) {
            let wide_init: Vec<u16> = init_path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut item_ptr: *mut c_void = null_mut();
            let hr_item = SHCreateItemFromParsingName(
                wide_init.as_ptr(),
                null_mut(),
                &IID_ISHELL_ITEM,
                &mut item_ptr,
            );
            if hr_item >= 0 && !item_ptr.is_null() {
                let init_item = ComObject(item_ptr);
                let _ = set_folder(dialog.0, init_item.0);
            }
        }

        let show_hr = show(dialog.0, null_mut());
        if show_hr == HRESULT_CANCELLED {
            return Ok(None);
        }
        if show_hr < 0 {
            return Err(format!(
                "Folder dialog Show failed: 0x{:08X}",
                show_hr as u32
            ));
        }

        let mut res_item_ptr: *mut c_void = null_mut();
        let hr_res = get_result(dialog.0, &mut res_item_ptr);
        if hr_res < 0 || res_item_ptr.is_null() {
            return Err(format!("GetResult failed: 0x{:08X}", hr_res as u32));
        }
        let res_item = ComObject(res_item_ptr);

        let get_display_name: GetDisplayNameFn = std::mem::transmute(res_item.vtable_fn(5));
        let mut raw_name: *mut u16 = null_mut();
        let hr_name = get_display_name(res_item.0, SIGDN_FILESYSPATH, &mut raw_name);
        if hr_name < 0 || raw_name.is_null() {
            return Err(format!("GetDisplayName failed: 0x{:08X}", hr_name as u32));
        }

        let mut len = 0usize;
        while *raw_name.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(raw_name, len);
        let os_str = std::ffi::OsString::from_wide(slice);
        CoTaskMemFree(raw_name as *mut c_void);

        Ok(Some(normalize_display_path(Path::new(&os_str))))
    }
}
