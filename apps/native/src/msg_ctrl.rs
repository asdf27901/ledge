use crate::chibi_engine::{hex_color, ChibiEvent};
use crate::island_ctrl::{
    dismiss_drawer, island_burst_origin, show_chibi_bubble, show_drawer_full, update_pill_widgets,
};
use crate::state::AppCore;
use crate::sticky_mgr::{pick_guardian_key_for_index, spawn_desktop_sticky};
use crate::{IslandWindow, MessageRow, UnreadAppBadge};

use chrono::{Local, TimeZone};
use ledge_core::{privacy_disguise_line, DesktopStickyRecord, IncomingMessage, MsgAppKind};
use slint::{Color, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub(crate) fn accent_hex_to_slint_color(hex: &str) -> Color {
    let c = hex_color(if hex.trim().is_empty() { "#0ea5e9" } else { hex });
    Color::from_rgb_u8(
        (c.red() * 255.0).round() as u8,
        (c.green() * 255.0).round() as u8,
        (c.blue() * 255.0).round() as u8,
    )
}

fn format_msg_hms(unix_secs: i64) -> String {
    Local
        .timestamp_opt(unix_secs, 0)
        .single()
        .map(|dt| dt.format("%H:%M").to_string())
        .unwrap_or_else(|| Local::now().format("%H:%M").to_string())
}

fn increment_unread(st: &mut AppCore, app_id: &str) {
    let e = st.unread_by_app.entry(app_id.to_string()).or_insert(0);
    *e = e.saturating_add(1).min(99);
}

fn decrement_unread(st: &mut AppCore, app_id: &str) {
    if let Some(e) = st.unread_by_app.get_mut(app_id) {
        *e = e.saturating_sub(1);
        if *e == 0 {
            st.unread_by_app.remove(app_id);
        }
    }
}

fn process_name_to_source_id(st: &AppCore, proc_name: &str) -> Option<String> {
    let sources = st.settings.messaging.resolved_sources();
    for s in sources {
        if s.matches_process(proc_name) {
            return Some(s.id);
        }
    }
    None
}

pub(crate) fn clear_app_badge_only(st: &mut AppCore, island: &IslandWindow, app_id: &str) {
    st.unread_by_app.remove(app_id);
    update_pill_widgets(st, island);
}

pub(crate) fn clear_app_unread(st: &mut AppCore, island: &IslandWindow, app_id: &str) {
    let changed_cnt = st.unread_by_app.remove(app_id).unwrap_or(0) > 0;

    let prev_parked = st.parked_messages.len();
    st.parked_messages.retain(|m| m.resolved_app_id() != app_id);
    let parked_changed = st.parked_messages.len() != prev_parked;

    // Scheme A (Pure To-Do Inbox): once user switches to that app, clear all messages for that app!
    let prev_recent = st.recent_messages.len();
    st.recent_messages.retain(|m| m.resolved_app_id() != app_id);
    let recent_changed = st.recent_messages.len() != prev_recent;

    // Auto-dismiss an open message banner for this app
    if st
        .active_msg_notice
        .as_ref()
        .map(|m| m.resolved_app_id() == app_id)
        .unwrap_or(false)
    {
        dismiss_drawer(st, island);
    }

    if recent_changed {
        push_recent_messages_to_island(st, island);
    } else if changed_cnt || parked_changed {
        update_pill_widgets(st, island);
    }
}

pub(crate) fn clear_all_unread(st: &mut AppCore, island: &IslandWindow) {
    st.unread_by_app.clear();
    st.parked_messages.clear();
    update_pill_widgets(st, island);
}

pub(crate) fn on_foreground_app_changed(
    st: &mut AppCore,
    island: &IslandWindow,
    proc_name: &str,
) {
    if let Some(app_id) = process_name_to_source_id(st, proc_name) {
        clear_app_unread(st, island, &app_id);
    }
}

pub(crate) fn delete_recent_message(st: &mut AppCore, island: &IslandWindow, msg_id: &str) {
    if let Some(pos) = st.recent_messages.iter().position(|m| m.id == msg_id) {
        let removed = st.recent_messages.remove(pos);
        decrement_unread(st, removed.resolved_app_id());
        push_recent_messages_to_island(st, island);
    }
}

pub(crate) fn push_recent_messages_to_island(st: &mut AppCore, island: &IslandWindow) {
    let privacy = st.settings.messaging.privacy_mode;
    let items = st.recent_messages.clone();
    let rows: Vec<MessageRow> = items
        .iter()
        .map(|m| {
            let app_id = m.resolved_app_id().to_string();
            let accent_hex = if m.accent_hex.is_empty() {
                match m.app_kind {
                    MsgAppKind::WeChat => "#10b981",
                    _ => "#0ea5e9",
                }
            } else {
                m.accent_hex.as_str()
            };
            let hints = if m.process_hints.is_empty() {
                m.app_kind.default_process_hints()
            } else {
                m.process_hints.clone()
            };
            let (app_icon, has_icon) =
                st.chibi
                    .source_icon_slint_image(&app_id, &hints, accent_hex);
            let (sender, body) = if privacy {
                (
                    if m.is_vip {
                        "重要联系人".to_string()
                    } else {
                        "神秘联系人".to_string()
                    },
                    privacy_disguise_line(m.app_kind, m.is_vip, m.merged_count).to_string(),
                )
            } else {
                (
                    if m.sender.is_empty() {
                        m.app_name.clone()
                    } else {
                        m.sender.clone()
                    },
                    if m.body.is_empty() {
                        "新消息".to_string()
                    } else {
                        m.body.clone()
                    },
                )
            };
            MessageRow {
                id: m.id.clone().into(),
                app_id: app_id.into(),
                app_kind: m.app_kind.as_str().into(),
                app_name: m.app_name.clone().into(),
                app_icon,
                has_icon,
                accent_color: accent_hex_to_slint_color(accent_hex),
                sender: sender.into(),
                body: body.into(),
                time_label: format_msg_hms(m.received_at).into(),
                is_vip: m.is_vip,
                merged_count: m.merged_count as i32,
            }
        })
        .collect();
    // Build dynamic filter pills for Message Center from distinct apps present in recent messages
    let mut filter_apps: Vec<UnreadAppBadge> = Vec::new();
    let mut seen_apps = std::collections::HashSet::new();
    for r in &rows {
        let aid = r.app_id.to_string();
        if seen_apps.insert(aid) {
            filter_apps.push(UnreadAppBadge {
                app_id: r.app_id.clone(),
                app_name: r.app_name.clone(),
                count: 1,
                icon: r.app_icon.clone(),
                has_icon: r.has_icon,
                accent_color: r.accent_color,
            });
        }
    }
    island.set_msg_filter_apps(ModelRc::new(VecModel::from(filter_apps)));
    island.set_recent_messages(ModelRc::new(VecModel::from(rows)));
    update_pill_widgets(st, island);
}

fn msg_drawer_kind(st: &AppCore, msg: &IncomingMessage) -> &'static str {
    let spam_th = st.settings.messaging.spam_fold_threshold.max(2) as u32;
    if msg.is_vip {
        "msg-vip"
    } else if msg.merged_count >= spam_th {
        "msg-spam"
    } else if msg.app_kind == MsgAppKind::WeChat {
        "msg-wechat"
    } else {
        "msg-feishu"
    }
}

