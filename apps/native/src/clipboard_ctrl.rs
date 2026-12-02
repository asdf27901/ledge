use crate::chibi_engine::{pixmap_to_slint_image, rgba_to_premul_pixmap};
use crate::hotkey::format_hotkey_display;
use crate::island_ctrl::{notify_island, set_island_expanded, show_chibi_bubble, update_pill_widgets};
use crate::state::{format_age, format_compact_size, kind_label, AppCore, AppMsg, QueueEntry};
use crate::{ClipRow, IslandWindow, QuickCmdRow, StashRow};

use ledge_core::ClipKind;
use ledge_storage::LedgeDb;
use ledge_win32::clipboard::CapturedClip;
use ledge_win32::paste::PasteTracker;
use slint::{Image, ModelRc, VecModel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) fn sync_queue_to_island(st: &AppCore, island: &IslandWindow) {
    island.set_queue_mode(st.settings.queue_mode);
    island.set_queue_count(st.paste_queue.len() as i32);
    island.set_queue_hotkey_display(format_hotkey_display(&st.settings.queue_hotkey).into());
    if let Some(sw) = &st.settings_win {
        sw.set_queue_count(st.paste_queue.len() as i32);
    }
    let summary = st
        .paste_queue
        .iter()
        .take(3)
        .enumerate()
        .map(|(i, e)| {
            let short: String = e.title.chars().take(12).collect();
            if e.title.chars().count() > 12 {
                format!("#{} {}…", i + 1, short)
            } else {
                format!("#{} {}", i + 1, short)
            }
        })
        .collect::<Vec<_>>()
        .join(" → ");
    island.set_queue_summary(summary.into());
}

pub(crate) fn copy_and_enqueue_selection(st: &mut AppCore, island: &IslandWindow) {
    // If Ledge's own clipboard panel is focused, enqueue the currently selected clip directly
    if st.target_expanded
        && island.get_active_tab() == 0
        && !st.selected_clip_id.is_empty()
        && st.island_hwnd != 0
        && ledge_win32::window::is_foreground_window(st.island_hwnd)
    {
        if let Some(clip) = st
            .clips
            .iter()
            .find(|x| x.id == st.selected_clip_id)
            .cloned()
        {
            st.paste_queue.push_back(QueueEntry {
                clip_id: clip.id,
                title: clip.title.clone(),
                is_image: clip.kind == ClipKind::Image,
            });
            if st.paste_queue.len() > 30 {
                st.paste_queue.pop_front();
            }
            sync_queue_to_island(st, island);
            let q_len = st.paste_queue.len();
            notify_island(st, island, format!("已入队 · 队列共 {} 项", q_len));
            return;
        }
    }

    st.suppress_clip_drawer_until = Some(Instant::now() + Duration::from_millis(850));
    let db = st.db.clone();
    let max_hist = st.settings.max_history;
    let tx = st.tx.clone();
    let _ = std::thread::Builder::new()
        .name("ledge-queue-copy".into())
        .spawn(move || match ledge_win32::paste::copy_from_foreground() {
            Ok(true) => {
                if let Some(captured) = ledge_win32::clipboard::read_current_clipboard() {
                    let saved = match db.lock() {
                        Ok(mut d) => match captured {
                            CapturedClip::Text { text, source_app } => {
                                d.upsert_text_clip(&text, &source_app, max_hist).ok()
                            }
                            CapturedClip::Image {
                                png_bytes,
                                width,
                                height,
                                source_app,
                            } => d
                                .upsert_image_clip(&png_bytes, width, height, &source_app, max_hist)
                                .ok(),
                        },
                        Err(_) => None,
                    };
                    if let Some(item) = saved {
                        let _ = tx.send(AppMsg::QueueEnqueued(item));
                        return;
                    }
                }
                let _ = tx.send(AppMsg::QueuePasted("未能读取粘贴板内容".into()));
            }
            Ok(false) => {
                let _ = tx.send(AppMsg::QueuePasted("请先选中内容再入队".into()));
            }
            Err(e) => {
                let _ = tx.send(AppMsg::QueuePasted(e.to_string()));
            }
        });
}

