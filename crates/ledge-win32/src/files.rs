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
            return Err(anyhow!("无法打开系统剪贴板"));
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