fn format_msg_drawer_texts(
    st: &AppCore,
    msg: &IncomingMessage,
    revealed: bool,
    has_app_icon: bool,
) -> (String, String, String) {
    let spam_th = st.settings.messaging.spam_fold_threshold.max(2) as u32;
    let masked = st.settings.messaging.privacy_mode && !revealed;

    let side_icon = if msg.is_vip {
        "VIP!".to_string()
    } else if msg.merged_count >= spam_th {
        format!("+{}", msg.merged_count)
    } else {
        msg.app_name.chars().take(2).collect()
    };

    if masked {
        let disguise = privacy_disguise_line(msg.app_kind, msg.is_vip, msg.merged_count);
        let top = if has_app_icon {
            disguise.to_string()
        } else {
            format!("{} · {}", msg.app_name, disguise)
        };
        let side_title = if msg.is_vip {
            "紧急密函".into()
        } else {
            "悄悄话".into()
        };
        return (top, side_icon, side_title);
    }

    let sender_disp = if msg.sender.is_empty() {
        if has_app_icon {
            "新消息"
        } else {
            msg.app_name.as_str()
        }
    } else {
        msg.sender.as_str()
    };
    let core_text = if msg.merged_count >= spam_th {
        if msg.body.is_empty() {
            format!("{} (+{} 条)", sender_disp, msg.merged_count)
        } else {
            format!("{} (+{})：{}", sender_disp, msg.merged_count, msg.body)
        }
    } else if msg.body.is_empty() {
        if sender_disp == "新消息" {
            "收到新消息".to_string()
        } else {
            format!("{} 发来新消息", sender_disp)
        }
    } else if sender_disp == "新消息" && msg.body == "收到新消息" {
        "收到新消息".to_string()
    } else {
        format!("{}：{}", sender_disp, msg.body)
    };
    let top = if has_app_icon {
        core_text
    } else {
        format!("{} · {}", msg.app_name, core_text)
    };

    let short_sender: String = sender_disp
        .rsplit('·')
        .next()
        .unwrap_or(sender_disp)
        .trim()
        .chars()
        .take(5)
        .collect();
    (top, side_icon, short_sender)
}