pub(crate) fn paste_queue_next(st: &mut AppCore, island: &IslandWindow) {
    let Some(entry) = st.paste_queue.pop_front() else {
        if !st.target_expanded {
            if st
                .drawer
                .as_ref()
                .map(|d| d.kind == "clip")
                .unwrap_or(false)
            {
                st.drawer = None;
                st.drawer_hovered = false;
                island.set_drawer_visible(false);
            }
            show_chibi_bubble(st, island, "队列为空", 1400);
        } else {
            notify_island(st, island, "队列为空");
        }
        return;
    };
    let remaining = st.paste_queue.len();
    sync_queue_to_island(st, island);
    if st.target_expanded {
        set_island_expanded(st, island, false, false);
    }

    let db = st.db.clone();
    let tracker = st.paste_tracker.clone();
    let tx = st.tx.clone();
    let clip_id = entry.clip_id;
    let is_image = entry.is_image;
    let title = entry.title;
    let _ = std::thread::Builder::new()
        .name("ledge-queue-paste".into())
        .spawn(move || {
            let wrote = if is_image {
                db.lock()
                    .ok()
                    .and_then(|d| d.read_image_bytes(&clip_id).ok())
                    .and_then(|b| ledge_win32::clipboard::write_image_clipboard(&b).ok())
                    .is_some()
            } else {
                db.lock()
                    .ok()
                    .and_then(|d| d.get_clip_full_text(&clip_id).ok().flatten())
                    .and_then(|txt| ledge_win32::clipboard::write_text_clipboard(&txt).ok())
                    .is_some()
            };
            if wrote {
                let pasted_ok = tracker.paste_into_last_target().is_ok();
                let short_title: String = title.chars().take(14).collect();
                let msg = if !pasted_ok {
                    format!("已复制 {}，请手动粘贴", short_title)
                } else if remaining == 0 {
                    format!("已粘出 {} · 队列已全部粘完", short_title)
                } else {
                    format!("已粘出 {} · 剩 {} 项", short_title, remaining)
                };
                let _ = tx.send(AppMsg::QueuePasted(msg));
            }
        });
}


pub(crate) fn clip_list_limit(max_history: usize) -> usize {
    (max_history.clamp(30, 2000) + 50).min(240)
}

pub(crate) fn format_clip_storage_summary(unpinned: usize, pinned: usize) -> String {
    if pinned > 0 {
        format!(
            "当前已存 {} 条普通记录 · 置顶 {} 条不计入上限，超限自动清理最早记录与图片缓存",
            unpinned, pinned
        )
    } else {
        format!(
            "当前已存 {} 条记录 · 超限自动清理最早记录与图片缓存，置顶记录不计入上限",
            unpinned
        )
    }
}

pub(crate) fn sync_clip_counts(st: &AppCore, island: &IslandWindow) {
    let (unpinned, pinned) = st
        .db
        .lock()
        .ok()
        .and_then(|d| d.clip_counts().ok())
        .unwrap_or((st.clips.len(), 0));
    island.set_clip_unpinned_count(unpinned as i32);
    island.set_clip_pinned_count(pinned as i32);
    island.set_clip_max_history(st.settings.max_history.clamp(30, 2000) as i32);
    if let Some(sw) = &st.settings_win {
        sw.set_stored_clip_summary(format_clip_storage_summary(unpinned, pinned).into());
    }
}

pub(crate) fn refresh_clips(st: &mut AppCore, island: &IslandWindow) {
    let q = island.get_clip_query().to_string();
    let limit = clip_list_limit(st.settings.max_history);
    if crate::command_palette::sync_palette_to_island(st, island, &q) {
        if let Ok(d) = st.db.lock() {
            st.clips = d.list_clips("", "all", limit).unwrap_or_default();
        }
        sync_clip_counts(st, island);
        update_pill_widgets(st, island);
        return;
    }
    if let Ok(d) = st.db.lock() {
        st.clips = d.list_clips(&q, "all", limit).unwrap_or_default();
    }
    push_clips_to_island(st, island);
    update_pill_widgets(st, island);
}

