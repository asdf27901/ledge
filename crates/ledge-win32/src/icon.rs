use ledge_core::MsgAppKind;

#[derive(Debug, Clone)]
pub struct ExtractedIcon {
    pub width: u32,
    pub height: u32,
    /// Straight (un-premultiplied) RGBA8 pixel buffer, row-major top-to-bottom.
    pub rgba: Vec<u8>,
}

#[cfg(windows)]
pub fn extract_installed_app_icon(app: MsgAppKind, desired_size: u32) -> Option<ExtractedIcon> {
    let hints = app.default_process_hints();
    extract_app_icon_for_source(app.as_str(), &hints, desired_size)
}

#[cfg(not(windows))]
pub fn extract_installed_app_icon(_app: MsgAppKind, _desired_size: u32) -> Option<ExtractedIcon> {
    None
}

/// Extracts a crisp RGBA icon for ANY watched app source (`feishu`, `wechat`, `qq`, `dingtalk`,
/// `wecom`, `teams`, `slack`, `discord`, or arbitrary custom `.exe`) by inspecting live running
/// processes first, then common installation paths, Registry `App Paths`, and Start Menu shortcuts.
#[cfg(windows)]
pub fn extract_app_icon_for_source(
    app_id: &str,
    process_hints: &[String],
    desired_size: u32,
) -> Option<ExtractedIcon> {
    let size = desired_size.clamp(16, 128);
    let exe_paths = candidate_exe_paths_for_source(app_id, process_hints);
    for path in &exe_paths {
        if path.exists() {
            if let Some(icon) = extract_icon_from_path(path, size) {
                return Some(icon);
            }
        }
    }
    for lnk in candidate_shortcut_paths_for_source(app_id, process_hints) {
        if lnk.exists() {
            if let Some(icon) = extract_icon_via_shell(&lnk) {
                return Some(icon);
            }
        }
    }
    None
}

#[cfg(not(windows))]
pub fn extract_app_icon_for_source(
    _app_id: &str,
    _process_hints: &[String],
    _desired_size: u32,
) -> Option<ExtractedIcon> {
    None
}

/// Extracts the native Windows Shell icon for any file or folder path (used on Floating File Sticky cards).
#[cfg(windows)]
pub fn extract_file_shell_icon(path: &str) -> Option<ExtractedIcon> {
    let p = std::path::Path::new(path);
    if !p.exists() {
        return None;
    }
    if p.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("ico"))
        .unwrap_or(false)
    {
        if let Some(ic) = extract_icon_from_path(p, 48) {
            return Some(ic);
        }
    }
    extract_icon_via_shell(p)
}

#[cfg(not(windows))]
pub fn extract_file_shell_icon(_path: &str) -> Option<ExtractedIcon> {
    None
}