pub(crate) fn sync_active_msg_drawer_text(st: &AppCore, island: &IslandWindow) {
    let Some(msg) = &st.active_msg_notice else {
        return;
    };
    let revealed = !st.settings.messaging.privacy_mode || st.msg_privacy_peeking;
    let has_icon = island.get_drawer_msg_has_icon();
    let (top_lbl, side_icon, side_title) = format_msg_drawer_texts(st, msg, revealed, has_icon);
    island.set_drawer_label(top_lbl.into());
    island.set_side_drawer_icon(side_icon.into());
    island.set_side_drawer_title(side_title.into());
}

pub(crate) fn present_message_on_island(
    st: &mut AppCore,
    island: &IslandWindow,
    msg: IncomingMessage,
) {
    let now = Instant::now();
    // Preserve active typing combo streak cleanly while full-squad comedy animation runs!
    st.typing_rhythm
        .freeze_decay(now, Duration::from_millis(3200));

    let app_id = msg.resolved_app_id().to_string();
    let accent_hex = if msg.accent_hex.is_empty() {
        match msg.app_kind {
            MsgAppKind::WeChat => "#10b981",
            _ => "#0ea5e9",
        }
    } else {
        msg.accent_hex.as_str()
    };
    let hints = if msg.process_hints.is_empty() {
        msg.app_kind.default_process_hints()
    } else {
        msg.process_hints.clone()
    };

    let spam_th = st.settings.messaging.spam_fold_threshold.max(2) as u32;
    let (ev, burst_hex, burst_n) = if msg.is_vip {
        (ChibiEvent::MailVip, "#f43f5e", 18)
    } else if msg.merged_count >= spam_th {
        (ChibiEvent::MailSpam, "#f59e0b", 16)
    } else if msg.app_kind == MsgAppKind::WeChat {
        (ChibiEvent::MailWeChat, "#10b981", 12)
    } else {
        (ChibiEvent::MailFeishu, accent_hex, 12)
    };

    st.chibi
        .set_mail_hold_source(Some(ev), msg.app_kind, &app_id, &hints, accent_hex);
    let (icon_img, has_icon) = st
        .chibi
        .source_icon_slint_image(&app_id, &hints, accent_hex);

    let (bx, by) = island_burst_origin(island);
    st.outer_fx.trigger_event_burst(bx, by, burst_hex, burst_n);

    st.chibi_bubble_until = None;
    island.set_chibi_bubble("".into());

    let kind = msg_drawer_kind(st, &msg);
    st.active_msg_notice = Some(msg.clone());
    st.msg_privacy_peeking = false;
    st.msg_hover_since = None;
    island.set_drawer_msg_app(app_id.into());
    island.set_drawer_msg_icon(icon_img);
    island.set_drawer_msg_has_icon(has_icon);
    island.set_drawer_msg_accent(accent_hex_to_slint_color(accent_hex));

    let (top_lbl, side_icon, side_title) =
        format_msg_drawer_texts(st, &msg, !st.settings.messaging.privacy_mode, has_icon);
    // Clean 2-button Top strip: only [打开] and [×] — drag the strip out directly to pin to desktop!
    show_drawer_full(
        st,
        island,
        kind,
        msg.id.clone(),
        top_lbl,
        "打开",
        "",
        &msg.id,
        &msg.app_name,
        "",
    );
    island.set_side_drawer_icon(side_icon.into());
    island.set_side_drawer_title(side_title.into());
    island.set_side_drawer_sub("打开".into());
}