pub(crate) fn push_clips_to_island(st: &AppCore, island: &IslandWindow) {
    let rows: Vec<ClipRow> = st
        .clips
        .iter()
        .map(|c| ClipRow {
            id: c.id.clone().into(),
            kind: c.kind.as_str().into(),
            kind_label: kind_label(c.kind).into(),
            title: c.title.clone().into(),
            preview: c.preview.replace(['\r', '\n'], " ").into(),
            source_app: c.source_app.clone().into(),
            age: format_age(c.copied_at).into(),
            pinned: c.is_pinned(),
            is_json: c.kind == ClipKind::Json,
            is_image: c.kind == ClipKind::Image,
        })
        .collect();
    island.set_clips(ModelRc::new(VecModel::from(rows)));
    sync_clip_counts(st, island);
}

pub(crate) const MAX_DISPLAY_CHARS: usize = 12_000;

pub(crate) fn cap_display_text(text: &str, full_len: usize) -> String {
    let char_count = text.chars().count();
    let total = full_len.max(text.len());
    if char_count <= MAX_DISPLAY_CHARS && full_len <= MAX_DISPLAY_CHARS {
        return text.to_string();
    }
    let truncated: String = text.chars().take(MAX_DISPLAY_CHARS).collect();
    format!(
        "{}\n\n… 全文共 {}，复制或粘贴将输出完整内容",
        truncated,
        format_compact_size(total)
    )
}