#[cfg(windows)]
fn query_app_paths_registry(exe_name: &str) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ,
    };

    let sub: Vec<u16> = format!(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{}",
        exe_name
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();

    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        unsafe {
            let mut hkey = HKEY::default();
            if RegOpenKeyExW(root, PCWSTR(sub.as_ptr()), 0, KEY_READ, &mut hkey).is_ok() {
                let mut buf = [0u16; 520];
                let mut byte_len = (buf.len() * 2) as u32;
                let ok = RegQueryValueExW(
                    hkey,
                    PCWSTR::null(),
                    None,
                    None,
                    Some(buf.as_mut_ptr() as *mut u8),
                    Some(&mut byte_len),
                )
                .is_ok();
                let _ = RegCloseKey(hkey);
                if ok && byte_len >= 4 {
                    let chars = (byte_len as usize / 2).min(buf.len());
                    let s = String::from_utf16_lossy(&buf[..chars])
                        .trim_end_matches('\0')
                        .trim()
                        .trim_matches('"')
                        .to_string();
                    if !s.is_empty() {
                        let p = PathBuf::from(s);
                        if p.exists() {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn candidate_exe_paths_for_source(app_id: &str, process_hints: &[String]) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;

    let mut out = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };

    // 1. Live running processes matching ANY process hint
    let norm_hints: Vec<String> = process_hints
        .iter()
        .map(|h| {
            let s = h
                .trim()
                .trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_ascii_lowercase();
            format!("{}.exe", s)
        })
        .filter(|h| h != ".exe")
        .collect();

    if !norm_hints.is_empty() {
        let running = collect_running_window_exe_paths();
        for name in &norm_hints {
            for p in &running {
                let fname = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if fname == *name {
                    push_unique(p.clone());
                }
            }
        }
        // Also check Windows Registry `App Paths` for each hint!
        for name in &norm_hints {
            if let Some(p) = query_app_paths_registry(name) {
                push_unique(p);
            }
        }
    }

    // 2. Common Windows installation locations for popular messaging apps
    let local_app = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let prog_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let prog_files_x86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);

    match app_id {
        "feishu" => {
            if let Some(la) = &local_app {
                push_unique(la.join("Feishu").join("app").join("Feishu.exe"));
                push_unique(la.join("Feishu").join("Feishu.exe"));
                push_unique(la.join("Lark").join("app").join("Lark.exe"));
                push_unique(la.join("Lark").join("Lark.exe"));
            }
            if let Some(pf) = &prog_files {
                push_unique(pf.join("Feishu").join("Feishu.exe"));
                push_unique(pf.join("Lark").join("Lark.exe"));
            }
            if let Some(pf86) = &prog_files_x86 {
                push_unique(pf86.join("Feishu").join("Feishu.exe"));
            }
        }
        "wechat" => {
            if let Some(pf) = &prog_files {
                push_unique(pf.join("Tencent").join("Weixin").join("Weixin.exe"));
                push_unique(pf.join("Tencent").join("WeChat").join("WeChat.exe"));
            }
            if let Some(pf86) = &prog_files_x86 {
                push_unique(pf86.join("Tencent").join("WeChat").join("WeChat.exe"));
                push_unique(pf86.join("Tencent").join("Weixin").join("Weixin.exe"));
            }
            push_unique(PathBuf::from(r"D:\Program Files\Tencent\Weixin\Weixin.exe"));
            push_unique(PathBuf::from(r"D:\Program Files\Tencent\WeChat\WeChat.exe"));
            push_unique(PathBuf::from(r"D:\Program Files (x86)\Tencent\WeChat\WeChat.exe"));
        }
        "qq" => {
            if let Some(pf) = &prog_files {
                push_unique(pf.join("Tencent").join("QQNT").join("QQ.exe"));
                push_unique(pf.join("Tencent").join("QQ").join("Bin").join("QQ.exe"));
            }
            if let Some(pf86) = &prog_files_x86 {
                push_unique(pf86.join("Tencent").join("QQNT").join("QQ.exe"));
                push_unique(pf86.join("Tencent").join("QQ").join("Bin").join("QQ.exe"));
            }
            push_unique(PathBuf::from(r"D:\Program Files\Tencent\QQNT\QQ.exe"));
            push_unique(PathBuf::from(r"D:\Program Files (x86)\Tencent\QQ\Bin\QQ.exe"));
        }
        "dingtalk" => {
            if let Some(pf86) = &prog_files_x86 {
                push_unique(pf86.join("DingDing").join("DingtalkLauncher.exe"));
            }
            if let Some(pf) = &prog_files {
                push_unique(pf.join("DingDing").join("DingtalkLauncher.exe"));
            }
            if let Some(la) = &local_app {
                push_unique(la.join("DingDing").join("DingtalkLauncher.exe"));
            }
            push_unique(PathBuf::from(r"D:\Program Files (x86)\DingDing\DingtalkLauncher.exe"));
        }
        "wecom" => {
            if let Some(pf86) = &prog_files_x86 {
                push_unique(pf86.join("WXWork").join("WXWork.exe"));
            }
            if let Some(pf) = &prog_files {
                push_unique(pf.join("WXWork").join("WXWork.exe"));
            }
            push_unique(PathBuf::from(r"D:\Program Files (x86)\WXWork\WXWork.exe"));
        }
        "slack" => {
            if let Some(la) = &local_app {
                push_unique(la.join("slack").join("slack.exe"));
            }
        }
        "discord" => {
            if let Some(la) = &local_app {
                let ddir = la.join("Discord");
                if let Ok(rd) = std::fs::read_dir(&ddir) {
                    let mut app_dirs: Vec<PathBuf> = rd
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| {
                            p.is_dir()
                                && p.file_name()
                                    .and_then(|n| n.to_str())
                                    .map(|n| n.starts_with("app-"))
                                    .unwrap_or(false)
                        })
                        .collect();
                    app_dirs.sort();
                    for dir in app_dirs.into_iter().rev() {
                        push_unique(dir.join("Discord.exe"));
                    }
                }
                push_unique(ddir.join("app.ico"));
            }
        }
        _ => {}
    }

    out
}

#[cfg(windows)]
fn candidate_shortcut_paths_for_source(
    app_id: &str,
    process_hints: &[String],
) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut out = Vec::new();
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let progdata = std::env::var_os("ProgramData").map(PathBuf::from);
    let roots: Vec<PathBuf> = [appdata, progdata]
        .into_iter()
        .flatten()
        .map(|b| b.join("Microsoft\\Windows\\Start Menu\\Programs"))
        .collect();

    let rels: &[&str] = match app_id {
        "feishu" => &["飞书.lnk", "飞书\\飞书.lnk", "Feishu.lnk", "Lark.lnk"],
        "wechat" => &["微信\\微信.lnk", "微信.lnk", "WeChat\\WeChat.lnk"],
        "qq" => &["腾讯软件\\QQ\\QQ.lnk", "QQ\\QQ.lnk", "QQ.lnk"],
        "dingtalk" => &["钉钉\\钉钉.lnk", "钉钉.lnk", "DingTalk\\DingTalk.lnk"],
        "wecom" => &["企业微信\\企业微信.lnk", "企业微信.lnk", "WXWork.lnk"],
        "teams" => &["Microsoft Teams.lnk", "Teams.lnk"],
        "slack" => &["Slack Technologies Inc\\Slack.lnk", "Slack.lnk"],
        "discord" => &["Discord Inc\\Discord.lnk", "Discord.lnk"],
        _ => &[],
    };
    for root in &roots {
        for r in rels {
            out.push(root.join(r));
        }
        for hint in process_hints {
            let h = hint.trim().trim_end_matches(".exe");
            if !h.is_empty() {
                out.push(root.join(format!("{}.lnk", h)));
            }
        }
    }
    out
}

#[cfg(windows)]
fn collect_running_window_exe_paths() -> Vec<std::path::PathBuf> {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};

    struct CollectCtx {
        seen_pids: HashSet<u32>,
        paths: Vec<PathBuf>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut CollectCtx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || !ctx.seen_pids.insert(pid) {
            return BOOL(1);
        }
        if let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(
                proc_h,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
                && len > 0
            {
                let path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                ctx.paths.push(path);
            }
            let _ = CloseHandle(proc_h);
        }
        BOOL(1)
    }

    let mut ctx = CollectCtx {
        seen_pids: HashSet::new(),
        paths: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut CollectCtx as isize));
    }
    ctx.paths
}