pub(crate) fn handle_incoming_message(
    st: &mut AppCore,
    island: &IslandWindow,
    mut msg: IncomingMessage,
    force_demo: bool,
) {
    if msg.app_id.trim().is_empty() {
        msg.app_id = msg.app_kind.as_str().to_string();
    }
    if !force_demo && !st.settings.messaging.enabled {
        return;
    }

    let app_id = msg.resolved_app_id().to_string();
    if !force_demo {
        let sources = st.settings.messaging.resolved_sources();
        if let Some(src) = sources.iter().find(|s| s.id == app_id) {
            if !src.enabled {
                return;
            }
            if msg.accent_hex.is_empty() {
                msg.accent_hex = src.effective_accent_hex().to_string();
            }
            if msg.process_hints.is_empty() {
                msg.process_hints = src.process_hints.clone();
            }
        } else if !st.settings.messaging.watch_other_apps {
            return;
        }
    }

    // Never count or pop notifications for an app the user is ALREADY actively focused inside!
    if !force_demo {
        if let Some(fg) = &st.last_fg_app {
            if process_name_to_source_id(st, &fg.process_name).as_deref() == Some(app_id.as_str()) {
                return;
            }
        }
    }

    if st.settings.messaging.matches_vip(&msg.sender, &msg.body) {
        msg.is_vip = true;
    }

    // Drop redundant generic "收到新消息" fallback if a real rich message for the same app just arrived!
    if !force_demo && msg.is_fallback_flash {
        let has_recent_rich = st.recent_messages.iter().any(|m| {
            m.resolved_app_id() == app_id
                && !m.is_fallback_flash
                && (msg.received_at - m.received_at).abs() <= 6
        });
        if has_recent_rich {
            return;
        }
    }

    // Track rapid spam bursts from the same sender within 18 seconds and fold cleanly
    let now = Instant::now();
    let burst_key = format!("{}:{}", app_id, msg.sender.trim().to_ascii_lowercase());
    let mut folded_count = msg.merged_count.max(1);
    if let Some((cnt, prev_ts)) = st.msg_burst_tracker.get_mut(&burst_key) {
        if now.duration_since(*prev_ts) <= Duration::from_secs(18) {
            *cnt = cnt.saturating_add(1);
            *prev_ts = now;
            folded_count = (*cnt).max(folded_count);
        } else {
            *cnt = folded_count;
            *prev_ts = now;
        }
    } else {
        st.msg_burst_tracker.insert(burst_key, (folded_count, now));
    }
    msg.merged_count = folded_count;

    // If a rich message arrives right after a generic placeholder for the same app, replace in-place
    let mut replaced_placeholder = false;
    if !msg.is_fallback_flash {
        if let Some(pos) = st.recent_messages.iter().position(|m| {
            m.resolved_app_id() == app_id
                && m.is_fallback_flash
                && (msg.received_at - m.received_at).abs() <= 6
        }) {
            st.recent_messages[pos] = msg.clone();
            replaced_placeholder = true;
        }
    }

    // Upsert into lightweight recent messages inbox (dedup rapid burst from same sender)
    if !replaced_placeholder {
        if msg.merged_count >= 2 {
            if let Some(existing) = st
                .recent_messages
                .first_mut()
                .filter(|m| m.resolved_app_id() == app_id && m.sender == msg.sender)
            {
                existing.body = msg.body.clone();
                existing.merged_count = msg.merged_count;
                existing.received_at = msg.received_at;
                existing.is_vip = existing.is_vip || msg.is_vip;
            } else {
                st.recent_messages.insert(0, msg.clone());
            }
        } else {
            st.recent_messages.insert(0, msg.clone());
        }
        st.recent_messages.truncate(20);
        increment_unread(st, &app_id);
    }
    push_recent_messages_to_island(st, island);

    // Helper closure-like queuing into `st.parked_messages` (deduping consecutive msgs from same app+sender)
    let should_park_for_flow = !force_demo
        && st.settings.messaging.flow_shield_on_combo
        && st.typing_rhythm.combo_count >= 15
        && !msg.is_vip;
    let active_is_other_app = !force_demo
        && st.drawer.is_some()
        && st
            .active_msg_notice
            .as_ref()
            .map(|cur| cur.resolved_app_id() != app_id && (!msg.is_vip || cur.is_vip))
            .unwrap_or(false);

    // Queue into `parked_messages` during Flow-Shield OR when another app's banner is already live
    // so simultaneous notifications from multiple apps NEVER silently overwrite each other!
    if should_park_for_flow || active_is_other_app {
        if let Some(existing) = st
            .parked_messages
            .iter_mut()
            .find(|m| m.resolved_app_id() == app_id && m.sender == msg.sender)
        {
            existing.body = msg.body;
            existing.merged_count = existing.merged_count.max(msg.merged_count);
            existing.received_at = msg.received_at;
            existing.is_vip = existing.is_vip || msg.is_vip;
        } else {
            st.parked_messages.push_back(msg);
        }
        update_pill_widgets(st, island);
        return;
    }

    present_message_on_island(st, island, msg);
}

