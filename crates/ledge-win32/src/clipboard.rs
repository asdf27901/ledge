use anyhow::{anyhow, Result};
use ledge_core::{MAX_IMAGE_BYTES, MAX_IMAGE_PIXELS, MAX_TEXT_LENGTH};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum CapturedClip {
    Text {
        text: String,
        source_app: String,
    },
    Image {
        png_bytes: Vec<u8>,
        width: u32,
        height: u32,
        source_app: String,
    },
}

pub struct ClipboardListenerHandle {
    stop_flag: Arc<AtomicBool>,
    #[cfg(windows)]
    hwnd_raw: isize,
}

impl ClipboardListenerHandle {
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_QUIT};
            if self.hwnd_raw != 0 {
                let _ = PostMessageW(HWND(self.hwnd_raw as _), WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use image::ImageFormat;
    use std::ffi::OsString;
    use std::io::Cursor;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::OnceLock;
    use std::thread;
    use std::time::Duration;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, GlobalFree, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::BITMAPINFOHEADER;
    use windows::Win32::System::DataExchange::{
        AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
        RemoveClipboardFormatListener, SetClipboardData,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
        GetMessageW, GetWindowThreadProcessId, RegisterClassW, TranslateMessage, HWND_MESSAGE,
        MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLIPBOARDUPDATE, WNDCLASSW,
    };

    const SELF_MARKER: &str = "Ledge.ClipboardOwner.v1";

    fn fmt_id(name: &str) -> u32 {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) }
    }

    fn self_marker_fmt() -> u32 {
        static FMT: OnceLock<u32> = OnceLock::new();
        *FMT.get_or_init(|| fmt_id(SELF_MARKER))
    }

    fn png_fmt() -> u32 {
        static FMT: OnceLock<u32> = OnceLock::new();
        *FMT.get_or_init(|| fmt_id("PNG"))
    }

    fn open_clipboard_retry() -> bool {
        for attempt in 0..8 {
            if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
                return true;
            }
            thread::sleep(Duration::from_millis(25 * (attempt + 1)));
        }
        false
    }

    pub fn foreground_app_name() -> String {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return "桌面".to_string();
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return "桌面".to_string();
            }
            process_name_by_pid(pid).unwrap_or_else(|| "应用".to_string())
        }
    }

    pub fn process_name_by_pid(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; 512];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !ok || size == 0 {
                return None;
            }
            let path = OsString::from_wide(&buf[..size as usize]);
            std::path::Path::new(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
        }
    }

    fn is_excluded_open_clipboard() -> bool {
        unsafe {
            if IsClipboardFormatAvailable(self_marker_fmt()).is_ok() {
                return true;
            }
            let exclude_a = fmt_id("ExcludeClipboardContentFromMonitorProcessing");
            let exclude_b = fmt_id("Clipboard Viewer Ignore");
            if (exclude_a != 0 && IsClipboardFormatAvailable(exclude_a).is_ok())
                || (exclude_b != 0 && IsClipboardFormatAvailable(exclude_b).is_ok())
            {
                return true;
            }
            let can_hist = fmt_id("CanIncludeInClipboardHistory");
            if can_hist != 0 && IsClipboardFormatAvailable(can_hist).is_ok() {
                if let Ok(h) = GetClipboardData(can_hist) {
                    let hg = HGLOBAL(h.0);
                    let size = GlobalSize(hg);
                    let ptr = GlobalLock(hg);
                    let mut disallowed = false;
                    if !ptr.is_null() && size >= 4 {
                        let val = *(ptr as *const u32);
                        disallowed = val == 0;
                    }
                    if !ptr.is_null() {
                        let _ = GlobalUnlock(hg);
                    }
                    if disallowed {
                        return true;
                    }
                }
            }
            false
        }
    }

    unsafe fn read_global_bytes(fmt: u32, max_len: usize) -> Option<Vec<u8>> {
        let h = GetClipboardData(fmt).ok()?;
        let hg = HGLOBAL(h.0);
        let size = GlobalSize(hg);
        if size == 0 || size > max_len {
            return None;
        }
        let ptr = GlobalLock(hg);
        if ptr.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr as *const u8, size);
        let out = slice.to_vec();
        let _ = GlobalUnlock(hg);
        Some(out)
    }

    fn dib_to_png(dib: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
        if dib.len() < std::mem::size_of::<BITMAPINFOHEADER>() {
            return None;
        }
        let hdr = unsafe { &*(dib.as_ptr() as *const BITMAPINFOHEADER) };
        let header_size = hdr.biSize as usize;
        if header_size < 40 || header_size > dib.len() {
            return None;
        }
        let color_table_bytes = if hdr.biBitCount <= 8 {
            let colors = if hdr.biClrUsed > 0 {
                hdr.biClrUsed as usize
            } else {
                1usize << hdr.biBitCount
            };
            colors * 4
        } else if hdr.biCompression == 3 {
            // BI_BITFIELDS
            12
        } else {
            0
        };
        let pixel_offset = 14 + header_size + color_table_bytes;
        let file_size = 14 + dib.len();
        let mut bmp = Vec::with_capacity(file_size);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(pixel_offset as u32).to_le_bytes());
        bmp.extend_from_slice(dib);

        let img = image::load_from_memory_with_format(&bmp, ImageFormat::Bmp).ok()?;
        let w = img.width();
        let h = img.height();
        if (w as u64) * (h as u64) > MAX_IMAGE_PIXELS {
            return None;
        }
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).ok()?;
        let bytes = png.into_inner();
        if bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
        Some((bytes, w, h))
    }

    pub fn read_current_clipboard() -> Option<CapturedClip> {
        let source_app = foreground_app_name();
        if !open_clipboard_retry() {
            return None;
        }
        let result = unsafe {
            if is_excluded_open_clipboard() {
                None
            } else if IsClipboardFormatAvailable(png_fmt()).is_ok() {
                read_global_bytes(png_fmt(), MAX_IMAGE_BYTES).and_then(|bytes| {
                    let img = image::load_from_memory(&bytes).ok()?;
                    let w = img.width();
                    let h = img.height();
                    if (w as u64) * (h as u64) > MAX_IMAGE_PIXELS {
                        return None;
                    }
                    Some(CapturedClip::Image {
                        png_bytes: bytes,
                        width: w,
                        height: h,
                        source_app: source_app.clone(),
                    })
                })
            } else if IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok() {
                read_global_bytes(CF_DIB.0 as u32, MAX_IMAGE_BYTES).and_then(|dib| {
                    let (png_bytes, width, height) = dib_to_png(&dib)?;
                    Some(CapturedClip::Image {
                        png_bytes,
                        width,
                        height,
                        source_app: source_app.clone(),
                    })
                })
            } else if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok() {
                read_global_bytes(CF_UNICODETEXT.0 as u32, MAX_TEXT_LENGTH * 2 + 4).and_then(
                    |raw| {
                        let u16s: Vec<u16> = raw
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .take_while(|&v| v != 0)
                            .collect();
                        let text = String::from_utf16_lossy(&u16s);
                        if text.is_empty() || text.chars().count() > MAX_TEXT_LENGTH {
                            None
                        } else {
                            Some(CapturedClip::Text { text, source_app })
                        }
                    },
                )
            } else {
                None
            }
        };
        let _ = unsafe { CloseClipboard() };
        result
    }

    unsafe fn set_global_format(fmt: u32, bytes: &[u8]) -> Result<()> {
        let hg = GlobalAlloc(GMEM_MOVEABLE, bytes.len())
            .map_err(|e| anyhow!("GlobalAlloc failed: {}", e))?;
        let ptr = GlobalLock(hg);
        if ptr.is_null() {
            let _ = GlobalFree(hg);
            return Err(anyhow!("GlobalLock failed"));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        let _ = GlobalUnlock(hg);
        if SetClipboardData(fmt, windows::Win32::Foundation::HANDLE(hg.0)).is_err() {
            let _ = GlobalFree(hg);
            return Err(anyhow!("SetClipboardData failed"));
        }
        Ok(())
    }

    /// Explicitly reads plain UTF-16 text from the live Windows clipboard (supports up to 32M chars
    /// for huge Postman JSON payloads, ignoring Ledge self-markers).
    pub fn read_text_clipboard(max_chars: usize) -> Result<String> {
        if !open_clipboard_retry() {
            return Err(anyhow!("无法打开系统剪贴板"));
        }
        let result = unsafe {
            if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_err() {
                Err(anyhow!("剪贴板当前没有文本内容"))
            } else {
                match read_global_bytes(CF_UNICODETEXT.0 as u32, max_chars.saturating_mul(2) + 4) {
                    Some(raw) => {
                        let u16s: Vec<u16> = raw
                            .chunks_exact(2)
                            .map(|c| u16::from_le_bytes([c[0], c[1]]))
                            .take_while(|&v| v != 0)
                            .collect();
                        Ok(String::from_utf16_lossy(&u16s))
                    }
                    None => Err(anyhow!("剪贴板文本为空或超过上限")),
                }
            }
        };
        let _ = unsafe { CloseClipboard() };
        result
    }

    pub fn write_text_clipboard(text: &str) -> Result<()> {
        if !open_clipboard_retry() {
            return Err(anyhow!("无法打开系统剪贴板"));
        }
        let res = unsafe {
            let _ = EmptyClipboard();
            let _ = set_global_format(self_marker_fmt(), b"1");
            let mut wide: Vec<u8> = Vec::with_capacity((text.len() + 1) * 2);
            for u in text.encode_utf16().chain(std::iter::once(0u16)) {
                wide.extend_from_slice(&u.to_le_bytes());
            }
            set_global_format(CF_UNICODETEXT.0 as u32, &wide)
        };
        let _ = unsafe { CloseClipboard() };
        res
    }

    pub fn write_image_clipboard(png_bytes: &[u8]) -> Result<()> {
        // Prepare CF_DIB fallback for legacy Windows apps alongside PNG (which preserves transparency)
        let img = image::load_from_memory(png_bytes)
            .map_err(|e| anyhow!("无法解码图片: {}", e))?;
        let rgb = img.to_rgb8();
        let mut bmp_buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut bmp_buf, ImageFormat::Bmp)
            .map_err(|e| anyhow!("生成 DIB 失败: {}", e))?;
        let bmp_bytes = bmp_buf.into_inner();
        let dib_bytes = if bmp_bytes.len() > 14 {
            &bmp_bytes[14..]
        } else {
            &[]
        };

        if !open_clipboard_retry() {
            return Err(anyhow!("无法打开系统剪贴板"));
        }
        let res = unsafe {
            let _ = EmptyClipboard();
            let _ = set_global_format(self_marker_fmt(), b"1");
            set_global_format(png_fmt(), png_bytes)?;
            if !dib_bytes.is_empty() {
                let _ = set_global_format(CF_DIB.0 as u32, dib_bytes);
            }
            Ok(())
        };
        let _ = unsafe { CloseClipboard() };
        res
    }

    struct CallbackBox {
        cb: Box<dyn Fn(CapturedClip) + Send + Sync + 'static>,
    }

    static LISTENER_CB: std::sync::Mutex<Option<CallbackBox>> = std::sync::Mutex::new(None);

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_CLIPBOARDUPDATE {
            if let Some(clip) = read_current_clipboard() {
                if let Ok(guard) = LISTENER_CB.lock() {
                    if let Some(holder) = guard.as_ref() {
                        (holder.cb)(clip);
                    }
                }
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    pub fn start_listener<F>(on_capture: F) -> Result<ClipboardListenerHandle>
    where
        F: Fn(CapturedClip) + Send + Sync + 'static,
    {
        {
            let mut guard = LISTENER_CB.lock().map_err(|_| anyhow!("lock poisoned"))?;
            *guard = Some(CallbackBox {
                cb: Box::new(on_capture),
            });
        }

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_clone = stop_flag.clone();
        let (tx, rx) = std::sync::mpsc::channel::<Result<isize>>();

        thread::Builder::new()
            .name("ledge-clipboard-listener".into())
            .spawn(move || unsafe {
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                let class_name = w!("LedgeClipboardMsgWindow");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: hinst.into(),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                RegisterClassW(&wc);

                let hwnd = match CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class_name,
                    w!("LedgeClipboardListener"),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    hinst,
                    None,
                ) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = tx.send(Err(anyhow!("CreateWindowExW failed: {}", e)));
                        return;
                    }
                };

                if let Err(e) = AddClipboardFormatListener(hwnd) {
                    let _ = DestroyWindow(hwnd);
                    let _ = tx.send(Err(anyhow!("AddClipboardFormatListener failed: {}", e)));
                    return;
                }

                let _ = tx.send(Ok(hwnd.0 as isize));

                let mut msg = MSG::default();
                while !stop_clone.load(Ordering::SeqCst)
                    && GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool()
                {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                let _ = RemoveClipboardFormatListener(hwnd);
                let _ = DestroyWindow(hwnd);
            })?;

        let hwnd_raw = rx
            .recv()
            .map_err(|_| anyhow!("clipboard listener thread failed"))??;
        Ok(ClipboardListenerHandle {
            stop_flag,
            hwnd_raw,
        })
    }
}

#[cfg(windows)]
pub use win::{
    foreground_app_name, process_name_by_pid, read_current_clipboard, read_text_clipboard,
    start_listener, write_image_clipboard, write_text_clipboard,
};

#[cfg(not(windows))]
pub fn read_text_clipboard(_max_chars: usize) -> Result<String> {
    Err(anyhow!("unsupported platform"))
}

#[cfg(not(windows))]
pub fn start_listener<F>(_on_capture: F) -> Result<ClipboardListenerHandle>
where
    F: Fn(CapturedClip) + Send + Sync + 'static,
{
    Ok(ClipboardListenerHandle {
        stop_flag: Arc::new(AtomicBool::new(false)),
    })
}

#[cfg(not(windows))]
pub fn write_text_clipboard(_text: &str) -> Result<()> {
    Ok(())
}

#[cfg(not(windows))]
pub fn write_image_clipboard(_png_bytes: &[u8]) -> Result<()> {
    Ok(())
}
