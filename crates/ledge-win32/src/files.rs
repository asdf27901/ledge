use anyhow::{anyhow, Result};
use std::path::Path;

/// Copies real file paths to the Windows clipboard as standard CF_HDROP,
/// so Ctrl+V in WeChat / Feishu / Explorer / Chrome pastes real files.
pub fn copy_files_to_clipboard(paths: &[String]) -> Result<usize> {
    let valid: Vec<&str> = paths
        .iter()
        .map(|s| s.as_str())
        .filter(|p| Path::new(p).exists())
        .collect();
    if valid.is_empty() {
        return Err(anyhow!("所选文件均已不存在或被移动"));
    }

    #[cfg(windows)]
    unsafe {
        use std::mem::size_of;
        use std::thread;
        use std::time::Duration;
        use windows::Win32::Foundation::{GlobalFree, HWND, POINT};
        use windows::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
            SetClipboardData,
        };
        use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
        use windows::Win32::System::Ole::CF_HDROP;
        use windows::Win32::UI::Shell::DROPFILES;
        use windows::core::w;

        let mut wide_list: Vec<u16> = Vec::new();
        for p in &valid {
            wide_list.extend(p.encode_utf16());
            wide_list.push(0);
        }
        wide_list.push(0); // double-null terminated

        let header_size = size_of::<DROPFILES>();
        let total_bytes = header_size + wide_list.len() * 2;

        let mut opened = false;
        for attempt in 0..8 {
            if OpenClipboard(HWND::default()).is_ok() {
                opened = true;
                break;
            }
            thread::sleep(Duration::from_millis(25 * (attempt + 1)));
        }
        if !opened {
            return Err(anyhow!("无法打开系统粘贴板"));
        }

        let res = (|| -> Result<()> {
            let _ = EmptyClipboard();

            // Mark self-write so clipboard listener doesn't re-ingest
            let marker_fmt = RegisterClipboardFormatW(w!("Ledge.ClipboardOwner.v1"));
            if marker_fmt != 0 {
                if let Ok(m_hg) = GlobalAlloc(GMEM_MOVEABLE, 2) {
                    let mp = GlobalLock(m_hg);
                    if !mp.is_null() {
                        *(mp as *mut u8) = b'1';
                        let _ = GlobalUnlock(m_hg);
                        let _ = SetClipboardData(marker_fmt, windows::Win32::Foundation::HANDLE(m_hg.0));
                    } else {
                        let _ = GlobalFree(m_hg);
                    }
                }
            }

            let hg = GlobalAlloc(GMEM_MOVEABLE, total_bytes)
                .map_err(|e| anyhow!("GlobalAlloc failed: {}", e))?;
            let ptr = GlobalLock(hg);
            if ptr.is_null() {
                let _ = GlobalFree(hg);
                return Err(anyhow!("GlobalLock failed"));
            }

            let df = DROPFILES {
                pFiles: header_size as u32,
                pt: POINT { x: 0, y: 0 },
                fNC: false.into(),
                fWide: true.into(),
            };
            std::ptr::write(ptr as *mut DROPFILES, df);
            let dst_u16 = (ptr as *mut u8).add(header_size) as *mut u16;
            std::ptr::copy_nonoverlapping(wide_list.as_ptr(), dst_u16, wide_list.len());
            let _ = GlobalUnlock(hg);

            if SetClipboardData(CF_HDROP.0 as u32, windows::Win32::Foundation::HANDLE(hg.0)).is_err() {
                let _ = GlobalFree(hg);
                return Err(anyhow!("写入 CF_HDROP 失败"));
            }
            Ok(())
        })();

        let _ = CloseClipboard();
        res?;
    }

    Ok(valid.len())
}