pub(crate) fn tick_messaging(st: &mut AppCore, island: &IslandWindow, now: Instant) {
    // 1. Pop next queued message banner once Flow-Shield is idle and current drawer closes
    let flow_shield_blocking =
        st.settings.messaging.flow_shield_on_combo && st.typing_rhythm.combo_count >= 15;
    if !st.parked_messages.is_empty()
        && !flow_shield_blocking
        && st.drawer.is_none()
        && !st.target_expanded
    {
        if let Some(m) = st.parked_messages.pop_front() {
            present_message_on_island(st, island, m);
            return;
        }
    }

    // 2. Anti-Peep hover peek (0.28s hover anywhere on Top drawer or Side tank reveals real sender/body; mouse-out re-masks immediately!)
    if st.active_msg_notice.is_some() && st.settings.messaging.privacy_mode {
        let hovering = st.drawer_hovered || (!st.target_expanded && st.last_hittest);
        if hovering {
            let since = *st.msg_hover_since.get_or_insert(now);
            if !st.msg_privacy_peeking && now.duration_since(since) >= Duration::from_millis(280) {
                st.msg_privacy_peeking = true;
                sync_active_msg_drawer_text(st, island);
            }
        } else {
            st.msg_hover_since = None;
            if st.msg_privacy_peeking {
                st.msg_privacy_peeking = false;
                sync_active_msg_drawer_text(st, island);
            }
        }
    } else {
        st.msg_hover_since = None;
        st.msg_privacy_peeking = false;
    }
}

fn find_message_by_id(st: &AppCore, msg_id: &str) -> Option<IncomingMessage> {
    if !msg_id.is_empty() {
        if let Some(m) = st.recent_messages.iter().find(|m| m.id == msg_id) {
            return Some(m.clone());
        }
    }
    st.active_msg_notice.clone()
}

pub(crate) fn focus_message_app(st: &mut AppCore, island: &IslandWindow, msg_id: &str) {
    let Some(msg) = find_message_by_id(st, msg_id) else {
        return;
    };
    let app_id = msg.resolved_app_id().to_string();
    let hints = if msg.process_hints.is_empty() {
        st.settings
            .messaging
            .resolved_sources()
            .into_iter()
            .find(|s| s.id == app_id)
            .map(|s| s.process_hints)
            .unwrap_or_else(|| msg.app_kind.default_process_hints())
    } else {
        msg.process_hints.clone()
    };

    dismiss_drawer(st, island);
    clear_app_unread(st, island, &app_id);
    let ok = ledge_win32::window::focus_app_by_process_hints(&hints);
    if !ok {
        show_chibi_bubble(
            st,
            island,
            format!("未找到运行中的 {} 窗口", msg.app_name),
            2000,
        );
    }
}