pub(crate) fn select_clip_detail(st: &mut AppCore, island: &IslandWindow, id: &str) {
    st.selected_clip_id = id.to_string();
    let item = st.clips.iter().find(|c| c.id == id).cloned();
    let Some(c) = item else {
        island.set_selected_clip_id("".into());
        return;
    };
    island.set_selected_clip_id(c.id.clone().into());
    island.set_selected_clip_title(c.title.clone().into());
    island.set_selected_clip_meta(
        format!("{} · {} · {}", c.source_app, format_age(c.copied_at), kind_label(c.kind)).into(),
    );
    island.set_selected_clip_pinned(c.is_pinned());
    let is_escaped_json = if c.kind != ClipKind::Image && c.kind != ClipKind::Json {
        let preview_raw = c.text.as_deref().unwrap_or(c.preview.as_str());
        if preview_raw.contains("\\\"") || preview_raw.trim_start().starts_with('"') {
            if c.text_len > 12_000 && c.text_len <= 2_000_000 {
                st.db
                    .lock()
                    .ok()
                    .and_then(|d| d.get_clip_full_text(&c.id).ok().flatten())
                    .map(|full| ledge_core::unescape_escaped_json(&full).is_some())
                    .unwrap_or(false)
            } else {
                ledge_core::unescape_escaped_json(preview_raw).is_some()
            }
        } else {
            false
        }
    } else {
        false
    };
    island.set_selected_clip_is_json(c.kind == ClipKind::Json || is_escaped_json);
    island.set_selected_clip_json_label(
        if is_escaped_json {
            "反转义 JSON"
        } else {
            "JSON 检索"
        }
        .into(),
    );
    island.set_selected_clip_is_image(c.kind == ClipKind::Image);

    if c.kind == ClipKind::Image {
        let img = st
            .db
            .lock()
            .ok()
            .and_then(|d| d.read_image_bytes(&c.id).ok())
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .map(|dyn_img| {
                let rgba = dyn_img.to_rgba8();
                rgba_to_premul_pixmap(rgba.width(), rgba.height(), rgba.as_raw())
                    .map(|pm| pixmap_to_slint_image(&pm))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        island.set_selected_clip_image(img);
        island.set_selected_clip_text("".into());
    } else {
        let raw = c.text.as_deref().unwrap_or(c.preview.as_str());
        let txt = cap_display_text(raw, c.text_len);
        island.set_selected_clip_text(txt.into());
        island.set_selected_clip_image(Image::default());
    }
}

pub(crate) fn push_stash_to_island(st: &AppCore, island: &IslandWindow) {
    let valid_cnt = st.stash_files.iter().filter(|f| f.exists).count() as i32;
    let rows: Vec<StashRow> = st
        .stash_files
        .iter()
        .map(|f| StashRow {
            id: f.id.clone().into(),
            name: f.name.clone().into(),
            path: f.path.clone().into(),
            size_label: format_compact_size(f.size_bytes as usize).into(),
            exists: f.exists,
        })
        .collect();
    island.set_stash_files(ModelRc::new(VecModel::from(rows)));
    island.set_valid_stash_count(valid_cnt);
}


pub(crate) fn push_quick_cmds_to_island(st: &AppCore, island: &IslandWindow) {
    let rows: Vec<QuickCmdRow> = st
        .quick_cmds
        .iter()
        .map(|c| QuickCmdRow {
            id: c.id.clone().into(),
            name: c.name.clone().into(),
            description: c.description.clone().into(),
            command: c.command.clone().into(),
            kind: c.kind.clone().into(),
            enabled: c.enabled,
        })
        .collect();
    island.set_quick_cmds(ModelRc::new(VecModel::from(rows)));
}


pub(crate) fn paste_clip_and_maybe_collapse(
    st: &mut AppCore,
    island: &IslandWindow,
    id: &str,
    copy_only: bool,
) {
    if !copy_only && !st.settings.keep_open_after_paste {
        // Start collapsing cleanly right as we paste so focus returns smoothly to the target app!
        set_island_expanded(st, island, false, false);
    }
    let db = st.db.clone();
    let tracker = st.paste_tracker.clone();
    let tx = st.tx.clone();
    let clip_id = id.to_string();
    let _ = std::thread::Builder::new()
        .name("ledge-clip-paste".into())
        .spawn(move || {
            let msg = paste_or_copy_clip_bg(&db, &tracker, &clip_id, copy_only);
            let _ = tx.send(AppMsg::IslandToast(msg));
        });
}

pub(crate) fn paste_or_copy_clip(st: &AppCore, id: &str, copy_only: bool) -> String {
    paste_or_copy_clip_bg(&st.db, &st.paste_tracker, id, copy_only)
}

pub(crate) fn paste_or_copy_clip_bg(
    db: &Arc<Mutex<LedgeDb>>,
    paste_tracker: &Arc<PasteTracker>,
    id: &str,
    copy_only: bool,
) -> String {
    let clip = db
        .lock()
        .ok()
        .and_then(|d| d.get_clip(id).ok().flatten());
    let Some(c) = clip else {
        return "记录不存在".into();
    };
    let write_res = if c.kind == ClipKind::Image {
        db.lock()
            .ok()
            .and_then(|d| d.read_image_bytes(id).ok())
            .ok_or_else(|| "无法读取图片".to_string())
            .and_then(|b| ledge_win32::clipboard::write_image_clipboard(&b).map_err(|e| e.to_string()))
    } else {
        let full = db
            .lock()
            .ok()
            .and_then(|d| d.get_clip_full_text(id).ok().flatten())
            .or(c.text)
            .unwrap_or(c.preview);
        ledge_win32::clipboard::write_text_clipboard(&full).map_err(|e| e.to_string())
    };
    if let Err(e) = write_res {
        return e;
    }
    if copy_only {
        "已复制到粘贴板".into()
    } else {
        paste_tracker
            .paste_into_last_target()
            .unwrap_or_else(|_| "已复制到粘贴板".into())
    }
}

/* ================= FLOATING DESKTOP STICKY NOTES ================= */

