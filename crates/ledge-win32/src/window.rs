#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForegroundAppState {
    pub process_name: String,
    pub is_maximized: bool,
    pub is_fullscreen: bool,
    pub is_self: bool,
    pub is_transient_shell: bool,
}

#[cfg(windows)]
mod win {
    use super::ForegroundAppState;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, POINT, RECT,
    };
    use windows::Win32::Graphics::Dwm::{
        DwmFlush, DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAK, DWMWA_CLOAKED,
        DWMWA_TRANSITIONS_FORCEDISABLED,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO,
        MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindow,
        GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, IsZoomed, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, GWL_EXSTYLE, GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOPMOST, SWP_ASYNCWINDOWPOS,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
        SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };

    /// Applies island window styles. Only pass `refresh_taskbar = true` ONCE right after initial
    /// window creation — never during hover/expand/collapse, because `ShowWindow(SW_HIDE)` on a
    /// live DirectComposition DX12 window causes it to blank/vanish!
    pub fn apply_island_styles(hwnd_raw: isize, interactive: bool, refresh_taskbar: bool) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let old_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut style =
                (old_style | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
            if interactive {
                style &= !(WS_EX_NOACTIVATE.0 as isize);
            } else {
                style |= WS_EX_NOACTIVATE.0 as isize;
            }
            let do_hide_cycle = refresh_taskbar
                && ((old_style & WS_EX_TOOLWINDOW.0 as isize) == 0
                    || (old_style & WS_EX_APPWINDOW.0 as isize) != 0);
            if do_hide_cycle {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            if style != old_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
            }
            if do_hide_cycle {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn position_at_top_edge(
        hwnd_raw: isize,
        offset_pct: f32,
        follow_cursor_monitor: bool,
        visible_logical_w: Option<f64>,
    ) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let monitor = if follow_cursor_monitor {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            };

            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
                return;
            }
            let mut win_rect = RECT::default();
            if GetWindowRect(hwnd, &mut win_rect).is_err() {
                return;
            }
            let win_w = win_rect.right - win_rect.left;
            let mon = mi.rcMonitor; // Flush against very top pixel of the monitor!
            let mon_w = (mon.right - mon.left).max(1);
            let dpi = GetDpiForWindow(hwnd);
            let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
            let vis_w = visible_logical_w
                .map(|w| (w * scale).round() as i32)
                .unwrap_or(win_w)
                .clamp(80, win_w);
            let inset = ((win_w - vis_w) / 2).max(0);
            let min_x = mon.left + 8 - inset;
            let max_x = mon.right - 8 - (win_w - inset);

            let pct = offset_pct.clamp(3.0, 97.0) as f64 / 100.0;
            let desired_cx = mon.left as f64 + mon_w as f64 * pct;
            let raw_x = (desired_cx - win_w as f64 / 2.0).round() as i32;
            let x = if min_x <= max_x {
                raw_x.clamp(min_x, max_x)
            } else {
                mon.left + (mon_w - win_w) / 2
            };
            let y = mon.top;

            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// VSync-locked (`DwmFlush`) horizontal drag along the top edge (across monitors too)
    /// while the primary mouse button remains pressed, returning the final `top_offset_pct`.
    pub fn run_horizontal_drag(
        hwnd_raw: isize,
        visible_logical_w: f64,
        grab_client_x: Option<f64>,
    ) -> Option<f32> {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                return None;
            }
            let mut start_pt = POINT::default();
            let mut wr = RECT::default();
            if GetCursorPos(&mut start_pt).is_err() || GetWindowRect(hwnd, &mut wr).is_err() {
                return None;
            }
            let win_w = wr.right - wr.left;
            let mut dpi = GetDpiForWindow(hwnd);
            let mut scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };

            // Anchor directly to the exact pointerdown pixel inside the window for zero sticky lag
            let grab_offset_x = grab_client_x
                .map(|cx| (cx * scale).round() as i32)
                .filter(|&off| off >= 0 && off <= win_w)
                .unwrap_or_else(|| start_pt.x - wr.left);

            let mut cached_mon = RECT::default();
            let mut has_mon = false;
            let mut last_x = wr.left;
            let mut last_y = wr.top;
            let mut final_pct: Option<f32> = None;

            loop {
                if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                    break;
                }
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let need_mon_refresh = !has_mon
                        || pt.x < cached_mon.left
                        || pt.x >= cached_mon.right
                        || pt.y < cached_mon.top
                        || pt.y >= cached_mon.bottom;
                    if need_mon_refresh {
                        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                            cached_mon = mi.rcMonitor;
                            has_mon = true;
                            dpi = GetDpiForWindow(hwnd);
                            scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
                        }
                    }

                    if has_mon {
                        let mon = cached_mon;
                        let mon_w = (mon.right - mon.left).max(1);
                        let vis_w = (visible_logical_w * scale).round() as i32;
                        let inset = ((win_w - vis_w) / 2).max(0);
                        let min_x = mon.left + 8 - inset;
                        let max_x = mon.right - 8 - (win_w - inset);

                        let raw_x = pt.x - grab_offset_x;
                        let x = if min_x <= max_x {
                            raw_x.clamp(min_x, max_x)
                        } else {
                            mon.left + (mon_w - win_w) / 2
                        };
                        let y = mon.top;

                        if x != last_x || y != last_y {
                            last_x = x;
                            last_y = y;
                            let _ = SetWindowPos(
                                hwnd,
                                HWND_TOPMOST,
                                x,
                                y,
                                0,
                                0,
                                SWP_NOSIZE
                                    | SWP_NOACTIVATE
                                    | SWP_NOZORDER
                                    | SWP_ASYNCWINDOWPOS
                                    | SWP_NOSENDCHANGING,
                            );
                        }
                        let cx = x as f64 + win_w as f64 / 2.0;
                        let pct = ((cx - mon.left as f64) / mon_w as f64 * 100.0).clamp(3.0, 97.0);
                        final_pct = Some(pct as f32);
                    }
                }
                // Sync cleanly to exact DWM VSync frame (60/120/144/240Hz) — zero 15.6ms timer stutter!
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(4));
                }
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
            final_pct
        }
    }

    /// Anchors the island flush against the Left or Right edge of the monitor,
    /// centered vertically at `offset_pct` within the monitor's usable work area.
    pub fn position_at_side_edge(
        hwnd_raw: isize,
        is_left: bool,
        offset_pct: f32,
        follow_cursor_monitor: bool,
        visible_logical_h: Option<f64>,
    ) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let monitor = if follow_cursor_monitor {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            };

            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
                return;
            }
            let mut win_rect = RECT::default();
            if GetWindowRect(hwnd, &mut win_rect).is_err() {
                return;
            }
            let win_w = win_rect.right - win_rect.left;
            let win_h = win_rect.bottom - win_rect.top;
            let mon = mi.rcMonitor;
            let work = mi.rcWork;
            let work_h = (work.bottom - work.top).max(1);
            let dpi = GetDpiForWindow(hwnd);
            let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
            let vis_h = visible_logical_h
                .map(|h| (h * scale).round() as i32)
                .unwrap_or(win_h)
                .clamp(96, win_h);
            let inset_y = ((win_h - vis_h) / 2).max(0);
            // Leave comfortable room for floating Combo HUD above collapsed capsule and avoid taskbar below
            let top_pad = if vis_h < (420.0 * scale) as i32 {
                (44.0 * scale).round() as i32
            } else {
                (8.0 * scale).round() as i32
            };
            let bot_pad = (10.0 * scale).round() as i32;
            let min_y = work.top + top_pad - inset_y;
            let max_y = work.bottom - bot_pad - (win_h - inset_y);

            let pct = offset_pct.clamp(8.0, 92.0) as f64 / 100.0;
            let desired_cy = work.top as f64 + work_h as f64 * pct;
            let raw_y = (desired_cy - win_h as f64 / 2.0).round() as i32;
            let y = if min_y <= max_y {
                raw_y.clamp(min_y, max_y)
            } else {
                work.top + (work_h - win_h) / 2
            };
            let x = if is_left { mon.left } else { mon.right - win_w };

            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// VSync-locked (`DwmFlush`) vertical drag along the Left or Right screen edge
    /// while the primary mouse button remains pressed, returning the final `side_offset_pct`.
    pub fn run_vertical_drag(
        hwnd_raw: isize,
        is_left: bool,
        visible_logical_h: f64,
        grab_client_y: Option<f64>,
    ) -> Option<f32> {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                return None;
            }
            let mut start_pt = POINT::default();
            let mut wr = RECT::default();
            if GetCursorPos(&mut start_pt).is_err() || GetWindowRect(hwnd, &mut wr).is_err() {
                return None;
            }
            let win_w = wr.right - wr.left;
            let win_h = wr.bottom - wr.top;
            let dpi = GetDpiForWindow(hwnd);
            let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };

            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
                return None;
            }
            let mon = mi.rcMonitor;
            let work = mi.rcWork;
            let work_h = (work.bottom - work.top).max(1);

            let grab_offset_y = grab_client_y
                .map(|cy| (cy * scale).round() as i32)
                .filter(|&off| off >= 0 && off <= win_h)
                .unwrap_or_else(|| start_pt.y - wr.top);

            let vis_h = (visible_logical_h * scale).round() as i32;
            let inset_y = ((win_h - vis_h) / 2).max(0);
            let top_pad = if vis_h < (420.0 * scale) as i32 {
                (44.0 * scale).round() as i32
            } else {
                (8.0 * scale).round() as i32
            };
            let bot_pad = (10.0 * scale).round() as i32;
            let min_y = work.top + top_pad - inset_y;
            let max_y = work.bottom - bot_pad - (win_h - inset_y);
            let x = if is_left { mon.left } else { mon.right - win_w };

            let mut last_y = wr.top;
            let mut final_pct: Option<f32> = None;

            loop {
                if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                    break;
                }
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let raw_y = pt.y - grab_offset_y;
                    let y = if min_y <= max_y {
                        raw_y.clamp(min_y, max_y)
                    } else {
                        work.top + (work_h - win_h) / 2
                    };
                    if y != last_y {
                        last_y = y;
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            x,
                            y,
                            0,
                            0,
                            SWP_NOSIZE
                                | SWP_NOACTIVATE
                                | SWP_NOZORDER
                                | SWP_ASYNCWINDOWPOS
                                | SWP_NOSENDCHANGING,
                        );
                    }
                    let cy = y as f64 + win_h as f64 / 2.0;
                    let pct = ((cy - work.top as f64) / work_h as f64 * 100.0).clamp(8.0, 92.0);
                    final_pct = Some(pct as f32);
                }
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(4));
                }
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
            final_pct
        }
    }

    /// Returns live OS cursor position in logical pixels relative to the top-left of `hwnd_raw`.
    pub fn cursor_local_logical(hwnd_raw: isize) -> Option<(f64, f64)> {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_err() {
                return None;
            }
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return None;
            }
            let dpi = GetDpiForWindow(hwnd);
            let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
            Some(((pt.x - wr.left) as f64 / scale, (pt.y - wr.top) as f64 / scale))
        }
    }

    /// Returns whether the live OS cursor currently sits inside the logical hitbox
    /// relative to the top-left of `hwnd_raw`.
    pub fn cursor_in_logical_rect(
        hwnd_raw: isize,
        rx: f64,
        ry: f64,
        rw: f64,
        rh: f64,
    ) -> bool {
        let Some((local_x, local_y)) = cursor_local_logical(hwnd_raw) else {
            return false;
        };
        local_x >= rx && local_x <= rx + rw && local_y >= ry && local_y <= ry + rh
    }

    pub fn set_click_through(hwnd_raw: isize, ignore: bool) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let mut style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ignore {
                style |= (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize;
            } else {
                style &= !(WS_EX_TRANSPARENT.0 as isize);
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        }
    }

    pub fn set_window_visible(hwnd_raw: isize, visible: bool) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
            if visible {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        }
    }

    fn is_window_cloaked(hwnd: HWND) -> bool {
        unsafe {
            let mut cloaked: u32 = 0;
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok()
                && cloaked != 0
        }
    }

    /// Ensures the island stays strictly at the top of the `HWND_TOPMOST` Z-order band
    /// without stealing focus (`SWP_NOACTIVATE`) or causing unnecessary redraws when already on top.
    pub fn ensure_window_topmost(hwnd_raw: isize) {
        if hwnd_raw == 0 {
            return;
        }
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            if !IsWindowVisible(hwnd).as_bool() || is_window_cloaked(hwnd) {
                return;
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut needs_raise = (ex & WS_EX_TOPMOST.0 as isize) == 0;
            if !needs_raise {
                let mut prev = GetWindow(hwnd, GW_HWNDPREV).unwrap_or_default();
                let mut steps = 0usize;
                while !prev.0.is_null() && steps < 48 {
                    steps += 1;
                    if IsWindowVisible(prev).as_bool() && !is_window_cloaked(prev) {
                        let mut pr = RECT::default();
                        if GetWindowRect(prev, &mut pr).is_ok()
                            && (pr.right - pr.left) > 2
                            && (pr.bottom - pr.top) > 2
                        {
                            let cls = window_class_name(prev);
                            // Higher OS-reserved ZBID shell overlays cannot be beaten by normal HWND_TOPMOST.
                            let is_os_band = matches!(
                                cls.as_str(),
                                "Windows.UI.Core.CoreWindow"
                                    | "ForegroundStaging"
                                    | "ApplicationManager_DesktopShellWindow"
                                    | "XamlExplorerHostIslandWindow"
                                    | "MultitaskingViewFrame"
                                    | "TaskListThumbnailWnd"
                                    | "IME"
                                    | "MSCTFIME UI"
                            );
                            if !is_os_band {
                                needs_raise = true;
                                break;
                            }
                        }
                    }
                    prev = GetWindow(prev, GW_HWNDPREV).unwrap_or_default();
                }
            }
            if needs_raise {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        }
    }

    pub fn focus_window(hwnd_raw: isize) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub fn center_window_on_cursor_monitor(hwnd_raw: isize) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let mut pt = POINT::default();
            let monitor = if GetCursorPos(&mut pt).is_ok() {
                MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            };
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
                return;
            }
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return;
            }
            let win_w = (wr.right - wr.left).max(1);
            let win_h = (wr.bottom - wr.top).max(1);
            let work = mi.rcWork;
            let work_w = (work.right - work.left).max(400);
            let work_h = (work.bottom - work.top).max(300);
            let clamped_w = win_w.min(work_w - 24);
            let clamped_h = win_h.min(work_h - 24);
            let x = work.left + (work_w - clamped_w) / 2;
            let y = work.top + (work_h - clamped_h) / 2;
            let flags = if clamped_w != win_w || clamped_h != win_h {
                SWP_NOZORDER | SWP_NOACTIVATE
            } else {
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE
            };
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                x.max(work.left),
                y.max(work.top),
                clamped_w,
                clamped_h,
                flags,
            );
        }
    }

    pub fn is_foreground_window(hwnd_raw: isize) -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            !fg.0.is_null() && fg.0 as isize == hwnd_raw
        }
    }

    pub fn is_primary_button_down() -> bool {
        unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
    }

    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                Some((pt.x, pt.y))
            } else {
                None
            }
        }
    }

    /// Tracks a clipboard item drag on a background thread at DWM VSync.
    /// Returns `Some((screen_x, screen_y, still_pressed))` as soon as the cursor leaves
    /// the expanded island rect (or is released outside it), or `None` if released inside.
    pub fn track_drag_tearoff(
        island_hwnd: isize,
        rx: f64,
        ry: f64,
        rw: f64,
        rh: f64,
    ) -> Option<(i32, i32, bool)> {
        unsafe {
            loop {
                let down = (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0;
                let mut pt = POINT::default();
                let has_pt = GetCursorPos(&mut pt).is_ok();
                let outside = !cursor_in_logical_rect(island_hwnd, rx, ry, rw, rh);

                if outside && has_pt {
                    return Some((pt.x, pt.y, down));
                }
                if !down {
                    return None;
                }
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            }
        }
    }

    pub fn set_dwm_transitions_disabled(hwnd_raw: isize, disabled: bool) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let val: u32 = if disabled { 1 } else { 0 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &val as *const u32 as *const _,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    /// Cloaks or uncloaks the window at the Windows DWM compositor level without toggling
    /// `WS_VISIBLE`, allowing DX12 swapchain frames to render and flush cleanly while the
    /// HWND repositions across screen edges (zero mid-screen ghost frames!).
    pub fn set_window_cloaked(hwnd_raw: isize, cloaked: bool) {
        if hwnd_raw == 0 {
            return;
        }
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let val: BOOL = BOOL::from(cloaked);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CLOAK,
                &val as *const BOOL as *const _,
                std::mem::size_of::<BOOL>() as u32,
            );
        }
    }

    pub fn window_scale_factor(hwnd_raw: isize) -> f64 {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let dpi = GetDpiForWindow(hwnd);
            if dpi > 0 {
                dpi as f64 / 96.0
            } else {
                1.0
            }
        }
    }

    pub fn apply_sticky_styles(hwnd_raw: isize, always_on_top: bool) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let old_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let style =
                (old_style | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
            if style != old_style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
            }
            let z = if always_on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn set_window_topmost(hwnd_raw: isize, topmost: bool) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let z = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn set_window_pos_size(hwnd_raw: isize, x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let flags = if w > 0 && h > 0 {
                SWP_NOZORDER | SWP_NOACTIVATE
            } else {
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE
            };
            let _ = SetWindowPos(hwnd, HWND::default(), x, y, w.max(0), h.max(0), flags);
        }
    }

    pub fn get_window_rect_tuple(hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return None;
            }
            Some((
                wr.left,
                wr.top,
                (wr.right - wr.left).max(1),
                (wr.bottom - wr.top).max(1),
            ))
        }
    }

    /// VSync-locked (`DwmFlush`) non-blocking 2D window drag meant to run on a background thread.
    /// NEVER blocks the UI event loop and NEVER enters Windows' modal `WM_NCLBUTTONDOWN` loop!
    pub fn run_window_drag(hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                return None;
            }
            let mut start_pt = POINT::default();
            let mut start_wr = RECT::default();
            if GetCursorPos(&mut start_pt).is_err() || GetWindowRect(hwnd, &mut start_wr).is_err() {
                return None;
            }
            let win_w = (start_wr.right - start_wr.left).max(1);
            let win_h = (start_wr.bottom - start_wr.top).max(1);
            let mut last_x = start_wr.left;
            let mut last_y = start_wr.top;

            loop {
                if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                    break;
                }
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let nx = start_wr.left + (pt.x - start_pt.x);
                    let ny = start_wr.top + (pt.y - start_pt.y);
                    if nx != last_x || ny != last_y {
                        last_x = nx;
                        last_y = ny;
                        let _ = SetWindowPos(
                            hwnd,
                            HWND::default(),
                            nx,
                            ny,
                            0,
                            0,
                            SWP_NOSIZE
                                | SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | SWP_NOSENDCHANGING
                                | SWP_ASYNCWINDOWPOS,
                        );
                    }
                }
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            }
            Some((last_x, last_y, win_w, win_h))
        }
    }

    /// VSync-locked (`DwmFlush`) non-blocking bottom-right window resize on a background thread.
    pub fn run_window_resize_br(
        hwnd_raw: isize,
        min_w: i32,
        min_h: i32,
    ) -> Option<(i32, i32, i32, i32)> {
        unsafe {
            let hwnd = HWND(hwnd_raw as _);
            if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                return None;
            }
            let mut start_pt = POINT::default();
            let mut start_wr = RECT::default();
            if GetCursorPos(&mut start_pt).is_err() || GetWindowRect(hwnd, &mut start_wr).is_err() {
                return None;
            }
            let scale = window_scale_factor(hwnd_raw);
            let phys_min_w = ((min_w as f64) * scale).round() as i32;
            let phys_min_h = ((min_h as f64) * scale).round() as i32;
            let phys_max_w = (1200.0 * scale).round() as i32;
            let phys_max_h = (900.0 * scale).round() as i32;
            let start_w = (start_wr.right - start_wr.left).max(phys_min_w);
            let start_h = (start_wr.bottom - start_wr.top).max(phys_min_h);
            let mut last_w = start_w;
            let mut last_h = start_h;

            loop {
                if (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 {
                    break;
                }
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let nw = (start_w + (pt.x - start_pt.x)).clamp(phys_min_w, phys_max_w);
                    let nh = (start_h + (pt.y - start_pt.y)).clamp(phys_min_h, phys_max_h);
                    if nw != last_w || nh != last_h {
                        last_w = nw;
                        last_h = nh;
                        let _ = SetWindowPos(
                            hwnd,
                            HWND::default(),
                            0,
                            0,
                            nw,
                            nh,
                            SWP_NOMOVE
                                | SWP_NOZORDER
                                | SWP_NOACTIVATE
                                | SWP_ASYNCWINDOWPOS,
                        );
                    }
                }
                if DwmFlush().is_err() {
                    std::thread::sleep(std::time::Duration::from_millis(8));
                }
            }
            Some((start_wr.left, start_wr.top, last_w, last_h))
        }
    }

    pub fn read_system_dark_mode() -> bool {
        unsafe {
            let subkey: Vec<u16> =
                "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
                    .encode_utf16()
                    .collect();
            let val_name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
            .is_err()
            {
                return false;
            }
            let mut data: u32 = 1;
            let mut size = std::mem::size_of::<u32>() as u32;
            let ok = RegQueryValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                None,
                None,
                Some(&mut data as *mut u32 as *mut u8),
                Some(&mut size),
            )
            .is_ok();
            let _ = RegCloseKey(hkey);
            ok && data == 0
        }
    }

    pub struct SingleInstanceGuard {
        handle: HANDLE,
    }

    unsafe impl Send for SingleInstanceGuard {}
    unsafe impl Sync for SingleInstanceGuard {}

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }

    /// Acquires a named Win32 mutex. Returns `None` if another instance already holds it
    /// (and tries to bring an existing window titled `wake_title` to front).
    pub fn acquire_single_instance(name: &str, wake_title: Option<&str>) -> Option<SingleInstanceGuard> {
        unsafe {
            let wide: Vec<u16> = format!("Local\\{}\0", name).encode_utf16().collect();
            let Ok(handle) = CreateMutexW(None, false, PCWSTR(wide.as_ptr())) else {
                return None;
            };
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                if let Some(title) = wake_title {
                    let wt: Vec<u16> = format!("{}\0", title).encode_utf16().collect();
                    if let Ok(existing) = FindWindowW(PCWSTR::null(), PCWSTR(wt.as_ptr())) {
                        if !existing.is_invalid() {
                            let _ = ShowWindow(existing, SW_SHOWNOACTIVATE);
                            let _ = SetForegroundWindow(existing);
                        }
                    }
                }
                return None;
            }
            Some(SingleInstanceGuard { handle })
        }
    }

    pub fn is_fullscreen_busy() -> bool {
        unsafe {
            let state = match SHQueryUserNotificationState() {
                Ok(s) => s,
                Err(_) => return false,
            };
            let is_fs = state == QUNS_RUNNING_D3D_FULL_SCREEN
                || state == QUNS_BUSY
                || state == QUNS_PRESENTATION_MODE;
            if !is_fs {
                return false;
            }
            // Never hide Ledge when a screenshot overlay (Snipaste, SnippingTool, PixPin, ShareX, etc.)
            // or desktop shell temporarily covers the screen!
            let fg = crate::clipboard::foreground_app_name().to_ascii_lowercase();
            const IGNORED_OVERLAYS: &[&str] = &[
                "snipaste",
                "screenclippinghost",
                "snippingtool",
                "pixpin",
                "sharex",
                "flameshot",
                "fscapture",
                "greenshot",
                "picpick",
                "lightshot",
                "qqscreencapture",
                "wechat",
                "explorer",
                "桌面",
                "ledge",
                "ledge-native",
                "ledge-desktop",
            ];
            if IGNORED_OVERLAYS.iter().any(|name| fg.contains(name)) {
                return false;
            }
            true
        }
    }

    fn window_class_name(hwnd: HWND) -> String {
        unsafe {
            let mut buf = [0u16; 128];
            let n = GetClassNameW(hwnd, &mut buf);
            if n <= 0 {
                String::new()
            } else {
                String::from_utf16_lossy(&buf[..n as usize])
            }
        }
    }

    /// Inspects the current OS foreground window for per-app docking rules:
    /// executable stem, maximized state (including borderless maximized apps),
    /// true monitor-covering fullscreen state, and self/transient-shell flags.
    pub fn inspect_foreground_app() -> Option<ForegroundAppState> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let is_self = pid == std::process::id();
            let class_name = window_class_name(hwnd);
            let process_name = crate::clipboard::process_name_by_pid(pid).unwrap_or_default();
            let proc_lower = process_name.to_ascii_lowercase();

            const TRANSIENT_CLASSES: &[&str] = &[
                "Shell_TrayWnd",
                "Shell_SecondaryTrayWnd",
                "NotifyIconOverflowWindow",
                "TaskListThumbnailWnd",
                "MultitaskingViewFrame",
                "XamlExplorerHostIslandWindow",
            ];
            const TRANSIENT_PROCS: &[&str] = &[
                "searchhost",
                "searchapp",
                "shellexperiencehost",
                "startmenuexperiencehost",
                "textinputhost",
                "lockapp",
                "screenclippinghost",
                "snippingtool",
            ];
            let is_transient_shell = TRANSIENT_CLASSES.iter().any(|&c| c == class_name)
                || TRANSIENT_PROCS.iter().any(|&p| p == proc_lower);

            let is_desktop = class_name == "Progman" || class_name == "WorkerW";
            let mut is_maximized = false;
            let mut is_fullscreen = false;

            if !is_self && !is_transient_shell && !is_desktop {
                let zoomed = IsZoomed(hwnd).as_bool();
                let mut wr = RECT::default();
                if GetWindowRect(hwnd, &mut wr).is_ok() {
                    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                        let mon = mi.rcMonitor;
                        let work = mi.rcWork;
                        let win_w = (wr.right - wr.left).max(0);
                        let win_h = (wr.bottom - wr.top).max(0);
                        let work_w = (work.right - work.left).max(1);
                        let work_h = (work.bottom - work.top).max(1);

                        is_fullscreen = wr.left <= mon.left + 2
                            && wr.top <= mon.top + 2
                            && wr.right >= mon.right - 2
                            && wr.bottom >= mon.bottom - 2;
                        let covers_work = (win_w as f64) >= (work_w as f64) * 0.98
                            && (win_h as f64) >= (work_h as f64) * 0.96
                            && wr.left <= work.left + 12
                            && wr.top <= work.top + 12;
                        is_maximized = is_fullscreen || zoomed || covers_work;
                    } else {
                        is_maximized = zoomed;
                    }
                } else {
                    is_maximized = zoomed;
                }
            }

            Some(ForegroundAppState {
                process_name,
                is_maximized,
                is_fullscreen,
                is_self,
                is_transient_shell,
            })
        }
    }

    /// Lists deduplicated process names of currently open visible desktop windows (for 1-click rule chips in Settings).
    pub fn list_visible_desktop_apps() -> Vec<String> {
        struct EnumCtx {
            self_pid: u32,
            seen: std::collections::HashSet<String>,
            out: Vec<String>,
        }
        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut EnumCtx);
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if (ex & WS_EX_TOOLWINDOW.0 as isize) != 0 {
                return BOOL(1);
            }
            if GetWindowTextLengthW(hwnd) <= 0 {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == ctx.self_pid {
                return BOOL(1);
            }
            if let Some(name) = crate::clipboard::process_name_by_pid(pid) {
                let lower = name.to_ascii_lowercase();
                const SKIP: &[&str] = &[
                    "explorer",
                    "searchhost",
                    "searchapp",
                    "shellexperiencehost",
                    "startmenuexperiencehost",
                    "textinputhost",
                    "applicationframehost",
                    "systemsettings",
                    "nvidia overlay",
                    "ledge-native",
                    "ledge",
                ];
                if !name.is_empty() && !SKIP.iter().any(|&s| s == lower) && ctx.seen.insert(lower) {
                    ctx.out.push(name);
                }
            }
            BOOL(1)
        }

        let mut ctx = EnumCtx {
            self_pid: std::process::id(),
            seen: std::collections::HashSet::new(),
            out: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut EnumCtx as isize));
        }
        ctx.out.sort_by_key(|s| s.to_ascii_lowercase());
        ctx.out.truncate(12);
        ctx.out
    }

    /// Finds the largest top-level window matching any process stem in `hints` (including
    /// minimized windows), restores it if iconic, and activates it cleanly to the foreground.
    pub fn focus_app_by_process_hints(hints: &[String]) -> bool {
        if hints.is_empty() {
            return false;
        }
        let hints_lower: Vec<String> = hints
            .iter()
            .map(|h| h.trim().trim_end_matches(".exe").to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        if hints_lower.is_empty() {
            return false;
        }
        struct FindCtx<'a> {
            self_pid: u32,
            hints: &'a [String],
            best_hwnd: Option<HWND>,
            best_score: i64,
        }
        unsafe extern "system" fn enum_find(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut FindCtx<'_>);
            if !IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if (ex & WS_EX_TOOLWINDOW.0 as isize) != 0 {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == ctx.self_pid {
                return BOOL(1);
            }
            let Some(name) = crate::clipboard::process_name_by_pid(pid) else {
                return BOOL(1);
            };
            let nl = name.to_ascii_lowercase();
            if !ctx.hints.iter().any(|h| nl == *h || nl.contains(h.as_str())) {
                return BOOL(1);
            }
            let mut wr = RECT::default();
            let area = if GetWindowRect(hwnd, &mut wr).is_ok() {
                let w = (wr.right - wr.left).max(0) as i64;
                let h = (wr.bottom - wr.top).max(0) as i64;
                w * h
            } else {
                0
            };
            let title_bonus = if GetWindowTextLengthW(hwnd) > 0 { 100_000 } else { 0 };
            let iconic_bonus = if IsIconic(hwnd).as_bool() { 500_000 } else { 0 };
            let score = area + title_bonus + iconic_bonus;
            if score > ctx.best_score {
                ctx.best_score = score;
                ctx.best_hwnd = Some(hwnd);
            }
            BOOL(1)
        }
        unsafe {
            let mut ctx = FindCtx {
                self_pid: std::process::id(),
                hints: &hints_lower,
                best_hwnd: None,
                best_score: -1,
            };
            let _ = EnumWindows(Some(enum_find), LPARAM(&mut ctx as *mut FindCtx<'_> as isize));
            if let Some(hwnd) = ctx.best_hwnd {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                } else {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
                let _ = SetForegroundWindow(hwnd);
                return true;
            }
            false
        }
    }
}

#[cfg(windows)]
pub use win::{
    acquire_single_instance, apply_island_styles, apply_sticky_styles,
    center_window_on_cursor_monitor, cursor_in_logical_rect, cursor_local_logical,
    ensure_window_topmost, focus_app_by_process_hints, focus_window, get_cursor_pos,
    get_window_rect_tuple, inspect_foreground_app, is_foreground_window, is_fullscreen_busy,
    is_primary_button_down, list_visible_desktop_apps, position_at_side_edge, position_at_top_edge,
    read_system_dark_mode, run_horizontal_drag, run_vertical_drag, run_window_drag,
    run_window_resize_br, set_click_through, set_dwm_transitions_disabled, set_window_cloaked,
    set_window_pos_size, set_window_topmost, set_window_visible, track_drag_tearoff,
    window_scale_factor, SingleInstanceGuard,
};

#[cfg(not(windows))]
pub fn ensure_window_topmost(_hwnd_raw: isize) {}

#[cfg(not(windows))]
pub fn apply_island_styles(_hwnd_raw: isize, _interactive: bool, _refresh_taskbar: bool) {}
#[cfg(not(windows))]
pub fn position_at_top_edge(
    _hwnd_raw: isize,
    _offset_pct: f32,
    _follow_cursor_monitor: bool,
    _visible_logical_w: Option<f64>,
) {
}
#[cfg(not(windows))]
pub fn run_horizontal_drag(
    _hwnd_raw: isize,
    _visible_logical_w: f64,
    _grab_client_x: Option<f64>,
) -> Option<f32> {
    None
}
#[cfg(not(windows))]
pub fn position_at_side_edge(
    _hwnd_raw: isize,
    _is_left: bool,
    _offset_pct: f32,
    _follow_cursor_monitor: bool,
    _visible_logical_h: Option<f64>,
) {
}
#[cfg(not(windows))]
pub fn run_vertical_drag(
    _hwnd_raw: isize,
    _is_left: bool,
    _visible_logical_h: f64,
    _grab_client_y: Option<f64>,
) -> Option<f32> {
    None
}
#[cfg(not(windows))]
pub fn cursor_local_logical(_hwnd_raw: isize) -> Option<(f64, f64)> {
    None
}
#[cfg(not(windows))]
pub fn cursor_in_logical_rect(_hwnd_raw: isize, _rx: f64, _ry: f64, _rw: f64, _rh: f64) -> bool {
    true
}
#[cfg(not(windows))]
pub fn is_fullscreen_busy() -> bool {
    false
}
#[cfg(not(windows))]
pub fn inspect_foreground_app() -> Option<ForegroundAppState> {
    None
}
#[cfg(not(windows))]
pub fn list_visible_desktop_apps() -> Vec<String> {
    Vec::new()
}
#[cfg(not(windows))]
pub fn focus_app_by_process_hints(_hints: &[String]) -> bool {
    false
}
#[cfg(not(windows))]
pub fn center_window_on_cursor_monitor(_hwnd_raw: isize) {}
#[cfg(not(windows))]
pub fn is_foreground_window(_hwnd_raw: isize) -> bool {
    false
}
#[cfg(not(windows))]
pub fn is_primary_button_down() -> bool {
    false
}
#[cfg(not(windows))]
pub fn get_cursor_pos() -> Option<(i32, i32)> {
    None
}
#[cfg(not(windows))]
pub fn track_drag_tearoff(
    _island_hwnd: isize,
    _rx: f64,
    _ry: f64,
    _rw: f64,
    _rh: f64,
) -> Option<(i32, i32, bool)> {
    None
}
#[cfg(not(windows))]
pub fn set_dwm_transitions_disabled(_hwnd_raw: isize, _disabled: bool) {}
#[cfg(not(windows))]
pub fn set_window_cloaked(_hwnd_raw: isize, _cloaked: bool) {}
#[cfg(not(windows))]
pub fn window_scale_factor(_hwnd_raw: isize) -> f64 {
    1.0
}
#[cfg(not(windows))]
pub fn apply_sticky_styles(_hwnd_raw: isize, _always_on_top: bool) {}
#[cfg(not(windows))]
pub fn set_window_topmost(_hwnd_raw: isize, _topmost: bool) {}
#[cfg(not(windows))]
pub fn set_window_pos_size(_hwnd_raw: isize, _x: i32, _y: i32, _w: i32, _h: i32) {}
#[cfg(not(windows))]
pub fn get_window_rect_tuple(_hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
    None
}
#[cfg(not(windows))]
pub fn run_window_drag(_hwnd_raw: isize) -> Option<(i32, i32, i32, i32)> {
    None
}
#[cfg(not(windows))]
pub fn run_window_resize_br(
    _hwnd_raw: isize,
    _min_w: i32,
    _min_h: i32,
) -> Option<(i32, i32, i32, i32)> {
    None
}