fn compute_msg_sticky_logical_size(body: &str) -> (f64, f64) {
    let mut max_cols: f64 = 0.0;
    let mut line_cols: Vec<f64> = Vec::new();
    for line in body.lines() {
        let cols: f64 = line
            .chars()
            .map(|ch| if ch.is_ascii() { 0.56 } else { 1.0 })
            .sum();
        if cols > max_cols {
            max_cols = cols;
        }
        line_cols.push(cols);
    }
    if line_cols.is_empty() {
        line_cols.push(10.0);
    }
    let logical_w = (max_cols * 13.5 + 78.0).clamp(328.0, 404.0);
    let chars_per_row = ((logical_w - 64.0) / 13.2).max(16.0);
    let mut wrapped_lines: usize = 0;
    for cols in &line_cols {
        wrapped_lines += ((*cols / chars_per_row).ceil() as usize).max(1);
    }
    let logical_h = (96.0 + wrapped_lines as f64 * 21.0).clamp(148.0, 280.0);
    (logical_w, logical_h)
}

pub(crate) fn pin_message_to_sticky_at(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    msg_id: &str,
    cursor: Option<(i32, i32, bool)>,
) {
    let (record, still_pressed) = {
        let mut st = core.borrow_mut();
        let Some(msg) = find_message_by_id(&st, msg_id) else {
            st.is_sticky_dragging
                .store(false, std::sync::atomic::Ordering::Release);
            return;
        };
        let app_id = msg.resolved_app_id().to_string();
        let accent_hex = if msg.accent_hex.is_empty() {
            match msg.app_kind {
                MsgAppKind::WeChat => "#10b981".to_string(),
                _ => "#0ea5e9".to_string(),
            }
        } else {
            msg.accent_hex.clone()
        };
        let hints = if msg.process_hints.is_empty() {
            msg.app_kind.default_process_hints()
        } else {
            msg.process_hints.clone()
        };
        let (_, has_icon) = st
            .chibi
            .source_icon_slint_image(&app_id, &hints, &accent_hex);

        let base_sender = if msg.sender.is_empty() {
            if has_icon {
                "新消息".to_string()
            } else {
                msg.app_name.clone()
            }
        } else if has_icon {
            msg.sender.clone()
        } else {
            format!("{} · {}", msg.app_name, msg.sender)
        };
        let title = if msg.merged_count > 1 {
            format!("{} (+{})", base_sender, msg.merged_count)
        } else {
            base_sender
        };
        let body = if msg.body.is_empty() {
            "收到新消息".to_string()
        } else {
            msg.body.clone()
        };
        let scale = if st.island_hwnd != 0 {
            ledge_win32::window::window_scale_factor(st.island_hwnd)
        } else {
            1.0
        };
        let (logical_w, logical_h) = compute_msg_sticky_logical_size(&body);
        let idx = st.stickies.len();
        let guardian = if st.settings.sticky_guardian {
            Some(pick_guardian_key_for_index(&st.settings, idx))
        } else {
            None
        };
        let g_extra = if guardian.is_some() {
            (34.0 * scale).round() as i32
        } else {
            0
        };
        let init_w = (logical_w * scale).round() as i32;
        let init_h = (logical_h * scale).round() as i32 + g_extra;
        let (x, y, pressed) = if let Some((cx, cy, sp)) = cursor {
            (
                cx - init_w / 2,
                (cy - (20.0 * scale).round() as i32 - g_extra).max(0),
                sp,
            )
        } else {
            (
                ((160.0 + (idx as f64 % 5.0) * 32.0) * scale).round() as i32,
                ((110.0 + (idx as f64 % 5.0) * 32.0) * scale).round() as i32,
                false,
            )
        };
        let rec = DesktopStickyRecord {
            id: format!("msg-sticky-{}", uuid::Uuid::new_v4().simple()),
            clip_id: String::new(),
            title,
            kind_label: msg.app_name.clone(),
            is_image: false,
            text: body,
            x,
            y,
            width: init_w,
            height: init_h,
            always_on_top: true,
            folded: false,
            opacity_level: 0,
            guardian_key: guardian,
            guardian_pose: st.settings.sticky_guardian_pose % 4,
            msg_app_kind: app_id.clone(),
            msg_time: format_msg_hms(msg.received_at),
            msg_is_vip: msg.is_vip,
            msg_accent_hex: accent_hex,
            file_path: String::new(),
            file_size_label: String::new(),
        };
        if let Some(isl) = island_weak.upgrade() {
            dismiss_drawer(&mut st, &isl);
            decrement_unread(&mut st, &app_id);
            update_pill_widgets(&mut st, &isl);
            st.chibi.trigger_event(ChibiEvent::StickyPinned);
            let (bx, by) = island_burst_origin(&isl);
            st.outer_fx.trigger_event_burst(bx, by, "#38bdf8", 14);
        }
        (rec, pressed)
    };
    spawn_desktop_sticky(core, island_weak, record, None, true, still_pressed);
}

