//! Privacy-safe Win32 input rhythm & idle time helpers.
//!
//! - `idle_duration_ms()` uses `GetLastInputInfo` to detect how long since the last mouse/keyboard
//!   activity (for smart sedentary drink-water timer reset).
//! - `TypingPulseMonitor` registers a non-blocking `RIDEV_INPUTSINK` Raw Input keyboard device on a
//!   hidden `HWND_MESSAGE` window and ONLY increments an atomic counter on key-down pulses.
//!   It NEVER reads virtual key codes, scan codes, or characters, and installs zero hooks.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

pub struct TypingPulseMonitor {
    pulses: Arc<AtomicU32>,
    enabled: Arc<AtomicBool>,
    #[cfg(windows)]
    hwnd_raw: isize,
}

impl TypingPulseMonitor {
    pub fn start(enabled: Arc<AtomicBool>) -> Self {
        let pulses = Arc::new(AtomicU32::new(0));
        #[cfg(windows)]
        let hwnd_raw = win::spawn_raw_input_thread(pulses.clone(), enabled.clone());
        Self {
            pulses,
            enabled,
            #[cfg(windows)]
            hwnd_raw,
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if !on {
            self.pulses.store(0, Ordering::Relaxed);
        }
    }

    pub fn take_pulses(&self) -> u32 {
        self.pulses.swap(0, Ordering::AcqRel)
    }

    pub fn stop(&self) {
        self.enabled.store(false, Ordering::Relaxed);
        #[cfg(windows)]
        win::stop_window(self.hwnd_raw);
    }
}

impl Drop for TypingPulseMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Returns milliseconds elapsed since the last OS mouse or keyboard input.
pub fn idle_duration_ms() -> u64 {
    #[cfg(windows)]
    {
        win::idle_duration_ms()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(windows)]
mod win {
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{mpsc, Arc};
    use std::thread;
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::Input::{
        GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
        RAWINPUTHEADER, RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowLongPtrW, PostMessageW, RegisterClassW, SetWindowLongPtrW, TranslateMessage,
        GWLP_USERDATA, HWND_MESSAGE, MSG, RI_KEY_BREAK, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT,
        WM_QUIT, WNDCLASSW,
    };

    struct WndCtx {
        pulses: Arc<AtomicU32>,
        enabled: Arc<AtomicBool>,
    }

    pub fn idle_duration_ms() -> u64 {
        unsafe {
            let mut lii = LASTINPUTINFO {
                cbSize: size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            if GetLastInputInfo(&mut lii).as_bool() {
                let now = GetTickCount();
                now.wrapping_sub(lii.dwTime) as u64
            } else {
                0
            }
        }
    }

    pub fn stop_window(hwnd_raw: isize) {
        if hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(hwnd_raw as _), WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_INPUT {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WndCtx;
            if !ptr.is_null() {
                let ctx = &*ptr;
                if ctx.enabled.load(Ordering::Relaxed) {
                    let mut raw: RAWINPUT = std::mem::zeroed();
                    let mut size = size_of::<RAWINPUT>() as u32;
                    let res = GetRawInputData(
                        HRAWINPUT(lparam.0 as _),
                        RID_INPUT,
                        Some((&mut raw as *mut RAWINPUT).cast()),
                        &mut size,
                        size_of::<RAWINPUTHEADER>() as u32,
                    );
                    if res != u32::MAX && raw.header.dwType == RIM_TYPEKEYBOARD.0 {
                        // Only count key-down pulses; never inspect VKey, MakeCode, or characters.
                        let flags = raw.data.keyboard.Flags;
                        if (flags & (RI_KEY_BREAK as u16)) == 0 {
                            ctx.pulses.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    pub fn spawn_raw_input_thread(pulses: Arc<AtomicU32>, enabled: Arc<AtomicBool>) -> isize {
        let (tx, rx) = mpsc::channel::<isize>();
        let _ = thread::Builder::new()
            .name("ledge-input-pulse".into())
            .spawn(move || unsafe {
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                let class_name = w!("LedgeRawInputPulseClass");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: hinst.into(),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);

                let Ok(hwnd) = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    class_name,
                    w!("LedgeInputPulse"),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    hinst,
                    None,
                ) else {
                    let _ = tx.send(0);
                    return;
                };

                let ctx = Box::new(WndCtx { pulses, enabled });
                let ctx_ptr = Box::into_raw(ctx);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);

                let rid = RAWINPUTDEVICE {
                    usUsagePage: 0x01, // Generic Desktop Controls
                    usUsage: 0x06,     // Keyboard
                    dwFlags: RIDEV_INPUTSINK,
                    hwndTarget: hwnd,
                };
                let _ = RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32);
                let _ = tx.send(hwnd.0 as isize);

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = Box::from_raw(ctx_ptr);
                let _ = DestroyWindow(hwnd);
            });

        rx.recv().unwrap_or(0)
    }
}
