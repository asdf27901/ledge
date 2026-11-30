use anyhow::{anyhow, Result};
use std::sync::Mutex;

#[derive(Debug, Clone, Default)]
pub struct TargetWindow {
    pub hwnd: isize,
    pub pid: u32,
    pub app_name: String,
}

pub struct PasteTracker {
    own_pid: u32,
    last: Mutex<Option<TargetWindow>>,
}

impl PasteTracker {
    pub fn new() -> Self {
        Self {
            own_pid: std::process::id(),
            last: Mutex::new(None),
        }
    }

    pub fn observe(&self) {
        #[cfg(windows)]
        unsafe {
            use crate::clipboard::process_name_by_pid;
            use windows::Win32::UI::WindowsAndMessaging::{
                GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsWindow,
            };

            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
                return;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == self.own_pid {
                return;
            }
            let mut cls_buf = [0u16; 128];
            let len = GetClassNameW(hwnd, &mut cls_buf) as usize;
            let cls = String::from_utf16_lossy(&cls_buf[..len]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "#32768"
            ) {
                return;
            }
            let app_name = process_name_by_pid(pid).unwrap_or_else(|| "目标应用".to_string());
            if let Ok(mut guard) = self.last.lock() {
                *guard = Some(TargetWindow {
                    hwnd: hwnd.0 as isize,
                    pid,
                    app_name,
                });
            }
        }
    }

    pub fn current_target_name(&self) -> Option<String> {
        self.last
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|t| t.app_name.clone()))
    }

    /// Restores focus to the last non-Ledge target window and sends Ctrl+V.
    pub fn paste_into_last_target(&self) -> Result<String> {
        #[cfg(windows)]
        unsafe {
            use std::mem::size_of;
            use std::thread;
            use std::time::Duration;
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
                KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
                VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
            };
            use windows::Win32::UI::WindowsAndMessaging::{
                GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
                SetForegroundWindow,
            };

            // Refresh active non-Ledge window immediately so global hotkeys always paste into the live focus target
            self.observe();

            let target = self
                .last
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .ok_or_else(|| anyhow!("已复制，请先点击目标输入框"))?;

            let hwnd = HWND(target.hwnd as _);
            if !IsWindow(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return Err(anyhow!("已复制，目标窗口不可用"));
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != target.pid {
                return Err(anyhow!("已复制，目标窗口已关闭"));
            }

            if GetForegroundWindow() != hwnd {
                let _ = SetForegroundWindow(hwnd);
                thread::sleep(Duration::from_millis(65));
            }

            let is_down = |vk: VIRTUAL_KEY| (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0;

            // Wait briefly for user to release hotkey modifiers (Alt/Ctrl/Shift/Win)
            let mods = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
            for _ in 0..18 {
                if !mods.iter().any(|&vk| is_down(vk)) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }

            let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: if up {
                            KEYEVENTF_KEYUP
                        } else {
                            Default::default()
                        },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };

            // If user kept Alt/Shift/Win pressed while tapping the queue hotkey, release them before Ctrl+V
            let mut inputs: Vec<INPUT> = Vec::with_capacity(12);
            for vk in [VK_MENU, VK_LMENU, VK_RMENU, VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN]
            {
                if is_down(vk) {
                    inputs.push(key(vk, true));
                }
            }
            inputs.push(key(VK_CONTROL, false));
            inputs.push(key(VK_V, false));
            inputs.push(key(VK_V, true));
            inputs.push(key(VK_CONTROL, true));
            let sent = SendInput(&inputs, size_of::<INPUT>() as i32);
            if sent == inputs.len() as u32 {
                Ok(format!("已粘贴到 {}", target.app_name))
            } else {
                Err(anyhow!("已复制，目标窗口权限限制了自动粘贴，请手动 Ctrl+V"))
            }
        }
        #[cfg(not(windows))]
        {
            Ok("已复制".to_string())
        }
    }
}

/// Sends a clean Ctrl+C to the currently focused foreground window and waits briefly
/// for the OS clipboard sequence number to advance. Returns `Ok(true)` if the clipboard updated.
pub fn copy_from_foreground() -> Result<bool> {
    #[cfg(windows)]
    unsafe {
        use std::mem::size_of;
        use std::thread;
        use std::time::Duration;
        use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
            KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_C, VK_CONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
            VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
        };

        let seq_before = GetClipboardSequenceNumber();
        let is_down = |vk: VIRTUAL_KEY| (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0;

        // Wait briefly for user to release Alt/Ctrl/Shift/Win from the enqueue hotkey
        let mods = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
        for _ in 0..16 {
            if !mods.iter().any(|&vk| is_down(vk)) {
                break;
            }
            thread::sleep(Duration::from_millis(18));
        }

        let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        // Release any still-held non-Ctrl modifiers so Ctrl+C lands cleanly even during rapid tapping
        let mut inputs: Vec<INPUT> = Vec::with_capacity(12);
        for vk in [VK_MENU, VK_LMENU, VK_RMENU, VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN] {
            if is_down(vk) {
                inputs.push(key(vk, true));
            }
        }
        inputs.push(key(VK_CONTROL, false));
        inputs.push(key(VK_C, false));
        inputs.push(key(VK_C, true));
        inputs.push(key(VK_CONTROL, true));
        let sent = SendInput(&inputs, size_of::<INPUT>() as i32);
        if sent != inputs.len() as u32 {
            return Err(anyhow!("目标窗口限制了快捷复制"));
        }

        for _ in 0..18 {
            thread::sleep(Duration::from_millis(16));
            if GetClipboardSequenceNumber() != seq_before {
                return Ok(true);
            }
        }
        Ok(false)
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}
