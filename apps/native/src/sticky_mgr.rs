use crate::annotator::{
    canvas_to_norm, export_annotated_png, render_preview_image, AnnotTool, Annotation,
};
use crate::chibi_engine::{pixmap_to_slint_image, rgba_to_premul_pixmap, ChibiEvent, BUILTIN_PRESETS};
use crate::clipboard_ctrl::{cap_display_text, MAX_DISPLAY_CHARS};
use crate::island_ctrl::notify_island;
use crate::msg_ctrl::{accent_hex_to_slint_color, pin_message_to_sticky_at};
use crate::state::{
    bench_log, extract_hwnd, kind_label, resolved_is_dark, AppCore, AppMsg, StickyRuntime,
    TearOffPayload,
};
use crate::{IslandWindow, SettingsWindow, StickyNoteWindow, Theme};

use ledge_core::{AppSettings, ClipKind, DesktopStickyRecord, MsgAppKind};
use ledge_storage::LedgeDb;
use slint::{ComponentHandle, Image};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use uuid::Uuid;

pub(crate) fn stickies_file_path(data_dir: &PathBuf) -> PathBuf {
    data_dir.join("stickies.json")
}

pub(crate) fn save_stickies_to_disk(st: &AppCore) {
    let records: Vec<&DesktopStickyRecord> = st.stickies.iter().map(|s| &s.record).collect();
    if let Ok(json) = serde_json::to_string_pretty(&records) {
        let path = stickies_file_path(&st.data_dir);
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub(crate) fn load_stickies_from_disk(data_dir: &PathBuf) -> Vec<DesktopStickyRecord> {
    let path = stickies_file_path(data_dir);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<DesktopStickyRecord>>(&s).ok())
        .unwrap_or_default()
}

pub(crate) fn opacity_for_level(level: u8) -> f32 {
    match level % 3 {
        1 => 0.82,
        2 => 0.62,
        _ => 1.0,
    }
}

pub(crate) fn pick_guardian_key_for_index(s: &AppSettings, idx: usize) -> String {
    match s.sticky_guardian_char.as_str() {
        "sylphy" | "roxy" | "rudeus" | "eris" | "frieren" | "lanyangyang" => {
            return s.sticky_guardian_char.clone()
        }
        _ => {}
    }
    let mut keys: Vec<&'static str> = Vec::with_capacity(6);
    if s.characters.sylphy {
        keys.push("sylphy");
    }
    if s.characters.roxy {
        keys.push("roxy");
    }
    if s.characters.rudeus {
        keys.push("rudeus");
    }
    if s.characters.eris {
        keys.push("eris");
    }
    if s.characters.frieren {
        keys.push("frieren");
    }
    if s.characters.lanyangyang {
        keys.push("lanyangyang");
    }
    if keys.is_empty() {
        keys = vec!["sylphy", "roxy", "rudeus", "eris", "frieren", "lanyangyang"];
    }
    keys[idx % keys.len()].to_string()
}

pub(crate) fn guardian_display_name(s: &AppSettings, key: &str) -> String {
    let preset_id = format!("builtin:{}", key);
    if let Some(alias) = s.character_aliases.get(&preset_id) {
        let trimmed = alias.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    BUILTIN_PRESETS
        .iter()
        .find(|p| p.id == preset_id)
        .map(|p| p.default_name.to_string())
        .unwrap_or_else(|| match key {
            "roxy" => "水系魔法师".to_string(),
            "rudeus" => "冒险者法师".to_string(),
            "eris" => "绯红剑士".to_string(),
            "frieren" => "芙莉莲".to_string(),
            "lanyangyang" => "懒羊羊".to_string(),
            _ => "白发精灵法师".to_string(),
        })
}

pub(crate) fn sync_guardian_names_to_settings(sw: &SettingsWindow, s: &AppSettings) {
    sw.set_guardian_name_sylphy(guardian_display_name(s, "sylphy").into());
    sw.set_guardian_name_roxy(guardian_display_name(s, "roxy").into());
    sw.set_guardian_name_rudeus(guardian_display_name(s, "rudeus").into());
    sw.set_guardian_name_eris(guardian_display_name(s, "eris").into());
    sw.set_guardian_name_frieren(guardian_display_name(s, "frieren").into());
    sw.set_guardian_name_lanyangyang(guardian_display_name(s, "lanyangyang").into());
}

pub(crate) fn apply_sticky_guardian_setting(st: &mut AppCore, enabled: bool, force_pose: Option<u8>) {
    let is_dark = resolved_is_dark(&st.settings, st.system_dark);
    let g_clock = st.guardian_clock;
    let settings_snap = st.settings.clone();
    let count = st.stickies.len();
    for idx in 0..count {
        let prev_on = st.stickies[idx].record.guardian_key.is_some();
        let next_key = if enabled {
            Some(pick_guardian_key_for_index(&settings_snap, idx))
        } else {
            None
        };
        let next_pose = force_pose.unwrap_or(st.stickies[idx].record.guardian_pose);
        if prev_on == enabled
            && st.stickies[idx].record.guardian_key == next_key
            && st.stickies[idx].record.guardian_pose == next_pose
        {
            continue;
        }
        let flip = st.stickies[idx].guardian_last_flip;
        let img = next_key
            .as_deref()
            .map(|k| st.chibi.render_guardian(k, g_clock, next_pose, true, false, flip, is_dark))
            .unwrap_or_default();
        let sr = &mut st.stickies[idx];
        sr.record.guardian_key = next_key;
        sr.record.guardian_pose = next_pose;
        sr.guardian_happy_until = enabled.then(|| Instant::now() + Duration::from_millis(1000));
        sr.win.set_has_guardian(enabled);
        sr.win.set_guardian_img(img);
        if prev_on != enabled && sr.hwnd != 0 {
            let scale = ledge_win32::window::window_scale_factor(sr.hwnd);
            let delta = (34.0 * scale).round() as i32;
            if enabled {
                sr.record.y = (sr.record.y - delta).max(0);
                sr.record.height += delta;
                sr.expanded_h += delta;
            } else {
                sr.record.y += delta;
                sr.record.height = (sr.record.height - delta).max((46.0 * scale).round() as i32);
                sr.expanded_h = (sr.expanded_h - delta).max((104.0 * scale).round() as i32);
            }
            let folded_h = ((if enabled { 80.0 } else { 46.0 }) * scale).round() as i32;
            let h = if sr.record.folded {
                folded_h
            } else {
                sr.record.height
            };
            ledge_win32::window::set_window_pos_size(
                sr.hwnd,
                sr.record.x,
                sr.record.y,
                sr.record.width,
                h,
            );
        }
    }
    save_stickies_to_disk(st);
}

pub(crate) fn load_clip_thumb_for_sticky(st: &AppCore, clip_id: &str) -> Option<(Image, Pixmap, Vec<u8>, u32, u32)> {
    let bytes = st
        .db
        .lock()
        .ok()
        .and_then(|d| d.read_thumb_bytes(clip_id).ok())?;
    let dyn_img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = dyn_img.dimensions();
    let raw = dyn_img.into_raw();
    let pm = rgba_to_premul_pixmap(w, h, &raw)?;
    let img = pixmap_to_slint_image(&pm);
    Some((img, pm, raw, w, h))
}

pub(crate) fn spawn_load_sticky_full_image(
    db: Arc<Mutex<LedgeDb>>,
    tx: Sender<AppMsg>,
    sticky_id: String,
    clip_id: String,
) {
    let _ = std::thread::Builder::new()
        .name("ledge-sticky-img".into())
        .spawn(move || {
            let bytes = match db.lock().ok().and_then(|d| d.read_image_bytes(&clip_id).ok()) {
                Some(b) => b,
                None => return,
            };
            let Ok(dyn_img) = image::load_from_memory(&bytes) else {
                return;
            };
            let rgba_img = dyn_img.to_rgba8();
            let (width, height) = rgba_img.dimensions();
            let _ = tx.send(AppMsg::StickyImageLoaded {
                id: sticky_id,
                rgba: rgba_img.into_raw(),
                width,
                height,
            });
        });
}

pub(crate) fn restore_persisted_stickies(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
) {
    let (records, scale, guardian_enabled, settings_snap) = {
        let st = core.borrow();
        let sc = if st.island_hwnd != 0 {
            ledge_win32::window::window_scale_factor(st.island_hwnd)
        } else {
            1.0
        };
        (
            load_stickies_from_disk(&st.data_dir),
            sc,
            st.settings.sticky_guardian,
            st.settings.clone(),
        )
    };
    let min_w = (240.0 * scale).round() as i32;
    let max_w = (1200.0 * scale).round() as i32;
    let min_h = (120.0 * scale).round() as i32;
    let max_h = (900.0 * scale).round() as i32;
    let g_delta = (34.0 * scale).round() as i32;
    let mut sanitized = false;
    for (idx, mut rec) in records.into_iter().enumerate() {
        if rec.msg_app_kind.is_empty() && rec.id.starts_with("msg-sticky-") {
            rec.msg_app_kind = if rec.kind_label == "微信" {
                "wechat".to_string()
            } else if rec.kind_label == "飞书" {
                "feishu".to_string()
            } else {
                "other".to_string()
            };
            for prefix in ["飞书 · ", "微信 · "] {
                if let Some(stripped) = rec.title.strip_prefix(prefix) {
                    rec.title = stripped.to_string();
                    break;
                }
            }
            sanitized = true;
        }
        let is_msg = !rec.msg_app_kind.is_empty();
        let eff_min_w = if is_msg { (300.0 * scale).round() as i32 } else { min_w };
        let eff_min_h = if is_msg {
            (148.0 * scale).round() as i32 + if rec.guardian_key.is_some() { g_delta } else { 0 }
        } else {
            min_h
        };
        let cw = rec.width.clamp(eff_min_w, max_w);
        let ch = rec.height.clamp(eff_min_h, max_h);
        if cw != rec.width || ch != rec.height {
            rec.width = cw;
            rec.height = ch;
            sanitized = true;
        }
        if guardian_enabled && rec.guardian_key.is_none() {
            rec.guardian_key = Some(pick_guardian_key_for_index(&settings_snap, idx));
            rec.guardian_pose = settings_snap.sticky_guardian_pose % 4;
            rec.y = (rec.y - g_delta).max(0);
            rec.height += g_delta;
            sanitized = true;
        } else if !guardian_enabled && rec.guardian_key.is_some() {
            rec.guardian_key = None;
            rec.y += g_delta;
            rec.height = (rec.height - g_delta).max(min_h);
            sanitized = true;
        }
        if !rec.is_image && rec.text.chars().count() > MAX_DISPLAY_CHARS {
            rec.text = cap_display_text(&rec.text, rec.text.len());
            sanitized = true;
        }
        let img = if rec.is_image {
            load_clip_thumb_for_sticky(&core.borrow(), &rec.clip_id)
        } else {
            None
        };
        let is_img = rec.is_image;
        let sid = rec.id.clone();
        let cid = rec.clip_id.clone();
        spawn_desktop_sticky(core, island_weak, rec, img, false, false);
        if is_img {
            let (db, tx) = {
                let st = core.borrow();
                (st.db.clone(), st.tx.clone())
            };
            spawn_load_sticky_full_image(db, tx, sid, cid);
        }
    }
    if sanitized {
        save_stickies_to_disk(&core.borrow());
    }
}

pub(crate) fn handle_tearoff_drag_result(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    payload: TearOffPayload,
    cursor: Option<(i32, i32, bool)>,
) {
    let Some((cx, cy, still_pressed)) = cursor else {
        let mut st = core.borrow_mut();
        st.is_sticky_dragging.store(false, Ordering::Release);
        st.toast_until = None;
        if let Some(isl) = island_weak.upgrade() {
            isl.set_toast_msg("".into());
        }
        return;
    };
    match payload {
        TearOffPayload::Clip(clip_id) => {
            pin_clip_to_desktop_at(core, island_weak, &clip_id, cx, cy, still_pressed);
        }
        TearOffPayload::Message(msg_id) => {
            pin_message_to_sticky_at(core, island_weak, &msg_id, Some((cx, cy, still_pressed)));
        }
        TearOffPayload::Note(text) => {
            pin_note_to_desktop_at(core, island_weak, &text, cx, cy, still_pressed);
        }
    }
}

pub(crate) fn pin_note_to_desktop_at(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    raw_text: &str,
    cursor_x: i32,
    cursor_y: i32,
    still_pressed: bool,
) {
    let text = raw_text.trim();
    if text.is_empty() {
        core.borrow()
            .is_sticky_dragging
            .store(false, Ordering::Release);
        return;
    }
    let record = {
        let st = core.borrow();
        let scale = if st.island_hwnd != 0 {
            ledge_win32::window::window_scale_factor(st.island_hwnd)
        } else {
            1.0
        };
        let guardian_key = if st.settings.sticky_guardian {
            Some(pick_guardian_key_for_index(&st.settings, st.stickies.len()))
        } else {
            None
        };
        let g_extra = if guardian_key.is_some() {
            (34.0 * scale).round() as i32
        } else {
            0
        };
        let (logical_w, logical_h) = compute_sticky_logical_size(false, text, text.len(), 0, 0);
        let init_w = (logical_w * scale).round() as i32;
        let init_h = (logical_h * scale).round() as i32 + g_extra;
        let first_line = text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("随手便签");
        let title: String = first_line.chars().take(18).collect();
        DesktopStickyRecord {
            id: format!("note-sticky-{}", Uuid::new_v4().simple()),
            clip_id: String::new(),
            title,
            kind_label: "便签".into(),
            is_image: false,
            text: cap_display_text(text, text.len()),
            x: cursor_x - init_w / 2,
            y: (cursor_y - (20.0 * scale).round() as i32 - g_extra).max(0),
            width: init_w,
            height: init_h,
            always_on_top: true,
            folded: false,
            opacity_level: 0,
            guardian_key,
            guardian_pose: st.settings.sticky_guardian_pose % 4,
            msg_app_kind: String::new(),
            msg_time: String::new(),
            msg_is_vip: false,
            msg_accent_hex: String::new(),
            file_path: String::new(),
            file_size_label: String::new(),
        }
    };
    spawn_desktop_sticky(core, island_weak, record, None, true, still_pressed);
    if let Some(isl) = island_weak.upgrade() {
        let mut st = core.borrow_mut();
        st.chibi.trigger_event(ChibiEvent::StickyPinned);
        st.outer_fx.trigger_event_burst(540.0, 28.0, "#10b981", 14);
        notify_island(&mut st, &isl, "便签已贴到桌面");
    }
}

pub(crate) fn pin_file_to_desktop_at(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    file_path: &str,
    file_name: &str,
    size_label: &str,
    cursor_x: i32,
    cursor_y: i32,
) {
    // If this exact file is already pinned, just move it to the drop point!
    {
        let mut st = core.borrow_mut();
        if let Some(sr) = st
            .stickies
            .iter_mut()
            .find(|s| s.record.file_path.eq_ignore_ascii_case(file_path))
        {
            let nx = cursor_x - sr.record.width / 2;
            let ny = (cursor_y - sr.record.height / 2).max(0);
            sr.record.x = nx;
            sr.record.y = ny;
            if sr.hwnd != 0 {
                ledge_win32::window::set_window_pos_size(
                    sr.hwnd,
                    nx,
                    ny,
                    sr.record.width,
                    sr.record.height,
                );
            }
            save_stickies_to_disk(&st);
            return;
        }
    }

    let record = {
        let st = core.borrow();
        let scale = if st.island_hwnd != 0 {
            ledge_win32::window::window_scale_factor(st.island_hwnd)
        } else {
            1.0
        };
        let guardian_key = if st.settings.sticky_guardian {
            Some(pick_guardian_key_for_index(&st.settings, st.stickies.len()))
        } else {
            None
        };
        let g_extra = if guardian_key.is_some() {
            (34.0 * scale).round() as i32
        } else {
            0
        };
        let init_w = (348.0 * scale).round() as i32;
        let init_h = (132.0 * scale).round() as i32 + g_extra;
        DesktopStickyRecord {
            id: format!("file-sticky-{}", Uuid::new_v4().simple()),
            clip_id: String::new(),
            title: "文件贴片".into(),
            kind_label: "文件".into(),
            is_image: false,
            text: file_name.to_string(),
            x: cursor_x - init_w / 2,
            y: (cursor_y - init_h / 2).max(0),
            width: init_w,
            height: init_h,
            always_on_top: true,
            folded: false,
            opacity_level: 0,
            guardian_key,
            guardian_pose: st.settings.sticky_guardian_pose % 4,
            msg_app_kind: String::new(),
            msg_time: String::new(),
            msg_is_vip: false,
            msg_accent_hex: String::new(),
            file_path: file_path.to_string(),
            file_size_label: size_label.to_string(),
        }
    };
    spawn_desktop_sticky(core, island_weak, record, None, true, false);
    if let Some(isl) = island_weak.upgrade() {
        let mut st = core.borrow_mut();
        st.chibi.trigger_event(ChibiEvent::StickyPinned);
        st.outer_fx.trigger_event_burst(540.0, 28.0, "#f59e0b", 14);
        notify_island(&mut st, &isl, "文件已贴到桌面");
    }
}

pub(crate) fn pin_clip_to_desktop_at(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    clip_id: &str,
    cursor_x: i32,
    cursor_y: i32,
    still_pressed: bool,
) {
    // If already pinned on desktop, reposition right under cursor and continue live dragging if held!
    {
        let mut st = core.borrow_mut();
        let flag = st.is_sticky_dragging.clone();
        let tx = st.tx.clone();
        if let Some(existing) = st.stickies.iter_mut().find(|s| s.record.clip_id == clip_id) {
            let scale = if existing.hwnd != 0 {
                ledge_win32::window::window_scale_factor(existing.hwnd)
            } else {
                1.0
            };
            let g_offset = if existing.record.guardian_key.is_some() { 54.0 } else { 20.0 };
            let nx = cursor_x - existing.record.width / 2;
            let ny = (cursor_y - (g_offset * scale).round() as i32).max(0);
            existing.record.x = nx;
            existing.record.y = ny;
            let folded_h = ((if existing.record.guardian_key.is_some() { 80.0 } else { 46.0 }) * scale).round() as i32;
            let target_h = if existing.record.folded {
                folded_h
            } else {
                existing.record.height
            };
            let hwnd = existing.hwnd;
            let sid_bg = existing.record.id.clone();
            if hwnd != 0 {
                ledge_win32::window::set_window_pos_size(
                    hwnd,
                    nx,
                    ny,
                    existing.record.width,
                    target_h,
                );
                ledge_win32::window::focus_window(hwnd);
            }
            existing.win.set_toast_msg("已移至此处".into());
            existing.toast_until = Some(Instant::now() + Duration::from_millis(1200));
            save_stickies_to_disk(&st);
            if still_pressed && hwnd != 0 && ledge_win32::window::is_primary_button_down() {
                let _ = std::thread::Builder::new()
                    .name("ledge-sticky-drag".into())
                    .spawn(move || {
                        let bounds = ledge_win32::window::run_window_drag(hwnd);
                        flag.store(false, Ordering::Release);
                        if let Some((x, y, w, h)) = bounds {
                            let _ = tx.send(AppMsg::StickyBoundsUpdated {
                                id: sid_bg,
                                x,
                                y,
                                w,
                                h,
                            });
                        }
                    });
            } else {
                flag.store(false, Ordering::Release);
            }
            if let Some(isl) = island_weak.upgrade() {
                notify_island(&mut st, &isl, "已移动桌面贴片");
            }
            return;
        }
    }

    let (record, img_opt) = {
        let st = core.borrow();
        let clip = st
            .db
            .lock()
            .ok()
            .and_then(|d| d.get_clip(clip_id).ok().flatten());
        let Some(c) = clip else {
            st.is_sticky_dragging.store(false, Ordering::Release);
            return;
        };
        let is_image = c.kind == ClipKind::Image;
        let (text, img_opt) = if is_image {
            // Load lightweight thumbnail (<2ms) synchronously for <10ms pop-in, then stream full-res PNG asynchronously!
            (String::new(), load_clip_thumb_for_sticky(&st, clip_id))
        } else {
            // Use SQLite SUBSTR preview (<= 12KB) so even 13MB JSON pins instantly with 0ms freeze!
            // Clicking Copy/Paste on the sticky still fetches the full original text asynchronously.
            let raw = c.text.as_deref().unwrap_or(c.preview.as_str());
            (cap_display_text(raw, c.text_len), None)
        };
        let scale = if st.island_hwnd != 0 {
            ledge_win32::window::window_scale_factor(st.island_hwnd)
        } else {
            1.0
        };
        let guardian_key = if st.settings.sticky_guardian {
            Some(pick_guardian_key_for_index(&st.settings, st.stickies.len()))
        } else {
            None
        };
        let g_extra = if guardian_key.is_some() {
            (34.0 * scale).round() as i32
        } else {
            0
        };
        let (logical_w, logical_h) = compute_sticky_logical_size(
            is_image,
            &text,
            c.text_len,
            c.pixel_width,
            c.pixel_height,
        );
        let init_w = (logical_w * scale).round() as i32;
        let init_h = (logical_h * scale).round() as i32 + g_extra;
        let pos_x = cursor_x - init_w / 2;
        let pos_y = (cursor_y - (20.0 * scale).round() as i32 - g_extra).max(0);
        let rec = DesktopStickyRecord {
            id: Uuid::new_v4().simple().to_string(),
            clip_id: clip_id.to_string(),
            title: c.title,
            kind_label: kind_label(c.kind).to_string(),
            is_image,
            text,
            x: pos_x,
            y: pos_y,
            width: init_w,
            height: init_h,
            always_on_top: true,
            folded: false,
            opacity_level: 0,
            guardian_key,
            guardian_pose: st.settings.sticky_guardian_pose % 4,
            msg_app_kind: String::new(),
            msg_time: String::new(),
            msg_is_vip: false,
            msg_accent_hex: String::new(),
            file_path: String::new(),
            file_size_label: String::new(),
        };
        (rec, img_opt)
    };

    let async_img_job = if record.is_image {
        Some((record.id.clone(), record.clip_id.clone()))
    } else {
        None
    };
    spawn_desktop_sticky(core, island_weak, record, img_opt, true, still_pressed);
    if let Some((sid, cid)) = async_img_job {
        let (db, tx) = {
            let st = core.borrow();
            (st.db.clone(), st.tx.clone())
        };
        spawn_load_sticky_full_image(db, tx, sid, cid);
    }
    if let Some(isl) = island_weak.upgrade() {
        let mut st = core.borrow_mut();
        st.chibi.trigger_event(ChibiEvent::StickyPinned);
        st.outer_fx.trigger_event_burst(540.0, 28.0, "#ef4444", 16);
        notify_island(&mut st, &isl, "已贴到桌面");
    }
}

/// Computes ideal logical `(width, height)` (excluding optional 34px guardian headroom)
/// for a pinned desktop sticky based on byte size, visual line layout, or image aspect ratio.
pub(crate) fn compute_sticky_logical_size(
    is_image: bool,
    text: &str,
    byte_len: usize,
    pixel_w: u32,
    pixel_h: u32,
) -> (f64, f64) {
    if is_image {
        if pixel_w > 0 && pixel_h > 0 {
            let aspect = (pixel_w as f64 / pixel_h as f64).clamp(0.45, 3.2);
            let max_bw = 500.0;
            let max_bh = 360.0;
            let (bw, bh) = if aspect >= max_bw / max_bh {
                let w = (pixel_w as f64).clamp(280.0, max_bw);
                (w, (w / aspect).clamp(140.0, max_bh))
            } else {
                let h = (pixel_h as f64).clamp(170.0, max_bh);
                ((h * aspect).clamp(260.0, max_bw), h)
            };
            return ((bw + 24.0).clamp(300.0, 540.0), (bh + 58.0).clamp(200.0, 440.0));
        }
        return (390.0, 280.0);
    }

    let bytes = byte_len.max(text.len());
    let (base_w, min_h, tier_max_h): (f64, f64, f64) = if bytes <= 40 {
        (256.0, 104.0, 136.0)
    } else if bytes <= 140 {
        let t = (bytes - 40) as f64 / 100.0;
        (256.0 + 94.0 * t, 112.0 + 28.0 * t, 195.0)
    } else if bytes <= 512 {
        let t = (bytes - 140) as f64 / 372.0;
        (350.0 + 90.0 * t, 148.0 + 52.0 * t, 290.0)
    } else if bytes <= 2048 {
        let t = (bytes - 512) as f64 / 1536.0;
        (440.0 + 90.0 * t, 215.0 + 75.0 * t, 400.0)
    } else {
        let span = (65536.0_f64.ln() - 2048.0_f64.ln()).max(1.0);
        let t = (((bytes as f64).ln() - 2048.0_f64.ln()) / span).clamp(0.0, 1.0);
        (530.0 + 90.0 * t, 310.0 + 90.0 * t, 520.0)
    };

    let mut line_count: usize = 0;
    let mut max_cols: f64 = 0.0;
    let mut line_cols_list: Vec<f64> = Vec::new();
    for line in text.lines() {
        line_count += 1;
        let cols: f64 = line
            .chars()
            .map(|ch| {
                if ch == '\t' {
                    4.0
                } else if ch.is_ascii() {
                    1.0
                } else {
                    1.85
                }
            })
            .sum();
        if cols > max_cols {
            max_cols = cols;
        }
        if line_cols_list.len() < 48 {
            line_cols_list.push(cols);
        }
    }
    if line_count == 0 {
        line_count = 1;
        line_cols_list.push(0.0);
    }

    let mut w = base_w;
    if line_count <= 2 && max_cols > 0.0 {
        let desired = max_cols.min(90.0) * 7.4 + 54.0;
        w = desired.clamp(base_w, 460.0);
    } else if line_count >= 5 && max_cols <= 28.0 && bytes <= 512 {
        let narrow = (max_cols * 7.8 + 68.0).clamp(260.0, base_w);
        w = narrow;
    }
    w = w.clamp(250.0, 620.0);

    let cols_per_row = ((w - 44.0) / 7.2).max(18.0);
    let mut wrapped_lines: usize = 0;
    for cols in &line_cols_list {
        wrapped_lines += ((*cols / cols_per_row).ceil() as usize).max(1);
    }
    if line_count > line_cols_list.len() || byte_len > text.len() {
        wrapped_lines = wrapped_lines.max(24);
    }

    // Allow narrow multi-line lists (e.g. 10 short IDs) enough height while staying bounded
    let max_h = tier_max_h
        .max((84.0 + (line_count.min(16) as f64) * 18.5).min(360.0))
        .min(520.0);
    let content_h = 84.0 + (wrapped_lines as f64) * 18.5;
    let h = content_h.clamp(min_h, max_h).clamp(104.0, 520.0);

    (w.round(), h.round())
}

pub(crate) fn prewarm_spare_sticky(core: &Rc<RefCell<AppCore>>) {
    let t0 = Instant::now();
    let dark = {
        let st = core.borrow();
        if st.spare_sticky.is_some() || st.spare_sticky_prewarming {
            return;
        }
        st.prewarming_flag.store(true, Ordering::Release);
        st.creating_sticky_flag.store(true, Ordering::Release);
        resolved_is_dark(&st.settings, st.system_dark)
    };

    let Ok(win) = StickyNoteWindow::new() else {
        let st = core.borrow();
        st.prewarming_flag.store(false, Ordering::Release);
        st.creating_sticky_flag.store(false, Ordering::Release);
        return;
    };

    let frames = Arc::new(AtomicUsize::new(0));
    {
        let frames_cb = frames.clone();
        let _ = win.window().set_rendering_notifier(move |state, _api| match state {
            slint::RenderingState::BeforeRendering => {
                let n = frames_cb.load(Ordering::Acquire) + 1;
                if n <= 6 {
                    bench_log(&format!("StickyNoteWindow BeforeRendering frame #{}", n));
                }
            }
            slint::RenderingState::AfterRendering => {
                let n = frames_cb.fetch_add(1, Ordering::AcqRel) + 1;
                if n <= 6 {
                    bench_log(&format!("StickyNoteWindow AfterRendering frame #{}", n));
                }
            }
            _ => {}
        });
    }

    // Stage 1: render a CJK text + TextEdit + drop-shadow + Path frame so WGPURenderer compiles & caches text PSOs!
    // Stage 2 (triggered after frame #1): render a tiny 2x2 Image frame so image PSOs are cached too!
    win.global::<Theme>().invoke_set_dark(dark);
    win.set_is_image(false);
    win.set_note_title("预热".into());
    win.set_note_text("预热".into());
    let _ = win.show();

    let mut st = core.borrow_mut();
    st.spare_sticky = Some(win);
    st.spare_sticky_rendered_frames = frames;
    st.spare_sticky_prewarming = true;
    st.spare_sticky_prewarm_stage = 1;
    st.spare_sticky_prewarm_started_at = Some(Instant::now());
    bench_log(&format!(
        "prewarm_spare_sticky::new+show = {:.1}ms",
        t0.elapsed().as_secs_f64() * 1000.0
    ));
}

pub(crate) fn spawn_desktop_sticky(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    mut record: DesktopStickyRecord,
    img_opt: Option<(Image, Pixmap, Vec<u8>, u32, u32)>,
    persist_now: bool,
    live_drag: bool,
) {
    let t_spawn = Instant::now();
    let sticky_id = record.id.clone();
    let (reused_win, dark, msg_icon, msg_has_icon, msg_accent_col, file_icon, file_has_icon) = {
        let mut st = core.borrow_mut();
        let w = if !st.spare_sticky_prewarming {
            st.spare_sticky.take()
        } else {
            None
        };
        if w.is_none() {
            st.creating_sticky_flag.store(true, Ordering::Release);
        }
        let (mi, mhi, mcol) = if !record.msg_app_kind.is_empty() {
            let src_opt = st
                .settings
                .messaging
                .resolved_sources()
                .into_iter()
                .find(|s| s.id == record.msg_app_kind);
            let hints = src_opt
                .as_ref()
                .map(|s| s.process_hints.clone())
                .unwrap_or_default();
            let accent_hex = if !record.msg_accent_hex.is_empty() {
                record.msg_accent_hex.clone()
            } else if let Some(s) = &src_opt {
                s.effective_accent_hex().to_string()
            } else if record.msg_app_kind == "wechat" {
                "#10b981".into()
            } else {
                "#0ea5e9".into()
            };
            let (img, has) =
                st.chibi
                    .source_icon_slint_image(&record.msg_app_kind, &hints, &accent_hex);
            (img, has, accent_hex_to_slint_color(&accent_hex))
        } else {
            (Image::default(), false, accent_hex_to_slint_color("#0ea5e9"))
        };
        let (fi, fhi) = if !record.file_path.is_empty() {
            if let Some(ext) = ledge_win32::icon::extract_file_shell_icon(&record.file_path) {
                if let Some(pm) = rgba_to_premul_pixmap(ext.width, ext.height, &ext.rgba) {
                    (pixmap_to_slint_image(&pm), true)
                } else {
                    (Image::default(), false)
                }
            } else {
                (Image::default(), false)
            }
        } else {
            (Image::default(), false)
        };
        (
            w,
            resolved_is_dark(&st.settings, st.system_dark),
            mi,
            mhi,
            mcol,
            fi,
            fhi,
        )
    };

    let from_pool = reused_win.is_some();
    let win = match reused_win {
        Some(w) => w,
        None => match StickyNoteWindow::new() {
            Ok(w) => w,
            Err(_) => {
                let st = core.borrow();
                st.creating_sticky_flag.store(false, Ordering::Release);
                if live_drag {
                    st.is_sticky_dragging.store(false, Ordering::Release);
                }
                return;
            }
        },
    };

    let (init_img, init_pm, init_rgba) = match img_opt {
        Some((img, pm, raw, w, h)) => (img, Some(pm), Some((raw, w, h))),
        None => (Image::default(), None, None),
    };

    win.global::<Theme>().invoke_set_dark(dark);
    win.set_sticky_id(record.id.clone().into());
    win.set_note_title(record.title.clone().into());
    win.set_kind_label(record.kind_label.clone().into());
    win.set_note_text(record.text.clone().into());
    win.set_is_image(record.is_image);
    win.set_note_image(init_img);
    win.set_msg_app_kind(record.msg_app_kind.clone().into());
    win.set_msg_time(record.msg_time.clone().into());
    win.set_msg_is_vip(record.msg_is_vip);
    win.set_msg_app_icon(msg_icon);
    win.set_msg_has_icon(msg_has_icon);
    win.set_msg_accent_color(msg_accent_col);
    win.set_file_path(record.file_path.clone().into());
    win.set_file_size_label(record.file_size_label.clone().into());
    win.set_file_icon(file_icon);
    win.set_file_has_icon(file_has_icon);
    win.set_folded(record.folded);
    win.set_card_opacity(opacity_for_level(record.opacity_level));
    win.set_toast_msg("".into());
    win.set_annot_mode(false);
    win.set_annot_tool(AnnotTool::Rect.as_i32());
    win.set_annot_color(0);
    win.set_annot_count(0);
    win.set_has_guardian(record.guardian_key.is_some());
    if let Some(gkey) = &record.guardian_key {
        let mut st = core.borrow_mut();
        let g_clock = st.guardian_clock;
        let g_img = st
            .chibi
            .render_guardian(gkey, g_clock, record.guardian_pose, false, false, false, dark);
        win.set_guardian_img(g_img);
    } else {
        win.set_guardian_img(Image::default());
    }

    // Wire non-blocking VSync-locked Win32 drag & resize on background threads + sticky actions
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_start_drag(move || {
            let (hwnd, flag, tx) = {
                let st = c.borrow();
                let h = st
                    .stickies
                    .iter()
                    .find(|s| s.record.id == sid)
                    .map(|s| s.hwnd)
                    .unwrap_or(0);
                (h, st.is_sticky_dragging.clone(), st.tx.clone())
            };
            if hwnd == 0
                || flag
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
            {
                return;
            }
            let sid_bg = sid.clone();
            let _ = std::thread::Builder::new()
                .name("ledge-sticky-drag".into())
                .spawn(move || {
                    let bounds = ledge_win32::window::run_window_drag(hwnd);
                    flag.store(false, Ordering::Release);
                    if let Some((x, y, w, h)) = bounds {
                        let _ = tx.send(AppMsg::StickyBoundsUpdated {
                            id: sid_bg,
                            x,
                            y,
                            w,
                            h,
                        });
                    }
                });
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_start_resize(move || {
            let (hwnd, flag, tx) = {
                let st = c.borrow();
                let h = st
                    .stickies
                    .iter()
                    .find(|s| s.record.id == sid)
                    .map(|s| s.hwnd)
                    .unwrap_or(0);
                (h, st.is_sticky_dragging.clone(), st.tx.clone())
            };
            if hwnd == 0
                || flag
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
            {
                return;
            }
            let sid_bg = sid.clone();
            let _ = std::thread::Builder::new()
                .name("ledge-sticky-resize".into())
                .spawn(move || {
                    let bounds = ledge_win32::window::run_window_resize_br(hwnd, 240, 104);
                    flag.store(false, Ordering::Release);
                    if let Some((x, y, w, h)) = bounds {
                        let _ = tx.send(AppMsg::StickyBoundsUpdated {
                            id: sid_bg,
                            x,
                            y,
                            w,
                            h,
                        });
                    }
                });
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_copy_content(move || {
            let (clip_id, is_img, fallback_txt, annot_job, db, tx) = {
                let st = c.borrow();
                let Some(sr) = st.stickies.iter().find(|s| s.record.id == sid) else {
                    return;
                };
                let job = if sr.record.is_image && !sr.annotations.is_empty() {
                    sr.base_rgba
                        .clone()
                        .map(|(rgba, w, h)| (rgba, w, h, sr.annotations.clone()))
                } else {
                    None
                };
                (
                    sr.record.clip_id.clone(),
                    sr.record.is_image,
                    sr.record.text.clone(),
                    job,
                    st.db.clone(),
                    st.tx.clone(),
                )
            };
            let sid_bg = sid.clone();
            let has_annot = annot_job.is_some();
            let _ = std::thread::Builder::new()
                .name("ledge-sticky-copy".into())
                .spawn(move || {
                    let ok = if let Some((rgba, w, h, items)) = annot_job {
                        export_annotated_png(&rgba, w, h, &items)
                            .and_then(|b| ledge_win32::clipboard::write_image_clipboard(&b).ok())
                            .is_some()
                    } else if is_img {
                        db.lock()
                            .ok()
                            .and_then(|d| d.read_image_bytes(&clip_id).ok())
                            .and_then(|b| ledge_win32::clipboard::write_image_clipboard(&b).ok())
                            .is_some()
                    } else {
                        let full = db
                            .lock()
                            .ok()
                            .and_then(|d| d.get_clip_full_text(&clip_id).ok().flatten())
                            .unwrap_or(fallback_txt);
                        ledge_win32::clipboard::write_text_clipboard(&full).is_ok()
                    };
                    let _ = tx.send(AppMsg::StickyActionToast {
                        id: sid_bg,
                        msg: if ok {
                            if has_annot { "已复制标注图" } else { "已复制" }
                        } else {
                            "复制失败"
                        }
                        .into(),
                    });
                });
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_paste_content(move || {
            let (clip_id, is_img, fallback_txt, annot_job, db, tracker, tx) = {
                let st = c.borrow();
                let Some(sr) = st.stickies.iter().find(|s| s.record.id == sid) else {
                    return;
                };
                let job = if sr.record.is_image && !sr.annotations.is_empty() {
                    sr.base_rgba
                        .clone()
                        .map(|(rgba, w, h)| (rgba, w, h, sr.annotations.clone()))
                } else {
                    None
                };
                (
                    sr.record.clip_id.clone(),
                    sr.record.is_image,
                    sr.record.text.clone(),
                    job,
                    st.db.clone(),
                    st.paste_tracker.clone(),
                    st.tx.clone(),
                )
            };
            let sid_bg = sid.clone();
            let _ = std::thread::Builder::new()
                .name("ledge-sticky-paste".into())
                .spawn(move || {
                    let wrote = if let Some((rgba, w, h, items)) = annot_job {
                        export_annotated_png(&rgba, w, h, &items)
                            .and_then(|b| ledge_win32::clipboard::write_image_clipboard(&b).ok())
                            .is_some()
                    } else if is_img {
                        db.lock()
                            .ok()
                            .and_then(|d| d.read_image_bytes(&clip_id).ok())
                            .and_then(|b| ledge_win32::clipboard::write_image_clipboard(&b).ok())
                            .is_some()
                    } else {
                        let full = db
                            .lock()
                            .ok()
                            .and_then(|d| d.get_clip_full_text(&clip_id).ok().flatten())
                            .unwrap_or(fallback_txt);
                        ledge_win32::clipboard::write_text_clipboard(&full).is_ok()
                    };
                    let msg = if wrote {
                        tracker
                            .paste_into_last_target()
                            .unwrap_or_else(|_| "已复制".into())
                    } else {
                        "粘贴失败".into()
                    };
                    let _ = tx.send(AppMsg::StickyActionToast { id: sid_bg, msg });
                });
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_toggle_fold(move || {
            let mut st = c.borrow_mut();
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                let scale = if sr.hwnd != 0 {
                    ledge_win32::window::window_scale_factor(sr.hwnd)
                } else {
                    1.0
                };
                let folded_h = ((if sr.record.guardian_key.is_some() { 80.0 } else { 46.0 }) * scale).round() as i32;
                let min_exp_h = ((if sr.record.guardian_key.is_some() { 138.0 } else { 104.0 }) * scale).round() as i32;
                if !sr.record.folded {
                    if sr.hwnd != 0 {
                        if let Some((x, y, w, h)) = ledge_win32::window::get_window_rect_tuple(sr.hwnd) {
                            sr.record.x = x;
                            sr.record.y = y;
                            sr.record.width = w;
                            sr.record.height = h.max(min_exp_h);
                            sr.expanded_h = sr.record.height;
                        }
                    }
                    sr.record.folded = true;
                    sr.win.set_folded(true);
                    if sr.hwnd != 0 {
                        ledge_win32::window::set_window_pos_size(
                            sr.hwnd,
                            sr.record.x,
                            sr.record.y,
                            sr.record.width,
                            folded_h,
                        );
                    }
                } else {
                    sr.record.folded = false;
                    sr.win.set_folded(false);
                    let h = sr.expanded_h.max(min_exp_h);
                    sr.record.height = h;
                    if sr.hwnd != 0 {
                        ledge_win32::window::set_window_pos_size(
                            sr.hwnd,
                            sr.record.x,
                            sr.record.y,
                            sr.record.width,
                            h,
                        );
                    }
                }
            }
            save_stickies_to_disk(&st);
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_cycle_guardian(move || {
            let mut st = c.borrow_mut();
            let is_dark = resolved_is_dark(&st.settings, st.system_dark);
            let g_clock = st.guardian_clock;
            let Some(pos) = st.stickies.iter().position(|s| s.record.id == sid) else {
                return;
            };
            let next_key: String = match st.stickies[pos].record.guardian_key.as_deref() {
                Some("sylphy") => "roxy".into(),
                Some("roxy") => "rudeus".into(),
                Some("rudeus") => "eris".into(),
                Some("eris") => "frieren".into(),
                Some("frieren") => "lanyangyang".into(),
                _ => "sylphy".into(),
            };
            let label = format!("{}守卫中", guardian_display_name(&st.settings, &next_key));
            let pose = st.stickies[pos].record.guardian_pose;
            let flip = st.stickies[pos].guardian_last_flip;
            let img = st
                .chibi
                .render_guardian(&next_key, g_clock, pose, true, false, flip, is_dark);
            let sr = &mut st.stickies[pos];
            sr.record.guardian_key = Some(next_key);
            sr.guardian_happy_until = Some(Instant::now() + Duration::from_millis(1200));
            sr.win.set_has_guardian(true);
            sr.win.set_guardian_img(img);
            sr.win.set_toast_msg(label.into());
            sr.toast_until = Some(Instant::now() + Duration::from_millis(1400));
            save_stickies_to_disk(&st);
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_cycle_guardian_pose(move || {
            let mut st = c.borrow_mut();
            let is_dark = resolved_is_dark(&st.settings, st.system_dark);
            let g_clock = st.guardian_clock;
            let Some(pos) = st.stickies.iter().position(|s| s.record.id == sid) else {
                return;
            };
            let next_pose = (st.stickies[pos].record.guardian_pose + 1) % 4;
            let key = st.stickies[pos]
                .record
                .guardian_key
                .clone()
                .unwrap_or_else(|| "sylphy".into());
            let flip = st.stickies[pos].guardian_last_flip;
            let pose_lbl = match next_pose {
                1 => "挥手打招呼",
                2 => "招牌绝技",
                3 => "元气小跑",
                _ => "乖巧打盹",
            };
            let img = st
                .chibi
                .render_guardian(&key, g_clock, next_pose, false, false, flip, is_dark);
            let sr = &mut st.stickies[pos];
            sr.record.guardian_pose = next_pose;
            sr.guardian_happy_until = None;
            sr.win.set_guardian_img(img);
            sr.win.set_toast_msg(format!("守卫姿态 · {}", pose_lbl).into());
            sr.toast_until = Some(Instant::now() + Duration::from_millis(1300));
            save_stickies_to_disk(&st);
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_pat_guardian(move || {
            let mut st = c.borrow_mut();
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                sr.guardian_happy_until = Some(Instant::now() + Duration::from_millis(1600));
                sr.win.set_toast_msg("嘿嘿 ♥".into());
                sr.toast_until = Some(Instant::now() + Duration::from_millis(1200));
            }
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_toggle_annot_mode(move || {
            let mut st = c.borrow_mut();
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                sr.annot_mode = !sr.annot_mode;
                sr.annot_draft = None;
                sr.win.set_annot_mode(sr.annot_mode);
                if sr.annot_mode {
                    if sr.hwnd != 0 {
                        ledge_win32::window::focus_window(sr.hwnd);
                    }
                    sr.win.invoke_focus_annot();
                }
                if let Some(base) = sr.preview_base.as_ref() {
                    let img = if sr.annotations.is_empty() {
                        pixmap_to_slint_image(base)
                    } else {
                        render_preview_image(base, &mut sr.preview_work, &sr.annotations, None)
                    };
                    sr.win.set_note_image(img);
                }
                sr.win.set_toast_msg(
                    (if sr.annot_mode {
                        "标注模式 · 矩形/箭头/马赛克/序号 · Ctrl+Z 撤销"
                    } else {
                        "已退出标注模式"
                    })
                    .into(),
                );
                sr.toast_until = Some(Instant::now() + Duration::from_millis(1800));
            }
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_set_annot_tool(move |tool_id| {
            let mut st = c.borrow_mut();
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                sr.annot_tool = AnnotTool::from_i32(tool_id);
                sr.annot_draft = None;
                sr.win.set_annot_tool(sr.annot_tool.as_i32());
            }
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_set_annot_color(move |col_id| {
            let mut st = c.borrow_mut();
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                let ci = col_id.clamp(0, 2) as u8;
                sr.annot_color = ci;
                sr.win.set_annot_color(ci as i32);
            }
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_annot_pointer(move |kind, mx, my, cw, ch| {
            let mut st = c.borrow_mut();
            let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) else {
                return;
            };
            if !sr.annot_mode || !sr.record.is_image {
                return;
            }
            let Some(base) = sr.preview_base.as_ref() else {
                return;
            };
            let (pw, ph) = (base.width(), base.height());
            let Some((nx, ny)) = canvas_to_norm(mx, my, cw, ch, pw, ph, kind == 0) else {
                if kind == 2 {
                    sr.annot_draft = None;
                }
                return;
            };
            let now = Instant::now();
            match kind {
                0 => {
                    sr.win.invoke_focus_annot();
                    if sr.annot_tool == AnnotTool::Step {
                        let num = sr.annot_next_step;
                        sr.annot_next_step = sr.annot_next_step.saturating_add(1).min(99);
                        sr.annotations.push(Annotation {
                            tool: AnnotTool::Step,
                            color_idx: sr.annot_color,
                            x0: nx,
                            y0: ny,
                            x1: nx,
                            y1: ny,
                            step_num: num,
                        });
                        sr.win.set_annot_count(sr.annotations.len() as i32);
                        if let Some(base) = sr.preview_base.as_ref() {
                            let img = render_preview_image(
                                base,
                                &mut sr.preview_work,
                                &sr.annotations,
                                None,
                            );
                            sr.win.set_note_image(img);
                        }
                    } else {
                        sr.annot_draft = Some(Annotation {
                            tool: sr.annot_tool,
                            color_idx: sr.annot_color,
                            x0: nx,
                            y0: ny,
                            x1: nx,
                            y1: ny,
                            step_num: 0,
                        });
                    }
                }
                1 => {
                    if let Some(draft) = &mut sr.annot_draft {
                        draft.x1 = nx;
                        draft.y1 = ny;
                        if now.duration_since(sr.annot_last_render) >= Duration::from_millis(16) {
                            sr.annot_last_render = now;
                            if let Some(base) = sr.preview_base.as_ref() {
                                let img = render_preview_image(
                                    base,
                                    &mut sr.preview_work,
                                    &sr.annotations,
                                    sr.annot_draft.as_ref(),
                                );
                                sr.win.set_note_image(img);
                            }
                        }
                    }
                }
                2 => {
                    if let Some(mut draft) = sr.annot_draft.take() {
                        draft.x1 = nx;
                        draft.y1 = ny;
                        let dist = (draft.x1 - draft.x0).hypot(draft.y1 - draft.y0);
                        if dist > 0.008 {
                            sr.annotations.push(draft);
                            sr.win.set_annot_count(sr.annotations.len() as i32);
                        }
                        if let Some(base) = sr.preview_base.as_ref() {
                            let img = if sr.annotations.is_empty() {
                                pixmap_to_slint_image(base)
                            } else {
                                render_preview_image(
                                    base,
                                    &mut sr.preview_work,
                                    &sr.annotations,
                                    None,
                                )
                            };
                            sr.win.set_note_image(img);
                        }
                    }
                }
                _ => {}
            }
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_annot_undo(move || {
            let mut st = c.borrow_mut();
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                sr.annot_draft = None;
                if let Some(popped) = sr.annotations.pop() {
                    if popped.tool == AnnotTool::Step {
                        let max_step = sr
                            .annotations
                            .iter()
                            .filter(|a| a.tool == AnnotTool::Step)
                            .map(|a| a.step_num)
                            .max()
                            .unwrap_or(0);
                        sr.annot_next_step = (max_step + 1).min(99);
                    }
                    sr.win.set_annot_count(sr.annotations.len() as i32);
                    if let Some(base) = sr.preview_base.as_ref() {
                        let img = if sr.annotations.is_empty() {
                            pixmap_to_slint_image(base)
                        } else {
                            render_preview_image(base, &mut sr.preview_work, &sr.annotations, None)
                        };
                        sr.win.set_note_image(img);
                    }
                    sr.win.set_toast_msg("已撤销上一步".into());
                    sr.toast_until = Some(Instant::now() + Duration::from_millis(1000));
                }
            }
        });
    }
    {
        let c = core.clone();
        let sid = sticky_id.clone();
        win.on_annot_clear(move || {
            let mut st = c.borrow_mut();
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                sr.annot_draft = None;
                sr.annotations.clear();
                sr.annot_next_step = 1;
                sr.win.set_annot_count(0);
                if let Some(base) = sr.preview_base.as_ref() {
                    sr.win.set_note_image(pixmap_to_slint_image(base));
                }
                sr.win.set_toast_msg("已清空标注".into());
                sr.toast_until = Some(Instant::now() + Duration::from_millis(1200));
            }
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        let sid = sticky_id.clone();
        let close_fn = move || {
            let mut st = c.borrow_mut();
            if let Some(pos) = st.stickies.iter().position(|s| s.record.id == sid) {
                let removed = st.stickies.remove(pos);
                if removed.hwnd != 0 {
                    ledge_win32::window::set_dwm_transitions_disabled(removed.hwnd, true);
                }
                let _ = removed.win.hide();
                // Recycle the warmed DX12 window straight back into the spare pool!
                if st.spare_sticky.is_none() {
                    removed.win.set_note_title("".into());
                    removed.win.set_note_text("".into());
                    removed.win.set_is_image(false);
                    removed.win.set_note_image(Image::default());
                    removed.win.set_msg_app_kind("".into());
                    removed.win.set_msg_time("".into());
                    removed.win.set_msg_is_vip(false);
                    removed.win.set_msg_app_icon(Image::default());
                    removed.win.set_msg_has_icon(false);
                    removed.win.set_file_path("".into());
                    removed.win.set_file_size_label("".into());
                    removed.win.set_file_icon(Image::default());
                    removed.win.set_file_has_icon(false);
                    removed.win.set_folded(false);
                    removed.win.set_toast_msg("".into());
                    removed.win.set_has_guardian(false);
                    removed.win.set_guardian_img(Image::default());
                    removed.win.set_annot_mode(false);
                    removed.win.set_annot_tool(0);
                    removed.win.set_annot_color(0);
                    removed.win.set_annot_count(0);
                    if removed.hwnd != 0 {
                        ledge_win32::window::set_window_pos_size(removed.hwnd, -32000, -32000, 0, 0);
                    }
                    st.spare_sticky = Some(removed.win);
                    st.refill_spare_sticky_at = None;
                }
            }
            if let Some(isl) = iw.upgrade() {
                isl.set_desktop_sticky_count(st.stickies.len() as i32);
            }
            save_stickies_to_disk(&st);
        };
        let close_fn2 = close_fn.clone();
        win.on_close_sticky(close_fn);
        {
            let c = core.clone();
            let sid = sticky_id.clone();
            win.on_open_msg_app(move || {
                let mut st = c.borrow_mut();
                let sources = st.settings.messaging.resolved_sources();
                let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) else {
                    return;
                };
                let (label, hints) = if let Some(src) =
                    sources.iter().find(|s| s.id == sr.record.msg_app_kind)
                {
                    (src.name.clone(), src.process_hints.clone())
                } else {
                    let kind = match sr.record.msg_app_kind.as_str() {
                        "feishu" => MsgAppKind::Feishu,
                        "wechat" => MsgAppKind::WeChat,
                        _ => MsgAppKind::Other,
                    };
                    (kind.display_name().to_string(), kind.default_process_hints())
                };
                if !hints.is_empty() && ledge_win32::window::focus_app_by_process_hints(&hints) {
                    sr.win.set_toast_msg(format!("已切到 {}", label).into());
                    sr.toast_until = Some(Instant::now() + Duration::from_millis(1200));
                } else {
                    sr.win.set_toast_msg("未找到运行中的应用窗口".into());
                    sr.toast_until = Some(Instant::now() + Duration::from_millis(1600));
                }
            });
        }
        {
            let c = core.clone();
            let sid = sticky_id.clone();
            win.on_open_file(move || {
                let mut st = c.borrow_mut();
                let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) else {
                    return;
                };
                if let Err(e) = ledge_win32::files::open_file_default(&sr.record.file_path) {
                    sr.win.set_toast_msg(e.to_string().into());
                    sr.toast_until = Some(Instant::now() + Duration::from_millis(1800));
                }
            });
        }
        {
            let c = core.clone();
            let sid = sticky_id.clone();
            win.on_reveal_file(move || {
                let mut st = c.borrow_mut();
                let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) else {
                    return;
                };
                if let Err(e) = ledge_win32::files::reveal_file_in_explorer(&sr.record.file_path) {
                    sr.win.set_toast_msg(e.to_string().into());
                    sr.toast_until = Some(Instant::now() + Duration::from_millis(1800));
                }
            });
        }
        {
            let c = core.clone();
            let sid = sticky_id.clone();
            win.on_drag_file_out(move || {
                let path = {
                    let st = c.borrow();
                    st.stickies
                        .iter()
                        .find(|s| s.record.id == sid)
                        .map(|s| s.record.file_path.clone())
                        .unwrap_or_default()
                };
                if path.is_empty() {
                    return;
                }
                let outcome = ledge_win32::files::start_smart_file_drag(&path, false);
                if matches!(outcome, ledge_win32::files::SmartFileDragOutcome::DroppedExternal) {
                    let mut st = c.borrow_mut();
                    if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == sid) {
                        sr.win.set_toast_msg("已发送文件".into());
                        sr.toast_until = Some(Instant::now() + Duration::from_millis(1400));
                    }
                }
            });
        }
        win.window().on_close_requested(move || {
            close_fn2();
            slint::CloseRequestResponse::HideWindow
        });
    }

    // If popped from warm pool, position at target coords BEFORE show() so it pops in instantaneously (<10ms)!
    let pre_hwnd = if from_pool {
        extract_hwnd(&win.window()).unwrap_or(0)
    } else {
        0
    };
    if pre_hwnd != 0 {
        let scale = ledge_win32::window::window_scale_factor(pre_hwnd);
        let folded_h = ((if record.guardian_key.is_some() { 80.0 } else { 46.0 }) * scale).round() as i32;
        let target_h = if record.folded { folded_h } else { record.height };
        if live_drag {
            if let Some((cx, cy)) = ledge_win32::window::get_cursor_pos() {
                let g_offset = if record.guardian_key.is_some() { 54.0 } else { 20.0 };
                record.x = cx - record.width / 2;
                record.y = (cy - (g_offset * scale).round() as i32).max(0);
            }
        }
        ledge_win32::window::set_window_pos_size(pre_hwnd, record.x, record.y, record.width, target_h);
        ledge_win32::window::set_dwm_transitions_disabled(pre_hwnd, false);
    }

    let _ = win.show();
    core.borrow()
        .creating_sticky_flag
        .store(false, Ordering::Release);
    let hwnd = if pre_hwnd != 0 {
        pre_hwnd
    } else {
        extract_hwnd(&win.window()).unwrap_or(0)
    };

    let mut bounds_applied = false;
    let mut pending_live_drag = live_drag;
    if hwnd != 0 {
        ledge_win32::window::apply_sticky_styles(hwnd, true);
        if from_pool {
            let scale = ledge_win32::window::window_scale_factor(hwnd);
            let folded_h = ((if record.guardian_key.is_some() { 80.0 } else { 46.0 }) * scale).round() as i32;
            let target_h = if record.folded { folded_h } else { record.height };
            ledge_win32::window::set_window_pos_size(hwnd, record.x, record.y, record.width, target_h);
            bounds_applied = true;
            if live_drag {
                pending_live_drag = false;
                if ledge_win32::window::is_primary_button_down() {
                    let (flag, tx) = {
                        let st = core.borrow();
                        (st.is_sticky_dragging.clone(), st.tx.clone())
                    };
                    let sid_bg = record.id.clone();
                    let _ = std::thread::Builder::new()
                        .name("ledge-sticky-drag".into())
                        .spawn(move || {
                            let bounds = ledge_win32::window::run_window_drag(hwnd);
                            flag.store(false, Ordering::Release);
                            if let Some((x, y, w, h)) = bounds {
                                let _ = tx.send(AppMsg::StickyBoundsUpdated {
                                    id: sid_bg,
                                    x,
                                    y,
                                    w,
                                    h,
                                });
                            }
                        });
                } else {
                    core.borrow()
                        .is_sticky_dragging
                        .store(false, Ordering::Release);
                }
            }
        }
    }

    let expanded_h = record.height.max(100);
    let mut st = core.borrow_mut();
    if !live_drag {
        st.is_sticky_dragging.store(false, Ordering::Release);
    }
    if st.spare_sticky.is_none() {
        st.refill_spare_sticky_at = Some(Instant::now() + Duration::from_millis(3500));
    }
    bench_log(&format!(
        "spawn_desktop_sticky(from_pool={}, is_image={}) = {:.1}ms",
        from_pool,
        record.is_image,
        t_spawn.elapsed().as_secs_f64() * 1000.0
    ));
    st.stickies.push(StickyRuntime {
        record,
        win,
        hwnd,
        expanded_h,
        toast_until: None,
        guardian_happy_until: None,
        guardian_buddy_until: None,
        guardian_buddy_flip: None,
        guardian_last_flip: false,
        bounds_applied,
        pending_live_drag,
        base_rgba: init_rgba,
        preview_base: init_pm,
        preview_work: None,
        annotations: Vec::new(),
        annot_draft: None,
        annot_mode: false,
        annot_tool: AnnotTool::Rect,
        annot_color: 0,
        annot_next_step: 1,
        annot_last_render: Instant::now() - Duration::from_secs(1),
    });
    if let Some(isl) = island_weak.upgrade() {
        isl.set_desktop_sticky_count(st.stickies.len() as i32);
    }
    if persist_now {
        save_stickies_to_disk(&st);
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticky_size_scales_smoothly_with_byte_count_and_layout() {
        // Tiny 10-byte token -> compact small card
        let (w_tiny, h_tiny) = compute_sticky_logical_size(false, "1796027312", 10, 0, 0);
        assert!(w_tiny <= 265.0 && h_tiny <= 120.0, "tiny got {w_tiny}x{h_tiny}");

        // Medium ~300B paragraph -> larger than tiny
        let med = "这是一段用于测试桌面贴片根据字节大小自动调整窗口尺寸的中等长度文本。".repeat(3);
        let (w_med, h_med) = compute_sticky_logical_size(false, &med, med.len(), 0, 0);
        assert!(w_med > w_tiny && h_med > h_tiny, "med got {w_med}x{h_med}");

        // Large 16KB JSON -> spacious card up to max bounds
        let big_preview = "{\n  \"key\": \"value\"\n}\n".repeat(40);
        let (w_big, h_big) = compute_sticky_logical_size(false, &big_preview, 16_384, 0, 0);
        assert!(w_big > w_med && h_big > h_med, "big got {w_big}x{h_big}");
        assert!(w_big <= 620.0 && h_big <= 520.0);

        // Wide vs portrait images adapt to aspect ratio
        let (w_wide, h_wide) = compute_sticky_logical_size(true, "", 0, 1200, 300);
        let (w_tall, h_tall) = compute_sticky_logical_size(true, "", 0, 400, 900);
        assert!(w_wide > w_tall && h_tall > h_wide);
    }
}
