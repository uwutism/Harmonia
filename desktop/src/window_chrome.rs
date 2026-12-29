//! Native Windows custom title bar & DWM frame integration (pure Win32 FFI, zero extra crates).
//! On non-Windows platforms all helpers are safe no-ops.

#[cfg(target_os = "windows")]
mod imp {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering};
    use std::sync::Mutex;

    use crate::App;
    use slint::ComponentHandle;

    type HWND = *mut c_void;
    type BOOL = i32;
    type UINT = u32;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;
    type DWORD = u32;
    type HRESULT = i32;
    type HMONITOR = *mut c_void;
    type SUBCLASSPROC = Option<
        unsafe extern "system" fn(
            hwnd: HWND,
            msg: UINT,
            wparam: WPARAM,
            lparam: LPARAM,
            id_subclass: usize,
            ref_data: usize,
        ) -> LRESULT,
    >;
    type WNDENUMPROC = Option<unsafe extern "system" fn(hwnd: HWND, lparam: LPARAM) -> BOOL>;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MARGINS {
        cx_left_width: i32,
        cx_right_width: i32,
        cy_top_height: i32,
        cy_bottom_height: i32,
    }

    #[repr(C)]
    struct MONITORINFO {
        cb_size: DWORD,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: DWORD,
    }

    #[repr(C)]
    struct NCCALCSIZE_PARAMS {
        rgrc: [RECT; 3],
        lppos: *mut c_void,
    }

    const SUBCLASS_ID: usize = 0x4841_524D; // "HARM"

    const WM_ACTIVATE: UINT = 0x0006;
    const WM_SIZE: UINT = 0x0005;
    const WM_NCDESTROY: UINT = 0x0082;
    const WM_NCCALCSIZE: UINT = 0x0083;
    const WM_NCHITTEST: UINT = 0x0084;
    const WM_NCMOUSEMOVE: UINT = 0x00A0;
    const WM_NCLBUTTONDOWN: UINT = 0x00A1;
    const WM_NCLBUTTONUP: UINT = 0x00A2;
    const WM_NCMOUSELEAVE: UINT = 0x02A2;
    const WM_SYSCOMMAND: UINT = 0x0112;

    const SC_MAXIMIZE: WPARAM = 0xF030;
    const SC_RESTORE: WPARAM = 0xF120;
    const SC_CLOSE: WPARAM = 0xF060;

    const HTCLIENT: LRESULT = 1;
    const HTCAPTION: LRESULT = 2;
    const HTMAXBUTTON: LRESULT = 9;
    const HTLEFT: LRESULT = 10;
    const HTRIGHT: LRESULT = 11;
    const HTTOP: LRESULT = 12;
    const HTTOPLEFT: LRESULT = 13;
    const HTTOPRIGHT: LRESULT = 14;
    const HTBOTTOM: LRESULT = 15;
    const HTBOTTOMLEFT: LRESULT = 16;
    const HTBOTTOMRIGHT: LRESULT = 17;

    const SM_CXFRAME: i32 = 32;
    const SM_CYFRAME: i32 = 33;
    const SM_CXPADDEDBORDER: i32 = 92;

    const SW_MINIMIZE: i32 = 6;
    const SW_MAXIMIZE: i32 = 3;
    const SW_RESTORE: i32 = 9;
    const SWP_NOSIZE: UINT = 0x0001;
    const SWP_NOMOVE: UINT = 0x0002;
    const SWP_NOZORDER: UINT = 0x0004;
    const SWP_FRAMECHANGED: UINT = 0x0020;

    const MONITOR_DEFAULTTONEAREST: DWORD = 2;
    const WA_INACTIVE: usize = 0;

    const DWMWA_USE_IMMERSIVE_DARK_MODE: DWORD = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: DWORD = 33;
    const DWMWCP_ROUND: i32 = 2;

    const TME_NONCLIENT: DWORD = 0x0010;
    const TME_LEAVE: DWORD = 0x0002;

    #[repr(C)]
    struct TRACKMOUSEEVENT {
        cb_size: DWORD,
        dw_flags: DWORD,
        hwnd_track: HWND,
        dw_hover_time: DWORD,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetCurrentThreadId() -> DWORD;
        fn EnumThreadWindows(dw_thread_id: DWORD, lpfn: WNDENUMPROC, lparam: LPARAM) -> BOOL;
        fn IsWindowVisible(hwnd: HWND) -> BOOL;
        fn GetWindow(hwnd: HWND, u_cmd: UINT) -> HWND;
        fn GetWindowRect(hwnd: HWND, lp_rect: *mut RECT) -> BOOL;
        fn IsZoomed(hwnd: HWND) -> BOOL;
        fn GetDpiForWindow(hwnd: HWND) -> UINT;
        fn GetSystemMetricsForDpi(n_index: i32, dpi: UINT) -> i32;
        fn SetWindowPos(
            hwnd: HWND,
            hwnd_insert_after: HWND,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: UINT,
        ) -> BOOL;
        fn ShowWindow(hwnd: HWND, n_cmd_show: i32) -> BOOL;
        fn PostMessageW(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> BOOL;
        fn ScreenToClient(hwnd: HWND, lp_point: *mut POINT) -> BOOL;
        fn MonitorFromWindow(hwnd: HWND, dw_flags: DWORD) -> HMONITOR;
        fn GetMonitorInfoW(hmonitor: HMONITOR, lpmi: *mut MONITORINFO) -> BOOL;
        fn TrackMouseEvent(lp_event_track: *mut TRACKMOUSEEVENT) -> BOOL;
        fn ReleaseCapture() -> BOOL;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmExtendFrameIntoClientArea(hwnd: HWND, p_mar_inset: *const MARGINS) -> HRESULT;
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            dw_attribute: DWORD,
            pv_attribute: *const c_void,
            cb_attribute: DWORD,
        ) -> HRESULT;
    }

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(
            hwnd: HWND,
            pfn_subclass: SUBCLASSPROC,
            u_id_subclass: usize,
            dw_ref_data: usize,
        ) -> BOOL;
        fn RemoveWindowSubclass(
            hwnd: HWND,
            pfn_subclass: SUBCLASSPROC,
            u_id_subclass: usize,
        ) -> BOOL;
        fn DefSubclassProc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    }

    const GW_OWNER: UINT = 4;

    static WINDOW_HWND: AtomicIsize = AtomicIsize::new(0);
    static IS_LIGHT_THEME: AtomicBool = AtomicBool::new(false);
    static SUBCLASS_INSTALLED: AtomicBool = AtomicBool::new(false);
    static MAX_BTN_PRESSED: AtomicBool = AtomicBool::new(false);
    static MAX_BTN_HOVERED: AtomicBool = AtomicBool::new(false);
    static TITLEBAR_HEIGHT_PX: AtomicI32 = AtomicI32::new(38);
    static CONTROLS_WIDTH_PX: AtomicI32 = AtomicI32::new(138); // 3 * 46px
    static MAX_BTN_WIDTH_PX: AtomicI32 = AtomicI32::new(46);
    static CLOSE_BTN_WIDTH_PX: AtomicI32 = AtomicI32::new(46);
    static LAST_DPI: AtomicU32 = AtomicU32::new(96);

    static APP_WEAK: Mutex<Option<slint::Weak<App>>> = Mutex::new(None);

    thread_local! {
        static FOUND_HWND: Cell<isize> = const { Cell::new(0) };
    }

    unsafe extern "system" fn enum_thread_wnd_proc(hwnd: HWND, _lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
            FOUND_HWND.with(|c| c.set(hwnd as isize));
            return 0; // stop
        }
        1
    }

    fn find_current_thread_hwnd() -> HWND {
        FOUND_HWND.with(|c| c.set(0));
        unsafe {
            let tid = GetCurrentThreadId();
            EnumThreadWindows(tid, Some(enum_thread_wnd_proc), 0);
        }
        FOUND_HWND.with(|c| c.get() as HWND)
    }

    #[inline]
    fn get_dpi(hwnd: HWND) -> UINT {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi == 0 {
            96
        } else {
            LAST_DPI.store(dpi, Ordering::Relaxed);
            dpi
        }
    }

    #[inline]
    fn scale_px(logical: i32, dpi: UINT) -> i32 {
        ((logical as f64) * (dpi as f64) / 96.0).round() as i32
    }

    fn apply_dwm_attributes(hwnd: HWND, is_light: bool) {
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let margins = MARGINS {
                cx_left_width: 0,
                cx_right_width: 0,
                cy_top_height: 1,
                cy_bottom_height: 0,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

            let dark_mode: i32 = if is_light { 0 } else { 1 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_mode as *const _ as *const c_void,
                std::mem::size_of::<i32>() as DWORD,
            );

            let corner_pref: i32 = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner_pref as *const _ as *const c_void,
                std::mem::size_of::<i32>() as DWORD,
            );
        }
    }

    fn notify_slint_window_state(maximized: Option<bool>, focused: Option<bool>) {
        if let Ok(guard) = APP_WEAK.lock() {
            if let Some(weak) = guard.clone() {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        if let Some(m) = maximized {
                            app.set_window_maximized(m);
                        }
                        if let Some(f) = focused {
                            app.set_window_focused(f);
                        }
                    }
                });
            }
        }
    }

    fn notify_slint_max_btn(hovered: bool, pressed: bool) {
        if let Ok(guard) = APP_WEAK.lock() {
            if let Some(weak) = guard.clone() {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = weak.upgrade() {
                        app.set_window_max_hovered(hovered);
                        app.set_window_max_pressed(pressed);
                    }
                });
            }
        }
    }

    #[inline]
    fn loword_i16(lparam: LPARAM) -> i32 {
        (lparam as i16) as i32
    }

    #[inline]
    fn hiword_i16(lparam: LPARAM) -> i32 {
        ((lparam >> 16) as i16) as i32
    }

    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: UINT,
        wparam: WPARAM,
        lparam: LPARAM,
        id_subclass: usize,
        _ref_data: usize,
    ) -> LRESULT {
        match msg {
            WM_NCCALCSIZE => {
                if wparam != 0 {
                    let zoomed = IsZoomed(hwnd) != 0;
                    if zoomed {
                        let params = &mut *(lparam as *mut NCCALCSIZE_PARAMS);
                        let dpi = get_dpi(hwnd);
                        let frame_x = GetSystemMetricsForDpi(SM_CXFRAME, dpi)
                            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                        let frame_y = GetSystemMetricsForDpi(SM_CYFRAME, dpi)
                            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);

                        // Clamp to monitor work area so maximized windows never bleed off-screen or cover the taskbar.
                        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        if !mon.is_null() {
                            let mut mi = MONITORINFO {
                                cb_size: std::mem::size_of::<MONITORINFO>() as DWORD,
                                rc_monitor: RECT::default(),
                                rc_work: RECT::default(),
                                dw_flags: 0,
                            };
                            if GetMonitorInfoW(mon, &mut mi) != 0 {
                                params.rgrc[0] = mi.rc_work;
                                return 0;
                            }
                        }
                        params.rgrc[0].left += frame_x;
                        params.rgrc[0].top += frame_y;
                        params.rgrc[0].right -= frame_x;
                        params.rgrc[0].bottom -= frame_y;
                    }
                    return 0;
                }
            }
            WM_NCHITTEST => {
                let screen_x = loword_i16(lparam);
                let screen_y = hiword_i16(lparam);
                let mut rc = RECT::default();
                if GetWindowRect(hwnd, &mut rc) != 0 {
                    let dpi = get_dpi(hwnd);
                    let border = scale_px(6, dpi);
                    let zoomed = IsZoomed(hwnd) != 0;

                    if !zoomed {
                        let on_left = screen_x >= rc.left && screen_x < rc.left + border;
                        let on_right = screen_x < rc.right && screen_x >= rc.right - border;
                        let on_top = screen_y >= rc.top && screen_y < rc.top + border;
                        let on_bottom = screen_y < rc.bottom && screen_y >= rc.bottom - border;

                        if on_top && on_left {
                            return HTTOPLEFT;
                        }
                        if on_top && on_right {
                            return HTTOPRIGHT;
                        }
                        if on_bottom && on_left {
                            return HTBOTTOMLEFT;
                        }
                        if on_bottom && on_right {
                            return HTBOTTOMRIGHT;
                        }
                        if on_left {
                            return HTLEFT;
                        }
                        if on_right {
                            return HTRIGHT;
                        }
                        if on_top {
                            return HTTOP;
                        }
                        if on_bottom {
                            return HTBOTTOM;
                        }
                    }

                    let mut pt = POINT {
                        x: screen_x,
                        y: screen_y,
                    };
                    let _ = ScreenToClient(hwnd, &mut pt);
                    let tb_h = scale_px(TITLEBAR_HEIGHT_PX.load(Ordering::Relaxed), dpi);
                    let client_w = rc.right - rc.left;

                    if pt.y >= 0 && pt.y < tb_h {
                        let close_w = scale_px(CLOSE_BTN_WIDTH_PX.load(Ordering::Relaxed), dpi);
                        let max_w = scale_px(MAX_BTN_WIDTH_PX.load(Ordering::Relaxed), dpi);
                        let total_ctrl_w = scale_px(CONTROLS_WIDTH_PX.load(Ordering::Relaxed), dpi);

                        let right_edge = client_w;
                        let close_left = right_edge - close_w;
                        let max_left = close_left - max_w;
                        let ctrl_left = right_edge - total_ctrl_w;

                        if pt.x >= max_left && pt.x < close_left {
                            return HTMAXBUTTON;
                        }
                        if pt.x >= ctrl_left && pt.x < right_edge {
                            return HTCLIENT;
                        }
                        return HTCAPTION;
                    }
                }
                return HTCLIENT;
            }
            WM_NCMOUSEMOVE => {
                if wparam as LRESULT == HTMAXBUTTON {
                    if !MAX_BTN_HOVERED.swap(true, Ordering::Relaxed) {
                        notify_slint_max_btn(true, MAX_BTN_PRESSED.load(Ordering::Relaxed));
                        let mut tme = TRACKMOUSEEVENT {
                            cb_size: std::mem::size_of::<TRACKMOUSEEVENT>() as DWORD,
                            dw_flags: TME_NONCLIENT | TME_LEAVE,
                            hwnd_track: hwnd,
                            dw_hover_time: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    return 0;
                } else if MAX_BTN_HOVERED.swap(false, Ordering::Relaxed) {
                    MAX_BTN_PRESSED.store(false, Ordering::Relaxed);
                    notify_slint_max_btn(false, false);
                }
            }
            WM_NCMOUSELEAVE => {
                if MAX_BTN_HOVERED.swap(false, Ordering::Relaxed)
                    || MAX_BTN_PRESSED.swap(false, Ordering::Relaxed)
                {
                    notify_slint_max_btn(false, false);
                }
            }
            WM_NCLBUTTONDOWN => {
                if wparam as LRESULT == HTMAXBUTTON {
                    MAX_BTN_PRESSED.store(true, Ordering::Relaxed);
                    notify_slint_max_btn(true, true);
                    return 0;
                }
            }
            WM_NCLBUTTONUP => {
                if wparam as LRESULT == HTMAXBUTTON {
                    let was_pressed = MAX_BTN_PRESSED.swap(false, Ordering::Relaxed);
                    notify_slint_max_btn(true, false);
                    if was_pressed {
                        let _ = ReleaseCapture();
                        let zoomed = IsZoomed(hwnd) != 0;
                        let cmd = if zoomed { SC_RESTORE } else { SC_MAXIMIZE };
                        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, cmd, 0);
                    }
                    return 0;
                }
                if MAX_BTN_PRESSED.swap(false, Ordering::Relaxed) {
                    notify_slint_max_btn(false, false);
                }
            }
            WM_SIZE => {
                let zoomed = IsZoomed(hwnd) != 0;
                notify_slint_window_state(Some(zoomed), None);
            }
            WM_ACTIVATE => {
                let active = (wparam & 0xFFFF) != WA_INACTIVE;
                notify_slint_window_state(None, Some(active));
            }
            WM_NCDESTROY => {
                SUBCLASS_INSTALLED.store(false, Ordering::Relaxed);
                WINDOW_HWND.store(0, Ordering::Relaxed);
                let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), id_subclass);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }

    pub fn install(app: &App, is_light: bool) {
        if SUBCLASS_INSTALLED.load(Ordering::Relaxed) {
            sync_window_theme(is_light);
            return;
        }
        let hwnd = find_current_thread_hwnd();
        if hwnd.is_null() {
            return;
        }
        if let Ok(mut guard) = APP_WEAK.lock() {
            *guard = Some(app.as_weak());
        }
        WINDOW_HWND.store(hwnd as isize, Ordering::Relaxed);
        IS_LIGHT_THEME.store(is_light, Ordering::Relaxed);

        unsafe {
            let ok = SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0);
            if ok != 0 {
                SUBCLASS_INSTALLED.store(true, Ordering::Relaxed);
                apply_dwm_attributes(hwnd, is_light);
                let _ = SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
                app.set_window_maximized(IsZoomed(hwnd) != 0);
                app.set_window_focused(true);
            }
        }
    }

    pub fn sync_window_theme(is_light: bool) {
        IS_LIGHT_THEME.store(is_light, Ordering::Relaxed);
        let raw = WINDOW_HWND.load(Ordering::Relaxed);
        if raw != 0 {
            apply_dwm_attributes(raw as HWND, is_light);
        }
    }

    pub fn minimize() {
        let raw = WINDOW_HWND.load(Ordering::Relaxed);
        if raw != 0 {
            unsafe {
                let _ = ShowWindow(raw as HWND, SW_MINIMIZE);
            }
        }
    }

    pub fn toggle_maximize() {
        let raw = WINDOW_HWND.load(Ordering::Relaxed);
        if raw != 0 {
            let hwnd = raw as HWND;
            unsafe {
                let cmd = if IsZoomed(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                let _ = ShowWindow(hwnd, cmd);
            }
        }
    }

    #[allow(dead_code)]
    pub fn set_maximized(maximize: bool) {
        let raw = WINDOW_HWND.load(Ordering::Relaxed);
        if raw != 0 {
            unsafe {
                let _ = ShowWindow(raw as HWND, if maximize { SW_MAXIMIZE } else { SW_RESTORE });
            }
        }
    }

    pub fn close() {
        let raw = WINDOW_HWND.load(Ordering::Relaxed);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(raw as HWND, WM_SYSCOMMAND, SC_CLOSE, 0);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use crate::App;

    pub fn install(_app: &App, _is_light: bool) {}
    pub fn sync_window_theme(_is_light: bool) {}
    pub fn minimize() {}
    pub fn toggle_maximize() {}
    #[allow(dead_code)]
    pub fn set_maximized(_maximize: bool) {}
    pub fn close() {}
}

pub use imp::{close, install, minimize, sync_window_theme, toggle_maximize};