/// Opens a folder, file, or URL via Windows ShellExecuteW, or launches a PowerShell command.
pub fn run_quick_command(kind: &str, command: &str) -> Result<()> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("命令不能为空"));
    }

    #[cfg(windows)]
    {
        use std::process::Command;
        use windows::core::{w, PCWSTR};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        match kind {
            "open" => {
                let target_w: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    let h = ShellExecuteW(
                        HWND::default(),
                        w!("open"),
                        PCWSTR(target_w.as_ptr()),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    );
                    if (h.0 as isize) <= 32 {
                        return Err(anyhow!("无法打开目标：{}", trimmed));
                    }
                }
            }
            "shell" => {
                Command::new("powershell.exe")
                    .args(["-NoProfile", "-NoExit", "-Command", trimmed])
                    .spawn()
                    .map_err(|e| anyhow!("启动终端失败: {}", e))?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Opens a file with its default Windows application.
pub fn open_file_default(path: &str) -> Result<()> {
    if !Path::new(path).exists() {
        return Err(anyhow!("文件不存在或已被移动"));
    }
    run_quick_command("open", path)
}

/// Reveals and selects a file in Windows File Explorer (`explorer /select,"<path>"`).
pub fn reveal_file_in_explorer(path: &str) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        if !Path::new(path).exists() {
            return Err(anyhow!("文件不存在或已被移动"));
        }
        let arg = format!("/select,\"{}\"", path);
        Command::new("explorer.exe")
            .raw_arg(arg)
            .spawn()
            .map_err(|e| anyhow!("无法打开文件目录: {}", e))?;
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartFileDragOutcome {
    /// Native Windows OLE file drop succeeded onto an external app (WeChat, Feishu, Chrome, Explorer, VS Code...).
    DroppedExternal,
    /// User released the file over empty desktop wallpaper (or non-drop area outside Ledge) -> pin as desktop File Sticky!
    PinToDesktop(i32, i32),
    /// Cancelled via Esc or dropped back onto Ledge.
    Cancelled,
}

/// Runs a native Windows OLE `DoDragDrop` for a single file (Scheme C Smart Two-in-One):
/// - Dropping onto WeChat / Feishu / Chrome / Explorer folder / VS Code transfers the real file natively.
/// - Dropping onto empty Desktop wallpaper intercepts before Explorer duplicates the file onto `Desktop\`,
///   and returns `PinToDesktop(x, y)` so Ledge spawns a Floating File Sticky right at the cursor!
pub fn start_smart_file_drag(path: &str, allow_pin_on_desktop: bool) -> SmartFileDragOutcome {
    if !Path::new(path).exists() {
        return SmartFileDragOutcome::Cancelled;
    }

    #[cfg(windows)]
    {
        use std::cell::Cell;
        use windows::core::{implement, HRESULT, PCWSTR};
        use windows::Win32::Foundation::{
            BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, POINT,
            S_OK,
        };
        use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
        use windows::Win32::System::Ole::{
            DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, DROPEFFECT, DROPEFFECT_COPY,
            DROPEFFECT_LINK, DROPEFFECT_NONE,
        };
        use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
        use windows::Win32::UI::Shell::Common::ITEMIDLIST;
        use windows::Win32::UI::Shell::{IShellFolder, SHBindToParent, SHParseDisplayName};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetClassNameW, GetCursorPos, GetWindowThreadProcessId, WindowFromPoint,
            GA_ROOT,
        };

        unsafe fn class_name_of(hwnd: HWND) -> String {
            if hwnd.is_invalid() {
                return String::new();
            }
            let mut buf = [0u16; 128];
            let len = GetClassNameW(hwnd, &mut buf) as usize;
            String::from_utf16_lossy(&buf[..len])
        }

        unsafe fn is_desktop_point(pt: POINT) -> bool {
            let hwnd = WindowFromPoint(pt);
            if hwnd.is_invalid() {
                return true;
            }
            let cls = class_name_of(hwnd);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "SHELLDLL_DefView" | "FolderView"
            ) {
                return true;
            }
            let root = GetAncestor(hwnd, GA_ROOT);
            let rcls = class_name_of(root);
            matches!(rcls.as_str(), "Progman" | "WorkerW")
        }

        unsafe fn is_own_window_point(pt: POINT, own_pid: u32) -> bool {
            let hwnd = WindowFromPoint(pt);
            if hwnd.is_invalid() {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            pid == own_pid
        }

        #[implement(IDropSource)]
        struct SmartDropSource {
            own_pid: u32,
            allow_pin: bool,
            dropped_on_desktop: Cell<Option<(i32, i32)>>,
            dropped_on_self: Cell<bool>,
            cancelled_esc: Cell<bool>,
        }

        impl IDropSource_Impl for SmartDropSource_Impl {
            fn QueryContinueDrag(
                &self,
                fescapepressed: BOOL,
                grfkeystate: MODIFIERKEYS_FLAGS,
            ) -> HRESULT {
                if fescapepressed.as_bool() {
                    self.cancelled_esc.set(true);
                    return DRAGDROP_S_CANCEL;
                }
                // MK_LBUTTON = 0x0001; when released, decide whether to deliver to external app or pin to desktop
                if (grfkeystate.0 & 0x0001) == 0 {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                        if is_own_window_point(pt, self.own_pid) {
                            self.dropped_on_self.set(true);
                            return DRAGDROP_S_CANCEL;
                        }
                        if is_desktop_point(pt) {
                            if self.allow_pin {
                                self.dropped_on_desktop.set(Some((pt.x, pt.y)));
                            }
                            return DRAGDROP_S_CANCEL;
                        }
                    }
                    return DRAGDROP_S_DROP;
                }
                S_OK
            }

            fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
                DRAGDROP_S_USEDEFAULTCURSORS
            }
        }

        unsafe {
            let _ = OleInitialize(None);
            let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_err()
                || pidl.is_null()
            {
                return SmartFileDragOutcome::Cancelled;
            }

            let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            let folder_res: windows::core::Result<IShellFolder> =
                SHBindToParent(pidl, Some(&mut child_pidl));
            let data_obj = match folder_res {
                Ok(folder) if !child_pidl.is_null() => {
                    let items = [child_pidl as *const ITEMIDLIST];
                    folder
                        .GetUIObjectOf::<_, IDataObject>(HWND::default(), &items, None)
                        .ok()
                }
                _ => None,
            };
            CoTaskMemFree(Some(pidl as *const core::ffi::c_void));

            let Some(data_obj) = data_obj else {
                return SmartFileDragOutcome::Cancelled;
            };

            let own_pid = std::process::id();
            let source_obj = SmartDropSource {
                own_pid,
                allow_pin: allow_pin_on_desktop,
                dropped_on_desktop: Cell::new(None),
                dropped_on_self: Cell::new(false),
                cancelled_esc: Cell::new(false),
            };
            let source_com: IDropSource = source_obj.into();
            let mut effect = DROPEFFECT_NONE;
            let hr = DoDragDrop(
                &data_obj,
                &source_com,
                DROPEFFECT_COPY | DROPEFFECT_LINK,
                &mut effect,
            );

            // Inspect outcome via the concrete impl pointer through windows-core AsImpl
            let impl_ref: &SmartDropSource = windows::core::AsImpl::as_impl(&source_com);
            if impl_ref.cancelled_esc.get() || impl_ref.dropped_on_self.get() {
                return SmartFileDragOutcome::Cancelled;
            }
            if let Some((x, y)) = impl_ref.dropped_on_desktop.get() {
                return SmartFileDragOutcome::PinToDesktop(x, y);
            }
            if hr == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE {
                return SmartFileDragOutcome::DroppedExternal;
            }
            if allow_pin_on_desktop && hr == DRAGDROP_S_DROP && effect == DROPEFFECT_NONE {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() && !is_own_window_point(pt, own_pid) {
                    return SmartFileDragOutcome::PinToDesktop(pt.x, pt.y);
                }
            }
            SmartFileDragOutcome::Cancelled
        }
    }

    #[cfg(not(windows))]
    {
        let _ = allow_pin_on_desktop;
        SmartFileDragOutcome::Cancelled
    }
}