#[cfg(windows)]
fn to_wide_null(path: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(windows)]
fn extract_icon_from_path(path: &std::path::Path, size: u32) -> Option<ExtractedIcon> {
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, PrivateExtractIconsW};

    let wide = to_wide_null(path);
    if wide.len() <= 260 {
        let mut buf260 = [0u16; 260];
        buf260[..wide.len()].copy_from_slice(&wide);
        let mut icons = [HICON::default(); 1];
        let mut icon_id = 0u32;
        let count = unsafe {
            PrivateExtractIconsW(
                &buf260,
                0,
                size as i32,
                size as i32,
                Some(&mut icons),
                Some(&mut icon_id),
                0,
            )
        };
        if count > 0 && !icons[0].is_invalid() {
            let res = hicon_to_rgba(icons[0]);
            unsafe {
                let _ = DestroyIcon(icons[0]);
            }
            if res.is_some() {
                return res;
            }
        }
    }
    extract_icon_via_shell(path)
}

#[cfg(windows)]
fn extract_icon_via_shell(path: &std::path::Path) -> Option<ExtractedIcon> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let wide = to_wide_null(path);
    let mut shfi = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut shfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if ok == 0 || shfi.hIcon.is_invalid() {
        return None;
    }
    let res = hicon_to_rgba(shfi.hIcon);
    unsafe {
        let _ = DestroyIcon(shfi.hIcon);
    }
    res
}

#[cfg(windows)]
fn hicon_to_rgba(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<ExtractedIcon> {
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    unsafe {
        let mut info = ICONINFO::default();
        if GetIconInfo(hicon, &mut info).is_err() {
            return None;
        }

        let cleanup = || {
            if !info.hbmColor.is_invalid() {
                let _ = DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_invalid() {
                let _ = DeleteObject(info.hbmMask);
            }
        };

        if info.hbmColor.is_invalid() {
            cleanup();
            return None;
        }

        let mut bmp = BITMAP::default();
        if GetObjectW(
            info.hbmColor,
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut _ as *mut core::ffi::c_void),
        ) == 0
        {
            cleanup();
            return None;
        }

        let w = bmp.bmWidth.max(0) as u32;
        let h = bmp.bmHeight.max(0) as u32;
        if w == 0 || h == 0 || w > 512 || h > 512 {
            cleanup();
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let hdc = GetDC(None);
        let lines = GetDIBits(
            hdc,
            info.hbmColor,
            0,
            h,
            Some(bgra.as_mut_ptr() as *mut core::ffi::c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        let mut any_alpha = false;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        if lines > 0 {
            for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
                if src[3] != 0 {
                    any_alpha = true;
                }
            }

            // Legacy non-alpha icon fallback: derive alpha cleanly from hbmMask
            if !any_alpha && !info.hbmMask.is_invalid() {
                let mut mask_bgra = vec![0u8; (w * h * 4) as usize];
                let mask_lines = GetDIBits(
                    hdc,
                    info.hbmMask,
                    0,
                    h,
                    Some(mask_bgra.as_mut_ptr() as *mut core::ffi::c_void),
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
                if mask_lines > 0 {
                    for (m, dst) in mask_bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
                        let is_transparent = m[0] > 128 && m[1] > 128 && m[2] > 128;
                        dst[3] = if is_transparent { 0 } else { 255 };
                        if dst[3] != 0 {
                            any_alpha = true;
                        }
                    }
                }
            }
        }

        let _ = ReleaseDC(None, hdc);
        cleanup();

        if lines == 0 || !any_alpha {
            return None;
        }
        Some(ExtractedIcon {
            width: w,
            height: h,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_extraction_returns_valid_rgba_when_installed() {
        for app in [MsgAppKind::Feishu, MsgAppKind::WeChat] {
            if let Some(icon) = extract_installed_app_icon(app, 64) {
                eprintln!("Extracted {:?}: {}x{}", app, icon.width, icon.height);
                assert!(icon.width >= 16 && icon.height >= 16);
                assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
                assert!(icon.rgba.chunks_exact(4).any(|px| px[3] > 200));
            }
        }
    }
}