pub(crate) fn clear_recent_messages(st: &mut AppCore, island: &IslandWindow) {
    st.recent_messages.clear();
    st.parked_messages.clear();
    st.unread_by_app.clear();
    push_recent_messages_to_island(st, island);
}

pub(crate) fn simulate_demo_message(st: &mut AppCore, island: &IslandWindow, preset: &str) {
    let now_s = chrono::Utc::now().timestamp();
    st.msg_demo_seq = st.msg_demo_seq.wrapping_add(1);
    let seq = st.msg_demo_seq;
    let id = format!("demo-msg-{}", seq);

    let msg = match preset {
        "wechat" => IncomingMessage {
            id,
            app_kind: MsgAppKind::WeChat,
            app_id: "wechat".into(),
            app_name: "微信".into(),
            process_hints: MsgAppKind::WeChat.default_process_hints(),
            accent_hex: "#10b981".into(),
            sender: "小陈".into(),
            body: "下班去吃潮汕牛肉火锅不？我先拿号啦".into(),
            is_vip: false,
            merged_count: 1,
            received_at: now_s,
            is_fallback_flash: false,
        },
        "vip" => IncomingMessage {
            id,
            app_kind: MsgAppKind::Feishu,
            app_id: "feishu".into(),
            app_name: "飞书".into(),
            process_hints: MsgAppKind::Feishu.default_process_hints(),
            accent_hex: "#0ea5e9".into(),
            sender: "技术总监".into(),
            body: "@你 线上推荐服务 QPS 突增，方便看下监控吗？".into(),
            is_vip: true,
            merged_count: 1,
            received_at: now_s,
            is_fallback_flash: false,
        },
        "spam" => IncomingMessage {
            id,
            app_kind: MsgAppKind::Feishu,
            app_id: "feishu".into(),
            app_name: "飞书".into(),
            process_hints: MsgAppKind::Feishu.default_process_hints(),
            accent_hex: "#0ea5e9".into(),
            sender: "研发大群".into(),
            body: "奶茶拼单快上车！大家刷屏太猛啦".into(),
            is_vip: false,
            merged_count: st.settings.messaging.spam_fold_threshold.max(4) as u32 + 2,
            received_at: now_s,
            is_fallback_flash: false,
        },
        _ => IncomingMessage {
            id,
            app_kind: MsgAppKind::Feishu,
            app_id: "feishu".into(),
            app_name: "飞书".into(),
            process_hints: MsgAppKind::Feishu.default_process_hints(),
            accent_hex: "#0ea5e9".into(),
            sender: "产品 · 林林".into(),
            body: "今晚 8 点前帮我确认下推荐接口字段~".into(),
            is_vip: false,
            merged_count: 1,
            received_at: now_s,
            is_fallback_flash: false,
        },
    };
    handle_incoming_message(st, island, msg, true);
}
