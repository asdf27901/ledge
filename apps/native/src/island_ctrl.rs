use crate::annotator::{build_preview_pixmap, render_preview_image};
use crate::chibi_engine::{pixmap_to_slint_image, ChibiEvent};
use crate::clipboard_ctrl::{
    paste_clip_and_maybe_collapse, paste_or_copy_clip, paste_queue_next, push_quick_cmds_to_island,
    push_stash_to_island, refresh_clips, select_clip_detail, sync_queue_to_island,
};
use crate::command_palette::{
    execute_palette_entry, parse_palette_mode, select_palette_entry, sync_palette_to_island,
    PaletteMode,
};
use crate::json_ctrl::{
    capture_host_display, compute_host_tag_map, format_capture_hms, is_json_file_path,
    open_capture_in_json_tool, open_clip_in_json_tool, open_json_file_path, open_raw_json_in_tool,
    push_captures_to_island, rebuild_json_tree_model, reset_json_inspector_view, select_json_node,
    spawn_json_parse,
};
use crate::msg_ctrl::{
    accent_hex_to_slint_color, clear_all_unread, clear_app_badge_only, clear_app_unread,
    clear_recent_messages, delete_recent_message, focus_message_app, handle_incoming_message,
    on_foreground_app_changed,
};
use crate::outer_fx::palette_slint_colors;
use crate::settings_ctrl::{open_or_focus_settings, sync_health_and_rhythm_stats};
use crate::state::{
    extract_hwnd, format_compact_size, format_net_speed, format_pomo_time, resolved_is_dark,
    AppCore, AppMsg, DockTransitionStage, DockTransitionState, DrawerNotice, QueueEntry,
    TearOffPayload,
};
use crate::sticky_mgr::{pin_file_to_desktop_at, save_stickies_to_disk};
use crate::{IslandWindow, JsonSearchRow, Theme, UnreadAppBadge};

use chrono::{Datelike, Local, Timelike};
use ledge_core::{
    classify_toast_against_sources, convert_timestamp, format_json, inspect_smart_clip,
    now_timestamp, resolve_app_dock_action, AppRuleAction, ClipKind, DockEdge, IncomingMessage,
    QuickCommand,
};
use ledge_win32::files::SmartFileDragOutcome;
use ledge_win32::monitor::SysMonitor;
use ledge_win32::notifications::WinNotificationWatcher;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use uuid::Uuid;
#[cfg(windows)]
use slint::winit_030::winit::platform::windows::WindowExtWindows;

pub(crate) fn island_burst_origin(island: &IslandWindow) -> (f32, f32) {
    let hx = island.get_hitbox_x();
    let hy = island.get_hitbox_y();
    let hw = island.get_hitbox_w();
    let hh = island.get_hitbox_h();
    if hw > 20.0 && hh > 20.0 {
        (hx + hw * 0.5, hy + hh * 0.5)
    } else {
        (540.0, 26.0)
    }
}

pub(crate) fn position_island_window(
    st: &AppCore,
    island: &IslandWindow,
    follow_cursor_monitor: bool,
    expanded_target: bool,
) {
    if st.island_hwnd == 0 {
        return;
    }
    match st.effective_dock_edge {
        DockEdge::Top => {
            let vis_w = if expanded_target {
                964.0
            } else {
                let cw = island.get_collapsed_pref_w() as f64;
                if cw > 40.0 && cw < 880.0 {
                    cw
                } else {
                    320.0
                }
            };
            ledge_win32::window::position_at_top_edge(
                st.island_hwnd,
                st.settings.top_offset_pct,
                follow_cursor_monitor,
                Some(vis_w),
            );
        }
        DockEdge::Right | DockEdge::Left => {
            let is_left = st.effective_dock_edge == DockEdge::Left;
            let vis_h = if expanded_target {
                576.0
            } else {
                let ch = island.get_collapsed_pref_h() as f64;
                if ch > 60.0 && ch < 560.0 {
                    ch
                } else {
                    246.0
                }
            };
            ledge_win32::window::position_at_side_edge(
                st.island_hwnd,
                is_left,
                st.settings.side_offset_pct,
                follow_cursor_monitor,
                Some(vis_h),
            );
        }
    }
}

fn dock_edge_cn(edge: DockEdge) -> &'static str {
    match edge {
        DockEdge::Top => "顶部横岛",
        DockEdge::Right => "右侧风道",
        DockEdge::Left => "左侧风道",
    }
}

pub(crate) fn format_effective_dock_status(st: &AppCore) -> String {
    if !st.matched_rule_label.is_empty() {
        st.matched_rule_label.clone()
    } else {
        format!("当前 {}", dock_edge_cn(st.settings.dock_edge))
    }
}

pub(crate) fn apply_effective_dock_and_visibility(
    st: &mut AppCore,
    island: &IslandWindow,
    target_edge: DockEdge,
    target_hidden: bool,
    matched_label: String,
) {
    let edge_changed = st.effective_dock_edge != target_edge;
    let vis_changed = st.island_hidden != target_hidden;
    st.matched_rule_label = matched_label;

    if edge_changed {
        // Atomic DWM-cloaked transition: cloak BEFORE moving HWND or changing Slint layout so
        // DWM never composites the old swapchain frame at the new edge or the new capsule at the old edge!
        if st.island_hwnd != 0 {
            ledge_win32::window::set_window_cloaked(st.island_hwnd, true);
        }
        st.outer_fx.clear();
        island.set_outer_fx_img(slint::Image::default());
        island.set_dock_transition_hidden(true);

        st.effective_dock_edge = target_edge;
        st.side_notice_morph = 0.0;
        island.set_side_notice_morph(0.0);
        island.set_dock_edge(target_edge.as_str().into());
        let is_dark = resolved_is_dark(&st.settings, st.system_dark);
        let settings_clone = st.settings.clone();
        let cpu_pct = st.sys_stats.cpu_pct;
        let (img, w, h) = if target_edge.is_side() {
            st.chibi.step_and_render_wind_tunnel(
                0.0,
                &settings_clone,
                cpu_pct,
                is_dark,
                target_edge == DockEdge::Left,
            )
        } else {
            st.chibi
                .step_and_render(0.0, &settings_clone, cpu_pct, is_dark, false)
        };
        island.set_chibi_img(img);
        island.set_chibi_w(w);
        island.set_chibi_h(h);

        st.island_hidden = target_hidden;
        if target_hidden {
            position_island_window(st, island, false, st.target_expanded);
            if st.island_hwnd != 0 {
                ledge_win32::window::set_window_visible(st.island_hwnd, false);
                ledge_win32::window::set_window_cloaked(st.island_hwnd, false);
            }
            island.set_dock_transition_hidden(false);
            st.dock_transition = None;
        } else {
            if vis_changed && st.island_hwnd != 0 {
                ledge_win32::window::set_window_visible(st.island_hwnd, true);
            }
            // Wait for 1 blank transparent frame BEFORE calling SetWindowPos so even without DWM
            // cloaking, the old orientation can never flash at the new position (and vice versa)!
            st.dock_transition = Some(DockTransitionState {
                stage: DockTransitionStage::LayoutSettling,
                marker_frame: st.island_rendered_frames.load(Ordering::Acquire),
                started_at: Instant::now(),
            });
            island.window().request_redraw();
        }
    } else if vis_changed {
        st.island_hidden = target_hidden;
        if st.island_hwnd != 0 {
            ledge_win32::window::set_window_visible(st.island_hwnd, !target_hidden);
            if !target_hidden {
                position_island_window(st, island, false, st.target_expanded);
            }
        }
    }

    if let Some(sw) = &st.settings_win {
        sw.set_active_dock_rule_status(format_effective_dock_status(st).into());
    }
}

/// Advances the 2-stage DWM-cloaked dock edge transition on the 60fps UI tick:
/// Stage 1 waits 1 rendered frame for Slint layout to settle at the new edge and re-anchors HWND precisely;
/// Stage 2 waits 2 DX12 FlipSequential presents before uncloaking -> zero mid-screen ghost frames!
pub(crate) fn step_dock_transition(st: &mut AppCore, island: &IslandWindow, now: Instant) {
    let Some(mut tr) = st.dock_transition else {
        return;
    };
    let frames = st.island_rendered_frames.load(Ordering::Acquire);
    let elapsed = now.duration_since(tr.started_at);

    match tr.stage {
        DockTransitionStage::LayoutSettling => {
            if frames >= tr.marker_frame.saturating_add(2)
                || elapsed >= Duration::from_millis(55)
            {
                // Swapchain has flushed 2 blank transparent frames & Slint has computed exact
                // collapsed_pref_w/h -> move the blank, cloaked HWND to final edge coordinates now!
                position_island_window(st, island, false, st.target_expanded);
                island.set_dock_transition_hidden(false);
                tr.stage = DockTransitionStage::PresentingNewFrame;
                tr.marker_frame = frames;
                st.dock_transition = Some(tr);
            }
            island.window().request_redraw();
        }
        DockTransitionStage::PresentingNewFrame => {
            if frames >= tr.marker_frame.saturating_add(2)
                || elapsed >= Duration::from_millis(130)
            {
                st.dock_transition = None;
                if st.island_hwnd != 0 {
                    if st.island_hidden {
                        ledge_win32::window::set_window_visible(st.island_hwnd, false);
                    }
                    ledge_win32::window::set_window_cloaked(st.island_hwnd, false);
                    if !st.island_hidden {
                        ledge_win32::window::ensure_window_topmost(st.island_hwnd);
                    }
                }
            } else {
                island.window().request_redraw();
            }
        }
    }
}

/// Evaluates per-app dock rules + global fullscreen auto-hide against the latest non-transient foreground app.
/// Per-app rules always take priority over global `hide_on_fullscreen` (so e.g. Chrome F11 -> Right Dock works!).
pub(crate) fn evaluate_app_dock_rules(st: &mut AppCore, island: &IslandWindow, immediate: bool) {
    let (target_edge, target_hidden, matched_label) = if let Some(fg) = &st.last_fg_app {
        if let Some((rule_app, action)) = resolve_app_dock_action(
            &st.settings.app_dock_rules,
            &fg.process_name,
            fg.is_maximized,
            fg.is_fullscreen,
        ) {
            match action {
                AppRuleAction::Hide => (
                    st.settings.dock_edge,
                    true,
                    format!("{} → 自动隐藏", rule_app),
                ),
                other => {
                    let edge = other.to_dock_edge().unwrap_or(st.settings.dock_edge);
                    (edge, false, format!("{} → {}", rule_app, dock_edge_cn(edge)))
                }
            }
        } else {
            let hide = st.settings.hide_on_fullscreen && st.last_fs_busy;
            (st.settings.dock_edge, hide, String::new())
        }
    } else {
        let hide = st.settings.hide_on_fullscreen && st.last_fs_busy;
        (st.settings.dock_edge, hide, String::new())
    };

    let busy = st.target_expanded || st.morph > 0.05 || st.is_dragging.load(Ordering::Relaxed);
    if target_edge == st.effective_dock_edge && target_hidden == st.island_hidden {
        st.pending_dock_switch = None;
        if st.matched_rule_label != matched_label {
            st.matched_rule_label = matched_label;
            if let Some(sw) = &st.settings_win {
                sw.set_active_dock_rule_status(format_effective_dock_status(st).into());
            }
        }
        return;
    }

    if immediate && !busy {
        st.pending_dock_switch = None;
        apply_effective_dock_and_visibility(st, island, target_edge, target_hidden, matched_label);
    } else {
        let due = if immediate {
            Instant::now()
        } else {
            Instant::now() + Duration::from_millis(180)
        };
        let keep_existing_due = st
            .pending_dock_switch
            .as_ref()
            .map(|(e, h, _, _)| *e == target_edge && *h == target_hidden)
            .unwrap_or(false);
        if !keep_existing_due {
            st.pending_dock_switch = Some((target_edge, target_hidden, matched_label, due));
        }
    }
}

pub(crate) fn flush_pending_dock_switch(st: &mut AppCore, island: &IslandWindow, now: Instant) {
    let ready = st
        .pending_dock_switch
        .as_ref()
        .map(|(_, _, _, due)| {
            now >= *due
                && !st.target_expanded
                && st.morph <= 0.05
                && !st.is_dragging.load(Ordering::Relaxed)
        })
        .unwrap_or(false);
    if ready {
        if let Some((edge, hidden, label, _)) = st.pending_dock_switch.take() {
            apply_effective_dock_and_visibility(st, island, edge, hidden, label);
        }
    }
}

pub(crate) fn ensure_island_win32_ready(st: &mut AppCore, island: &IslandWindow) {
    if st.island_hwnd == 0 {
        #[cfg(windows)]
        {
            let _ = island.window().with_winit_window(|w| w.set_skip_taskbar(true));
        }
        if let Some(hwnd) = extract_hwnd(&island.window()) {
            st.island_hwnd = hwnd;
            ledge_win32::window::set_dwm_transitions_disabled(hwnd, true);
            ledge_win32::window::apply_island_styles(hwnd, false, true);
            position_island_window(st, island, false, false);
        }
    }

    if st.island_hwnd != 0 && !st.win32_bg_started {
        st.win32_bg_started = true;
        let bg_tracker = st.paste_tracker.clone();
        let bg_flags = st.shared_flags.clone();
        let bg_tx = st.tx.clone();
        let _ = std::thread::Builder::new()
            .name("ledge-native-win32-loop".into())
            .spawn(move || {
                let mut fs_streak: u8 = 0;
                let mut fs_debounced = false;
                let mut last_sent_fg: Option<ledge_win32::window::ForegroundAppState> = None;
                let mut last_sent_fs = false;
                let mut monitor = SysMonitor::new();
                let mut notif_watcher = WinNotificationWatcher::new();
                let mut tick = 0u64;

                loop {
                    tick = tick.wrapping_add(1);

                    if tick == 1 || tick % 8 == 0 {
                        bg_tracker.observe();
                    }

                    // Poll foreground window state every ~192ms (zero UI-thread overhead) for per-app dock rules
                    let mut fg_changed = false;
                    let mut latest_fg = last_sent_fg.clone();
                    if tick == 1 || tick % 6 == 0 {
                        if let Some(fg) = ledge_win32::window::inspect_foreground_app() {
                            if !fg.is_self && !fg.is_transient_shell && last_sent_fg.as_ref() != Some(&fg) {
                                latest_fg = Some(fg);
                                fg_changed = true;
                            }
                        }
                    }

                    // Global D3D/video fullscreen busy check (~960ms interval, 2-hit ~1.9s debounce)
                    if tick % 30 == 0 {
                        let hide_fs = bg_flags
                            .lock()
                            .map(|f| f.hide_on_fullscreen)
                            .unwrap_or(true);
                        if hide_fs {
                            if ledge_win32::window::is_fullscreen_busy() {
                                fs_streak = fs_streak.saturating_add(1);
                                if fs_streak >= 2 {
                                    fs_debounced = true;
                                }
                            } else {
                                fs_streak = 0;
                                fs_debounced = false;
                            }
                        } else {
                            fs_streak = 0;
                            fs_debounced = false;
                        }
                    }

                    if fg_changed || fs_debounced != last_sent_fs {
                        last_sent_fg = latest_fg.clone();
                        last_sent_fs = fs_debounced;
                        let _ = bg_tx.send(AppMsg::ForegroundObserved {
                            app: latest_fg,
                            fs_busy: fs_debounced,
                        });
                    }

                    if tick == 1 || tick % 40 == 0 {
                        let (nc, nr, nn) = bg_flags
                            .lock()
                            .map(|f| (f.need_cpu, f.need_ram, f.need_net))
                            .unwrap_or((false, false, false));
                        if nc || nr || nn {
                            let stats = monitor.sample(nc, nr, nn);
                            let _ = bg_tx.send(AppMsg::SysStats(stats));
                        }
                    }

                    // Zero-CPU-when-idle Windows Toast notification poll (~350ms) + self-drawn IM popup fallback (~700ms)
                    if tick % 11 == 0 {
                        let (m_on, m_other, m_sources) = bg_flags
                            .lock()
                            .map(|f| (f.msg_enabled, f.msg_other, f.msg_sources.clone()))
                            .unwrap_or_else(|_| (false, false, Vec::new()));
                        if m_on {
                            let m_sources = notif_watcher.enrich_sources(&m_sources);
                            for toast in notif_watcher.poll_toasts() {
                                if let Some(matched) = classify_toast_against_sources(
                                    &toast.primary_id,
                                    &toast.header_title,
                                    &m_sources,
                                    m_other,
                                ) {
                                    notif_watcher.note_toast_seen(&matched.app_id);
                                    let _ = bg_tx.send(AppMsg::MessageReceived(IncomingMessage {
                                        id: format!("toast-{}", toast.order_id),
                                        app_kind: matched.app_kind,
                                        app_id: matched.app_id,
                                        app_name: matched.app_name,
                                        process_hints: matched.process_hints,
                                        accent_hex: matched.accent_hex,
                                        sender: toast.sender,
                                        body: toast.body,
                                        is_vip: false,
                                        merged_count: 1,
                                        received_at: toast.arrival_unix_secs,
                                        is_fallback_flash: false,
                                    }));
                                }
                            }
                            if !m_sources.is_empty() {
                                for alert in notif_watcher.poll_self_drawn_popups(&m_sources) {
                                    let _ = bg_tx.send(AppMsg::MessageReceived(IncomingMessage {
                                        id: format!(
                                            "popup-{}-{}",
                                            alert.app_id,
                                            chrono::Utc::now().timestamp_millis()
                                        ),
                                        app_kind: alert.app_kind,
                                        app_id: alert.app_id,
                                        app_name: alert.app_name,
                                        process_hints: alert.process_hints,
                                        accent_hex: alert.accent_hex,
                                        sender: if alert.sender.is_empty() {
                                            "新消息".into()
                                        } else {
                                            alert.sender
                                        },
                                        body: if alert.body.is_empty() {
                                            "点击打开查看".into()
                                        } else {
                                            alert.body
                                        },
                                        is_vip: false,
                                        merged_count: 1,
                                        received_at: chrono::Utc::now().timestamp(),
                                        is_fallback_flash: alert.is_fallback_flash,
                                    }));
                                }
                            }
                        }
                    }

                    std::thread::sleep(Duration::from_millis(32));
                }
            });
    }
}


pub(crate) fn apply_theme_only(st: &AppCore, island: &IslandWindow) {
    let dark = resolved_is_dark(&st.settings, st.system_dark);
    island.global::<Theme>().invoke_set_dark(dark);
    if let Some(sw) = &st.settings_win {
        sw.global::<Theme>().invoke_set_dark(dark);
    }
    for sr in &st.stickies {
        sr.win.global::<Theme>().invoke_set_dark(dark);
    }
    if let Some(spare) = &st.spare_sticky {
        spare.global::<Theme>().invoke_set_dark(dark);
    }
}

pub(crate) fn apply_theme_and_settings_to_island(st: &mut AppCore, island: &IslandWindow) {
    apply_theme_only(st, island);
    island.set_dock_edge(st.effective_dock_edge.as_str().into());
    island.set_single_click_paste(st.settings.single_click_paste);
    island.set_clip_max_history(st.settings.max_history.clamp(30, 2000) as i32);
    let (c1, c2, c3) = palette_slint_colors(st.settings.aura_palette);
    island.set_aura_c1(c1);
    island.set_aura_c2(c2);
    island.set_aura_c3(c3);
    island.set_rim_glow_on(st.settings.fx.rim_glow);
    island.set_audio_wave_on(st.settings.fx.audio_wave);

    let active_chars = st.chibi.active_count(&st.settings);
    island.set_has_chars(active_chars > 0);
    let pill_h = if active_chars > 0 {
        if st.settings.character_scale > 40 {
            58.0
        } else if st.settings.character_scale > 32 {
            50.0
        } else {
            44.0
        }
    } else {
        36.0
    };
    island.set_pill_row_height(pill_h);
    update_pill_widgets(st, island);
}

pub(crate) fn update_pill_widgets(st: &mut AppCore, island: &IslandWindow) {
    let pw = st.settings.pill_widgets.clone();
    let cpu = if pw.cpu {
        format!("CPU {}%", st.sys_stats.cpu_pct.round() as i32)
    } else {
        String::new()
    };
    let ram = if pw.ram {
        format!("RAM {}%", st.sys_stats.ram_pct)
    } else {
        String::new()
    };
    let (net, net_up, net_down) = if pw.net {
        let up = format!("↑{}", format_net_speed(st.sys_stats.up_bps));
        let down = format!("↓{}", format_net_speed(st.sys_stats.down_bps));
        (format!("{} {}", up, down), up, down)
    } else {
        (String::new(), String::new(), String::new())
    };
    let cap_cnt = if pw.captures { st.captures.len() as i32 } else { 0 };
    let file_cnt = if pw.files { st.stash_files.len() as i32 } else { 0 };

    let mut msg_badges: Vec<UnreadAppBadge> = Vec::new();
    let mut msg_cnt: i32 = 0;
    if pw.messages && st.settings.messaging.enabled {
        let mut counts: std::collections::HashMap<String, usize> = st.unread_by_app.clone();
        for m in &st.parked_messages {
            let aid = m.resolved_app_id().to_string();
            let parked_n = st
                .parked_messages
                .iter()
                .filter(|x| x.resolved_app_id() == aid)
                .count();
            let entry = counts.entry(aid).or_insert(0);
            if parked_n > *entry {
                *entry = parked_n;
            }
        }

        let resolved_sources = st.settings.messaging.resolved_sources();
        let mut seen = std::collections::HashSet::new();
        for src in &resolved_sources {
            let c = counts.get(&src.id).copied().unwrap_or(0);
            if c > 0 {
                seen.insert(src.id.clone());
                let accent = src.effective_accent_hex();
                let (icon, has_icon) =
                    st.chibi
                        .source_icon_slint_image(&src.id, &src.process_hints, accent);
                msg_badges.push(UnreadAppBadge {
                    app_id: src.id.clone().into(),
                    app_name: src.name.clone().into(),
                    count: c as i32,
                    icon,
                    has_icon,
                    accent_color: accent_hex_to_slint_color(accent),
                });
                msg_cnt += c as i32;
            }
        }

        // Dynamic catch-all apps (e.g. watch_other_apps)
        let mut extra_ids: Vec<String> = counts
            .iter()
            .filter(|(k, v)| **v > 0 && !seen.contains(*k))
            .map(|(k, _)| k.clone())
            .collect();
        extra_ids.sort();
        for aid in extra_ids {
            let c = counts.get(&aid).copied().unwrap_or(0);
            if c == 0 {
                continue;
            }
            let sample = st
                .recent_messages
                .iter()
                .chain(st.parked_messages.iter())
                .find(|m| m.resolved_app_id() == aid)
                .cloned();
            let (app_name, hints, accent) = if let Some(m) = sample {
                let acc = if m.accent_hex.is_empty() {
                    "#0ea5e9".to_string()
                } else {
                    m.accent_hex
                };
                (m.app_name, m.process_hints, acc)
            } else {
                ("其他".to_string(), Vec::new(), "#0ea5e9".to_string())
            };
            let (icon, has_icon) = st.chibi.source_icon_slint_image(&aid, &hints, &accent);
            msg_badges.push(UnreadAppBadge {
                app_id: aid.into(),
                app_name: app_name.into(),
                count: c as i32,
                icon,
                has_icon,
                accent_color: accent_hex_to_slint_color(&accent),
            });
            msg_cnt += c as i32;
        }
    }

    let latest_clip = if pw.latest_clip {
        st.clips.first().map(|c| c.title.clone()).unwrap_or_default()
    } else {
        String::new()
    };
    let note_line = if pw.note_line {
        if !pw.custom_note_text.trim().is_empty() {
            pw.custom_note_text.trim().to_string()
        } else {
            st.note
                .content
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("")
                .to_string()
        }
    } else {
        String::new()
    };

    island.set_cpu_text(cpu.clone().into());
    island.set_ram_text(ram.clone().into());
    island.set_net_text(net.clone().into());
    island.set_side_net_up_text(net_up.into());
    island.set_side_net_down_text(net_down.into());
    island.set_captures_badge_count(cap_cnt);
    island.set_files_badge_count(file_cnt);
    island.set_msg_unread_badges(ModelRc::new(VecModel::from(msg_badges)));
    island.set_messages_badge_count(msg_cnt);
    island.set_latest_clip_badge(latest_clip.clone().into());
    island.set_note_banner_text(note_line.clone().into());

    let clock_nonempty = !island.get_clock_text().is_empty();
    let has_widget = st.settings.fx.audio_wave
        || !cpu.is_empty()
        || !ram.is_empty()
        || !net.is_empty()
        || cap_cnt > 0
        || file_cnt > 0
        || msg_cnt > 0
        || !latest_clip.is_empty()
        || !note_line.is_empty()
        || clock_nonempty;
    island.set_show_fallback_brand(!has_widget && st.chibi.active_count(&st.settings) == 0);
}

pub(crate) fn update_clock_and_timestamp(st: &mut AppCore, island: &IslandWindow) {
    let now = Local::now();
    let pw = &st.settings.pill_widgets;
    let mut parts = Vec::new();
    let date_str = if pw.date {
        let wd = match now.weekday() {
            chrono::Weekday::Mon => "周一",
            chrono::Weekday::Tue => "周二",
            chrono::Weekday::Wed => "周三",
            chrono::Weekday::Thu => "周四",
            chrono::Weekday::Fri => "周五",
            chrono::Weekday::Sat => "周六",
            chrono::Weekday::Sun => "周日",
        };
        let d = format!("{}/{} {}", now.month(), now.day(), wd);
        parts.push(d.clone());
        d
    } else {
        String::new()
    };
    let time_str = if pw.clock {
        let t = if pw.seconds {
            format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second())
        } else {
            format!("{:02}:{:02}", now.hour(), now.minute())
        };
        parts.push(t.clone());
        t
    } else {
        String::new()
    };
    island.set_clock_text(parts.join(" ").into());
    island.set_side_clock_text(time_str.into());
    island.set_side_clock_has_secs(pw.seconds);
    island.set_side_date_text(date_str.into());

    // Live Timestamp tool readout
    let ts_now = now_timestamp();
    island.set_ts_now_sec(ts_now.seconds.to_string().into());
    island.set_ts_now_ms(ts_now.milliseconds.to_string().into());
    if island.get_ts_input().trim().is_empty() {
        island.set_ts_error("".into());
        island.set_ts_out_local(ts_now.local_formatted.into());
        island.set_ts_out_utc(ts_now.iso_utc.into());
        island.set_ts_out_sec(ts_now.seconds.to_string().into());
        island.set_ts_out_ms(ts_now.milliseconds.to_string().into());
    }
    if st.palette_active && st.target_expanded {
        let q = island.get_clip_query().to_string();
        if matches!(parse_palette_mode(&q), Some(PaletteMode::Timestamp(""))) {
            sync_palette_to_island(st, island, &q);
        }
    }
    update_pill_widgets(st, island);
}

pub(crate) fn notify_island(st: &mut AppCore, island: &IslandWindow, msg: impl Into<String>) {
    island.set_toast_msg(msg.into().into());
    st.toast_until = Some(Instant::now() + Duration::from_millis(2400));
}

pub(crate) fn notify_settings(st: &mut AppCore, msg: impl Into<String>) {
    let m: SharedString = msg.into().into();
    if let Some(sw) = &st.settings_win {
        sw.set_toast_msg(m);
    }
    st.settings_toast_until = Some(Instant::now() + Duration::from_millis(3200));
}

fn derive_side_bubble(msg: &str) -> (&'static str, String, String, String) {
    let m = msg.trim();
    if let Some(rest) = m.strip_prefix("入队 #") {
        let num = rest
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("1");
        return ("sky", "+1".into(), format!("队列 {}", num), "已入队".into());
    }
    if m.contains("队列已全部粘完") {
        return ("emerald", "OK".into(), "已粘完".into(), "队列空".into());
    }
    if let Some((_, tail)) = m.split_once(" · 剩 ") {
        let num = tail
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("1");
        return ("emerald", "出队".into(), format!("剩 {} 项", num), "已粘贴".into());
    }
    if m.contains("请手动粘贴") {
        return ("sky", "出队".into(), "已复制".into(), "请粘贴".into());
    }
    if m == "队列为空" {
        return ("sky", "队列".into(), "已为空".into(), String::new());
    }
    if m.contains("已清空待粘队列") {
        return ("sky", "队列".into(), "已清空".into(), String::new());
    }
    if m.contains("请先选中内容再入队") {
        return ("amber", "入队".into(), "未选中".into(), String::new());
    }
    if m.contains("未能读取粘贴板") {
        return ("amber", "入队".into(), "读取失败".into(), String::new());
    }
    if m.contains("补充水分完成") {
        return ("emerald", "水".into(), "已补水".into(), "元气满满".into());
    }
    if m.contains("10 分钟后再提醒") {
        return ("sky", "水".into(), "10分后".into(), "再提醒".into());
    }
    if m.contains("夜深了") {
        return ("sky", "夜深".into(), "歇会儿".into(), "喝口水".into());
    }
    if m.contains("高负载") {
        return ("amber", "CPU".into(), "高负载".into(), "冲刺中".into());
    }
    if m.starts_with("摸头充能完成") {
        return ("rose", "♥".into(), "充能完成".into(), String::new());
    }
    if m.starts_with("嘿嘿") {
        return ("rose", "♥".into(), "嘿嘿".into(), String::new());
    }
    if m.starts_with("好舒服") {
        return ("rose", "♥".into(), "好舒服".into(), String::new());
    }
    if m.starts_with("干劲满满") {
        return ("rose", "♥".into(), "干劲满满".into(), String::new());
    }
    if m.starts_with("已复制") {
        return ("emerald", "OK".into(), "已复制".into(), String::new());
    }
    if m.contains("已填入") {
        return ("sky", "回信".into(), "已填入".into(), "回车发送".into());
    }
    if m.contains("已贴到桌面") {
        return ("emerald", "贴片".into(), "已贴桌面".into(), String::new());
    }
    if m.contains("后再提醒你") {
        return ("amber", "提醒".into(), "已延后".into(), "10分钟后".into());
    }
    if m.contains("未找到运行中") {
        return ("amber", "消息".into(), "未运行".into(), String::new());
    }
    let short: String = m.chars().take(4).collect();
    ("sky", "提示".into(), short, String::new())
}

fn clip_kind_side_label(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Image => "图片",
        ClipKind::Url => "链接",
        ClipKind::Code => "代码",
        ClipKind::Command => "命令",
        ClipKind::Json => "JSON",
        ClipKind::Text => "文本",
    }
}

pub(crate) fn show_chibi_bubble(st: &mut AppCore, island: &IslandWindow, msg: impl Into<String>, dur_ms: u64) {
    let text = msg.into();
    let (tone, icon, title, sub) = derive_side_bubble(&text);
    island.set_chibi_bubble(text.into());
    island.set_side_bubble_tone(tone.into());
    island.set_side_bubble_icon(icon.into());
    island.set_side_bubble_title(title.into());
    island.set_side_bubble_sub(sub.into());
    st.chibi_bubble_until = Some(Instant::now() + Duration::from_millis(dur_ms));
}


pub(crate) fn sync_pomo_to_island(st: &AppCore, island: &IslandWindow) {
    island.set_pomo_active(st.pomo.active);
    island.set_pomo_running(st.pomo.running);
    island.set_pomo_is_break(st.pomo.is_break);
    island.set_pomo_time_text(format_pomo_time(st.pomo.remain_secs).into());
    let prog = if st.pomo.total_secs > 0.0 {
        (st.pomo.remain_secs / st.pomo.total_secs).clamp(0.0, 1.0)
    } else {
        0.0
    };
    island.set_pomo_progress(prog);
    island.set_pomo_rounds(st.pomo.rounds_done);
    island.set_pomo_preset_mins(st.pomo.preset_mins);
}


fn split_side_drawer_fields(kind: &str, label: &str, action_label: &str) -> (String, String, String) {
    let act = action_label.to_string();
    match kind {
        "http-json" | "clip-json" => {
            let raw_size = label
                .split_once(" · ")
                .map(|(l, _)| l.trim())
                .unwrap_or_else(|| label.trim());
            let compact_size = raw_size
                .replace(" KB", "K")
                .replace(" MB", "M")
                .replace(" B", "B");
            ("{ }".into(), compact_size, if act.is_empty() { "检索".into() } else { act })
        }
        "smart-escaped-json" => ("{ }".into(), "转义JSON".into(), if act.is_empty() { "检索".into() } else { act }),
        "hydrate" => ("水".into(), "喝口水".into(), if act.is_empty() { "喝好了".into() } else { act }),
        "stash" => ("文件".into(), "已暂存".into(), if act.is_empty() { "查看".into() } else { act }),
        "pomo" => {
            let title = if label.contains("休息结束") { "休息完" } else { "专注完" };
            let short_act = if action_label.contains("休息") {
                "去休息"
            } else if action_label.contains("专注") {
                "去专注"
            } else {
                action_label
            };
            ("番茄".into(), title.into(), short_act.into())
        }
        "smart-ts" => ("时间".into(), "时间戳".into(), if act.is_empty() { "复制".into() } else { act }),
        "smart-jwt" => ("JWT".into(), "令牌".into(), if act.is_empty() { "复制".into() } else { act }),
        "smart-b64" => ("B64".into(), "已解码".into(), if act.is_empty() { "复制".into() } else { act }),
        "smart-url" => ("URL".into(), "已解码".into(), if act.is_empty() { "复制".into() } else { act }),
        "clip" => {
            if label.starts_with("测试") {
                return ("测试".into(), "测试通知".into(), String::new());
            }
            if label.contains("图片") {
                return ("图片".into(), "已收入".into(), String::new());
            }
            ("文本".into(), "已收入".into(), String::new())
        }
        _ => ("●".into(), "新提醒".into(), act),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_drawer_full(
    st: &mut AppCore,
    island: &IslandWindow,
    kind: &str,
    id: String,
    label: String,
    action_label: &str,
    secondary_label: &str,
    primary_value: &str,
    secondary_value: &str,
    detail_text: &str,
) {
    let secs = st.settings.notify.duration_secs as f32;
    let dur_ms = if secs > 0.0 { secs * 1000.0 } else { 0.0 };
    st.drawer = Some(DrawerNotice {
        id,
        kind: kind.to_string(),
        primary_value: primary_value.to_string(),
        secondary_value: secondary_value.to_string(),
        detail_open: false,
        duration_ms: dur_ms,
        remain_ms: dur_ms,
    });
    let (side_icon, side_title, side_sub) = split_side_drawer_fields(kind, &label, action_label);
    st.side_notice_morph = 0.0;
    island.set_side_notice_morph(0.0);
    island.set_drawer_kind(kind.into());
    island.set_drawer_label(label.into());
    island.set_side_drawer_icon(side_icon.into());
    island.set_side_drawer_title(side_title.into());
    island.set_side_drawer_sub(side_sub.into());
    island.set_drawer_action_label(action_label.into());
    island.set_drawer_secondary_label(secondary_label.into());
    island.set_drawer_detail_open(false);
    island.set_drawer_detail_text(detail_text.into());
    island.set_drawer_has_timer(dur_ms > 0.0);
    island.set_drawer_progress(1.0);
    island.set_drawer_visible(true);
    if st.island_hwnd != 0 && !st.island_hidden && st.dock_transition.is_none() {
        ledge_win32::window::ensure_window_topmost(st.island_hwnd);
    }
}

pub(crate) fn dismiss_drawer(st: &mut AppCore, island: &IslandWindow) {
    let was_msg = st.active_msg_notice.is_some()
        || st
            .drawer
            .as_ref()
            .map(|d| d.kind.starts_with("msg-"))
            .unwrap_or(false);
    st.drawer = None;
    st.drawer_hovered = false;
    st.active_msg_notice = None;
    st.msg_hover_since = None;
    st.msg_privacy_peeking = false;
    st.chibi.set_mail_hold(None, ledge_core::MsgAppKind::Feishu);
    if was_msg {
        st.chibi_bubble_until = None;
        island.set_chibi_bubble("".into());
    }
    island.set_drawer_kind("".into());
    island.set_drawer_msg_app("".into());
    island.set_drawer_msg_has_icon(false);
    island.set_drawer_msg_icon(Image::default());
    island.set_drawer_detail_open(false);
    island.set_drawer_visible(false);
}

pub(crate) fn show_drawer(st: &mut AppCore, island: &IslandWindow, kind: &str, id: String, label: String) {
    let action_label = match kind {
        "http-json" | "clip-json" => "检索",
        "stash" => "查看",
        _ => "",
    };
    show_drawer_full(st, island, kind, id, label, action_label, "", "", "", "");
}

pub(crate) fn set_island_expanded(
    st: &mut AppCore,
    island: &IslandWindow,
    expanded: bool,
    follow_cursor_monitor: bool,
) {
    if expanded == st.target_expanded && !follow_cursor_monitor {
        return;
    }
    st.target_expanded = expanded;
    st.morph_from = st.morph;
    st.morph_elapsed = 0.0;
    st.hover_in_since = None;
    st.hover_out_since = None;

    let is_side = st.effective_dock_edge.is_side();
    let (bx, by) = island_burst_origin(island);
    if expanded {
        let now = Instant::now();
        if st.morph <= 0.05 {
            let cw = island
                .get_collapsed_pref_w()
                .clamp(if is_side { 68.0 } else { 120.0 }, 880.0);
            let ch = island.get_collapsed_pref_h().clamp(38.0, 420.0);
            island.set_anim_base_w(cw);
            island.set_anim_base_h(ch);
        }
        st.expanded_at = now;
        st.expanded_seen_cursor_inside = false;
        st.expanded_had_foreground = false;
        island.set_expanded(true);
        // Preserve active notification drawer seamlessly into the expanded top banner!
        st.drawer_hovered = false;
        st.outer_fx.trigger_burst(bx, by, true);

        // Auto-select newest clip so ↑↓ / Enter work immediately upon expanding!
        if st.selected_clip_id.is_empty() {
            if let Some(first_id) = st.clips.first().map(|c| c.id.clone()) {
                select_clip_detail(st, island, &first_id);
            }
        }

        if st.island_hwnd != 0 {
            if st.dock_transition.take().is_some() {
                island.set_dock_transition_hidden(false);
                ledge_win32::window::set_window_cloaked(st.island_hwnd, false);
            }
            st.island_hidden = false;
            ledge_win32::window::set_window_visible(st.island_hwnd, true);
            ledge_win32::window::apply_island_styles(st.island_hwnd, true, false);
            position_island_window(st, island, follow_cursor_monitor, true);
            ledge_win32::window::focus_window(st.island_hwnd);
        }
        island.invoke_focus_panel();
    } else {
        let cw = island
            .get_collapsed_pref_w()
            .clamp(if is_side { 68.0 } else { 120.0 }, 880.0);
        let ch = island.get_collapsed_pref_h().clamp(38.0, 420.0);
        island.set_anim_base_w(cw);
        island.set_anim_base_h(ch);
        st.panel_pinned = false;
        st.expanded_had_foreground = false;
        st.drawer_hovered = false;
        island.set_panel_pinned(false);
        st.require_hover_exit = true;
        st.hover_cooldown_until = Some(Instant::now() + Duration::from_millis(350));
        st.outer_fx.trigger_burst(bx, by, false);
    }
}

pub(crate) fn toggle_island_expand(st: &mut AppCore, island: &IslandWindow, follow_cursor: bool) {
    let next = !st.target_expanded;
    set_island_expanded(st, island, next, follow_cursor);
}

pub(crate) fn handle_app_msg(st: &mut AppCore, island: &IslandWindow, msg: AppMsg) {
    match msg {
        AppMsg::ClipCaptured(item) => {
            refresh_clips(st, island);
            let suppressed = st
                .suppress_clip_drawer_until
                .map(|u| Instant::now() < u)
                .unwrap_or(false);
            if suppressed {
                return;
            }
            let len = item.text_len.max(item.text.as_ref().map(|t| t.len()).unwrap_or(0));
            if item.kind == ClipKind::Json && len >= 16 {
                if len >= 2048 {
                    st.chibi.trigger_event(ChibiEvent::BigJson);
                    let (bx, by) = island_burst_origin(island);
                    st.outer_fx.trigger_event_burst(bx, by, "#3b82f6", 16);
                }
                if st.settings.notify.notify_clip_capture && !st.target_expanded {
                    let lbl = format!("{} · {}", format_compact_size(len), item.title);
                    show_drawer(st, island, "clip-json", item.id, lbl);
                }
            } else if st.settings.notify.notify_clip_capture && !st.target_expanded {
                let smart = if item.kind != ClipKind::Image {
                    let full_opt = if item.kind != ClipKind::Json
                        && item.text_len > 12_000
                        && item.text_len <= 2_000_000
                        && item
                            .text
                            .as_deref()
                            .map(|t| t.contains("\\\"") || t.trim_start().starts_with('"'))
                            .unwrap_or(false)
                    {
                        st.db
                            .lock()
                            .ok()
                            .and_then(|d| d.get_clip_full_text(&item.id).ok().flatten())
                    } else {
                        None
                    };
                    let src = full_opt.as_deref().or(item.text.as_deref());
                    src.and_then(inspect_smart_clip)
                } else {
                    None
                };
                if let Some(ins) = smart {
                    if ins.kind == "smart-escaped-json" {
                        st.chibi.trigger_event(ChibiEvent::BigJson);
                        let (bx, by) = island_burst_origin(island);
                        st.outer_fx.trigger_event_burst(bx, by, "#10b981", 14);
                    }
                    show_drawer_full(
                        st,
                        island,
                        ins.kind,
                        item.id,
                        ins.label,
                        ins.primary_btn,
                        ins.secondary_btn,
                        &ins.primary_value,
                        &ins.secondary_value,
                        &ins.detail_text,
                    );
                } else {
                    show_drawer(st, island, "clip", item.id, format!("已收入 · {}", item.title));
                    island.set_side_drawer_icon(clip_kind_side_label(item.kind).into());
                }
            }
        }
        AppMsg::JsonCaptured(meta) => {
            st.captures.retain(|c| c.id != meta.id);
            st.captures.insert(0, meta.clone());
            st.captures.truncate(12);
            push_captures_to_island(st, island);
            if st.palette_active {
                let q = island.get_clip_query().to_string();
                if matches!(parse_palette_mode(&q), Some(PaletteMode::Capture(_))) {
                    sync_palette_to_island(st, island, &q);
                }
            }
            update_pill_widgets(st, island);
            st.chibi.trigger_event(ChibiEvent::BigJson);
            let (bx, by) = island_burst_origin(island);
            st.outer_fx.trigger_event_burst(bx, by, "#3b82f6", 16);

            let nf = &st.settings.notify;
            if nf.notify_json_capture && meta.size_bytes >= (nf.json_notify_min_kb as usize) * 1024 {
                let host = capture_host_display(&meta);
                let lbl = if host.is_empty() {
                    format!("{} · {}", format_compact_size(meta.size_bytes), meta.short_path)
                } else {
                    format!(
                        "{} · {}{}",
                        format_compact_size(meta.size_bytes),
                        host,
                        meta.short_path
                    )
                };
                show_drawer(st, island, "http-json", meta.id, lbl);
            }
        }
        AppMsg::SysStats(stats) => {
            st.sys_stats = stats;
            update_pill_widgets(st, island);
        }
        AppMsg::DragFinished(edge, pct) => {
            if edge.is_side() {
                st.settings.side_offset_pct = pct;
            } else {
                st.settings.top_offset_pct = pct;
            }
            st.hover_cooldown_until = Some(Instant::now() + Duration::from_millis(450));
            st.hover_in_since = None;
            let _ = st.settings_store.save(&st.settings);
        }
        AppMsg::StickyBoundsUpdated { id, x, y, w, h } => {
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == id) {
                sr.record.x = x;
                sr.record.y = y;
                sr.record.width = w.max(200);
                if !sr.record.folded {
                    sr.record.height = h.max(100);
                    sr.expanded_h = sr.record.height;
                }
            }
            save_stickies_to_disk(st);
        }
        AppMsg::TearOffDragResult { .. } => {}
        AppMsg::StickyActionToast { id, msg } => {
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == id) {
                sr.win.set_toast_msg(msg.into());
                sr.toast_until = Some(Instant::now() + Duration::from_millis(1600));
            }
        }
        AppMsg::StickyImageLoaded {
            id,
            rgba,
            width,
            height,
        } => {
            if let Some(sr) = st.stickies.iter_mut().find(|s| s.record.id == id) {
                let preview = build_preview_pixmap(&rgba, width, height, 1280);
                sr.base_rgba = Some((rgba, width, height));
                if let Some(base_pm) = preview {
                    let img = if sr.annotations.is_empty() && sr.annot_draft.is_none() {
                        pixmap_to_slint_image(&base_pm)
                    } else {
                        render_preview_image(
                            &base_pm,
                            &mut sr.preview_work,
                            &sr.annotations,
                            sr.annot_draft.as_ref(),
                        )
                    };
                    sr.preview_base = Some(base_pm);
                    sr.win.set_note_image(img);
                }
            }
        }
        AppMsg::IslandToast(msg) => {
            notify_island(st, island, msg);
        }
        AppMsg::QueueEnqueued(item) => {
            st.suppress_clip_drawer_until = Some(Instant::now() + Duration::from_millis(450));
            st.paste_queue.push_back(QueueEntry {
                clip_id: item.id,
                title: item.title.clone(),
                is_image: item.kind == ClipKind::Image,
            });
            if st.paste_queue.len() > 30 {
                st.paste_queue.pop_front();
            }
            refresh_clips(st, island);
            sync_queue_to_island(st, island);
            let q_len = st.paste_queue.len();
            let short_title: String = item.title.chars().take(14).collect();
            let msg = format!("入队 #{} · {}", q_len, short_title);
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
                show_chibi_bubble(st, island, msg, 1800);
                let (bx, by) = island_burst_origin(island);
                st.outer_fx.trigger_event_burst(bx, by, "#38bdf8", 10);
            } else {
                notify_island(st, island, msg);
            }
        }
        AppMsg::QueuePasted(msg) => {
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
                show_chibi_bubble(st, island, msg, 1800);
                let (bx, by) = island_burst_origin(island);
                st.outer_fx.trigger_event_burst(bx, by, "#10b981", 10);
            } else {
                notify_island(st, island, msg);
            }
        }
        AppMsg::FileHoverChanged(opt_path) => {
            if let Some(p) = opt_path {
                let name = PathBuf::from(&p)
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "文件".into());
                let hint = if is_json_file_path(&p) && !(st.target_expanded && island.get_active_tab() == 1) {
                    format!("松手用大 JSON 引擎打开 · {}", name)
                } else {
                    format!("松手存入暂存台 · {}", name)
                };
                island.set_drop_hover_hint(hint.into());
            } else {
                island.set_drop_hover_hint("".into());
            }
        }
        AppMsg::FilesDropped(paths) => {
            island.set_drop_hover_hint("".into());
            let in_stash_tab = st.target_expanded && island.get_active_tab() == 1;
            if !in_stash_tab && paths.len() == 1 && is_json_file_path(&paths[0]) {
                open_json_file_path(st, island, &paths[0]);
                return;
            }
            let added = st
                .db
                .lock()
                .ok()
                .and_then(|mut d| d.add_stash_files(&paths).ok());
            if let Some(files) = added {
                st.stash_files = files;
                push_stash_to_island(st, island);
                update_pill_widgets(st, island);
                if st.settings.notify.notify_stash_drop && !st.target_expanded {
                    let count = st.stash_files.len();
                    show_drawer(
                        st,
                        island,
                        "stash",
                        format!("stash-{}", Uuid::new_v4().simple()),
                        format!("已暂存文件 · 共 {} 个", count),
                    );
                } else {
                    notify_island(st, island, format!("已暂存 {} 个文件", paths.len()));
                }
            }
        }
        AppMsg::JsonParsed {
            gen,
            capture_id,
            result,
        } => {
            if gen != st.json_parse_gen {
                return;
            }
            island.set_json_loading(false);
            match result {
                Ok((sess, summary)) => {
                    st.active_capture_id = capture_id;
                    push_captures_to_island(st, island);
                    st.json_expanded.clear();
                    st.json_children_cache.clear();
                    st.json_expanded.insert("$".to_string());
                    if let Ok(root_page) = sess.get_children("$", 0, 120) {
                        st.json_children_cache.insert("$".to_string(), root_page);
                    }
                    let mut sum_tag = String::new();
                    let mut sum_tone: i32 = 0;
                    let mut sum_source = summary.source_label.clone();
                    let mut sum_meta = format!(
                        "{} · {} 节点 · 深度 {} · {} ms",
                        format_compact_size(summary.raw_bytes),
                        summary.total_nodes,
                        summary.max_depth,
                        summary.parse_ms
                    );
                    if let Some(cid) = st.active_capture_id.as_deref() {
                        if let Some(meta) = st.captures.iter().find(|c| c.id == cid) {
                            let host = capture_host_display(meta);
                            let unique_hosts: Vec<String> = {
                                let mut v = Vec::new();
                                for c in &st.captures {
                                    let h = capture_host_display(c);
                                    if !v.contains(&h) {
                                        v.push(h);
                                    }
                                }
                                v
                            };
                            let tag_map = compute_host_tag_map(&unique_hosts);
                            if let Some((t, tn)) = tag_map.get(&host) {
                                sum_tag = t.clone();
                                sum_tone = *tn;
                            }
                            sum_source = if host.is_empty() {
                                format!("{} {}", meta.method, meta.short_path)
                            } else {
                                format!("{} {}{}", meta.method, host, meta.short_path)
                            };
                            sum_meta = format!(
                                "{} · {} · {} 节点 · {}",
                                meta.status,
                                format_compact_size(summary.raw_bytes),
                                summary.total_nodes,
                                format_capture_hms(meta.captured_at)
                            );
                        }
                    }
                    if let Some(ed) = summary.editable_text {
                        island.set_json_raw_text(ed.into());
                    }
                    st.json_session = Some(sess);
                    st.json_selected_path = "$".to_string();
                    island.set_json_error("".into());
                    island.set_json_has_doc(true);
                    island.set_json_raw_mode(false);
                    island.set_json_summary_tag(sum_tag.into());
                    island.set_json_summary_tone(sum_tone);
                    island.set_json_summary_line(sum_source.into());
                    island.set_json_summary_meta(sum_meta.into());
                    island.set_json_search_query("".into());
                    island.set_json_showing_search(false);
                    island.set_json_search_stats("".into());
                    rebuild_json_tree_model(st, island);
                    select_json_node(st, island, "$");
                }
                Err(err) => {
                    island.set_json_error(err.into());
                }
            }
        }
        AppMsg::JsonSearchDone { gen, result } => {
            if gen != st.json_search_gen {
                return;
            }
            let stats = format!(
                "{}{} 条命中 · {} ms",
                result.total_matches,
                if result.capped { "+" } else { "" },
                result.elapsed_ms
            );
            island.set_json_search_stats(stats.into());
            let rows: Vec<JsonSearchRow> = result
                .hits
                .into_iter()
                .map(|h| JsonSearchRow {
                    path: h.path.into(),
                    key: h.key.into(),
                    value_type: h.value_type.into(),
                    preview: h.preview.into(),
                    matched_in: h.matched_in.into(),
                })
                .collect();
            island.set_json_search_hits(ModelRc::new(VecModel::from(rows)));
            island.set_json_showing_search(true);
        }
        AppMsg::ForegroundObserved { app, fs_busy } => {
            if let Some(a) = app {
                if !a.is_self && !a.is_transient_shell {
                    let pname = a.process_name.clone();
                    st.last_fg_app = Some(a);
                    on_foreground_app_changed(st, island, &pname);
                }
            }
            st.last_fs_busy = fs_busy;
            evaluate_app_dock_rules(st, island, false);
            if st.island_hwnd != 0
                && !st.island_hidden
                && st.dock_transition.is_none()
                && !st.is_dragging.load(Ordering::Relaxed)
                && !st.is_sticky_dragging.load(Ordering::Relaxed)
            {
                ledge_win32::window::ensure_window_topmost(st.island_hwnd);
            }
        }
        AppMsg::MessageReceived(msg) => {
            handle_incoming_message(st, island, msg, false);
        }
    }
}


fn spawn_tearoff_drag(
    st: &mut AppCore,
    isl: &IslandWindow,
    payload: TearOffPayload,
    hint: Option<&str>,
) {
    if st.island_hwnd == 0
        || st
            .is_sticky_dragging
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return;
    }
    let hwnd = st.island_hwnd;
    let (rx, ry, rw, rh) = st
        .hitbox
        .lock()
        .map(|g| *g)
        .unwrap_or((58.0, 0.0, 964.0, 574.0));
    let tx = st.tx.clone();
    if let Some(msg) = hint {
        if st.target_expanded {
            notify_island(st, isl, msg);
        }
    }
    let _ = std::thread::Builder::new()
        .name("ledge-tearoff".into())
        .spawn(move || {
            let cursor = ledge_win32::window::track_drag_tearoff(hwnd, rx, ry, rw, rh);
            let _ = tx.send(AppMsg::TearOffDragResult { payload, cursor });
        });
}

pub(crate) fn wire_island_callbacks(island: &IslandWindow, core: &Rc<RefCell<AppCore>>) {
    let iw = island.as_weak();

    {
        let c = core.clone();
        let w = iw.clone();
        island.on_toggle_expand(move || {
            if let Some(isl) = w.upgrade() {
                toggle_island_expand(&mut c.borrow_mut(), &isl, false);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_collapse_panel(move || {
            if let Some(isl) = w.upgrade() {
                set_island_expanded(&mut c.borrow_mut(), &isl, false, false);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_toggle_panel_pin(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            st.panel_pinned = !st.panel_pinned;
            isl.set_panel_pinned(st.panel_pinned);
            if st.panel_pinned {
                st.hover_out_since = None;
                notify_island(&mut st, &isl, "已固定面板");
            } else {
                notify_island(&mut st, &isl, "已取消固定");
            }
        });
    }
    {
        let c = core.clone();
        island.on_user_input_activity(move || {
            c.borrow_mut().last_input_activity = Instant::now();
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_open_settings(move || {
            open_or_focus_settings(&c, &w);
        });
    }
    {
        let c = core.clone();
        island.on_start_drag(move |grab_x, grab_y| {
            let st = c.borrow();
            if st.island_hwnd == 0
                || st.is_dragging.swap(true, Ordering::SeqCst)
            {
                return;
            }
            let hwnd = st.island_hwnd;
            let edge = st.effective_dock_edge;
            let (vis_w, vis_h) = st
                .hitbox
                .lock()
                .map(|h| (h.2, h.3))
                .unwrap_or((320.0, 246.0));
            let flag = st.is_dragging.clone();
            let tx = st.tx.clone();
            std::thread::spawn(move || {
                let res = match edge {
                    DockEdge::Top => ledge_win32::window::run_horizontal_drag(
                        hwnd,
                        vis_w,
                        Some(grab_x as f64),
                    ),
                    DockEdge::Right | DockEdge::Left => ledge_win32::window::run_vertical_drag(
                        hwnd,
                        edge == DockEdge::Left,
                        vis_h,
                        Some(grab_y as f64),
                    ),
                };
                flag.store(false, Ordering::SeqCst);
                if let Some(pct) = res {
                    let _ = tx.send(AppMsg::DragFinished(edge, pct));
                }
            });
        });
    }
    {
        let c = core.clone();
        island.on_drawer_hover_changed(move |hov| {
            c.borrow_mut().drawer_hovered = hov;
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_drawer_dismiss(move || {
            let mut st = c.borrow_mut();
            let was_hydrate = st
                .drawer
                .as_ref()
                .map(|d| d.kind == "hydrate")
                .unwrap_or(false);
            if was_hydrate {
                st.sedentary.reminder_active = false;
                st.sedentary.snooze_until = Some(Instant::now() + Duration::from_secs(600));
                if st.settings_visible {
                    sync_health_and_rhythm_stats(&st);
                }
            }
            if !st.target_expanded {
                st.require_hover_exit = true;
                st.hover_in_since = None;
            }
            if let Some(isl) = w.upgrade() {
                if let Some(m) = st.active_msg_notice.as_ref() {
                    let aid = m.resolved_app_id().to_string();
                    if let Some(e) = st.unread_by_app.get_mut(&aid) {
                        *e = e.saturating_sub(1);
                        if *e == 0 {
                            st.unread_by_app.remove(&aid);
                        }
                    }
                }
                dismiss_drawer(&mut st, &isl);
                update_pill_widgets(&mut st, &isl);
            } else {
                st.drawer = None;
                st.drawer_hovered = false;
                st.active_msg_notice = None;
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_drawer_action(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let Some(dr) = st.drawer.take() else { return };
            st.drawer_hovered = false;
            isl.set_drawer_visible(false);
            isl.set_drawer_detail_open(false);
            match dr.kind.as_str() {
                "http-json" => open_capture_in_json_tool(&mut st, &isl, &dr.id),
                "clip-json" => open_clip_in_json_tool(&mut st, &isl, &dr.id),
                "smart-escaped-json" => {
                    if !dr.primary_value.is_empty() {
                        open_raw_json_in_tool(&mut st, &isl, dr.primary_value, "日志反转义 JSON");
                    } else {
                        open_clip_in_json_tool(&mut st, &isl, &dr.id);
                    }
                }
                "stash" => {
                    isl.set_active_tab(1);
                    set_island_expanded(&mut st, &isl, true, false);
                }
                "smart-ts" | "smart-jwt" | "smart-b64" | "smart-url" => {
                    if !dr.primary_value.is_empty() {
                        let _ = ledge_win32::clipboard::write_text_clipboard(&dr.primary_value);
                        if !st.target_expanded {
                            st.require_hover_exit = true;
                            st.hover_in_since = None;
                            show_chibi_bubble(&mut st, &isl, "已复制结果", 1600);
                        } else {
                            notify_island(&mut st, &isl, "已复制结果");
                        }
                    }
                }
                "pomo" => {
                    st.pomo.active = true;
                    st.pomo.running = true;
                    sync_pomo_to_island(&st, &isl);
                }
                "hydrate" => {
                    st.sedentary.active_work_secs = 0.0;
                    st.sedentary.snooze_until = None;
                    st.sedentary.reminder_active = false;
                    st.chibi.trigger_event(ChibiEvent::HeadPat);
                    let (bx, by) = island_burst_origin(&isl);
                    st.outer_fx.trigger_event_burst(bx, by, "#10b981", 14);
                    if !st.target_expanded {
                        st.require_hover_exit = true;
                        st.hover_in_since = None;
                        show_chibi_bubble(&mut st, &isl, "补充水分完成，继续元气满满 ♥", 2000);
                    } else {
                        notify_island(&mut st, &isl, "已记录喝水，久坐计时已重置");
                    }
                    if st.settings_visible {
                        sync_health_and_rhythm_stats(&st);
                    }
                }
                "clip" => {
                    if !dr.id.is_empty() && !dr.id.starts_with("test") {
                        select_clip_detail(&mut st, &isl, &dr.id);
                        isl.set_active_tab(0);
                        set_island_expanded(&mut st, &isl, true, false);
                    }
                }
                "msg-feishu" | "msg-wechat" | "msg-vip" | "msg-spam" => {
                    focus_message_app(&mut st, &isl, &dr.primary_value);
                }
                _ => {}
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_drawer_secondary_action(move || {
            let Some(isl) = w.upgrade() else { return };
            let (kind, sec_val) = {
                let st = c.borrow();
                let Some(d) = st.drawer.as_ref() else {
                    return;
                };
                (d.kind.clone(), d.secondary_value.clone())
            };
            let mut st = c.borrow_mut();
            if kind == "hydrate" {
                st.drawer = None;
                st.drawer_hovered = false;
                isl.set_drawer_visible(false);
                isl.set_drawer_detail_open(false);
                st.sedentary.reminder_active = false;
                st.sedentary.snooze_until = Some(Instant::now() + Duration::from_secs(600));
                if !st.target_expanded {
                    st.require_hover_exit = true;
                    st.hover_in_since = None;
                    show_chibi_bubble(&mut st, &isl, "好的，10 分钟后再提醒你喝水", 1800);
                } else {
                    notify_island(&mut st, &isl, "已顺延 10 分钟后提醒喝水");
                }
                if st.settings_visible {
                    sync_health_and_rhythm_stats(&st);
                }
            } else if kind == "smart-ts" || kind == "smart-escaped-json" {
                st.drawer = None;
                st.drawer_hovered = false;
                isl.set_drawer_visible(false);
                isl.set_drawer_detail_open(false);
                if !sec_val.is_empty() {
                    let _ = ledge_win32::clipboard::write_text_clipboard(&sec_val);
                    let tip = if kind == "smart-escaped-json" {
                        "已复制反转义 JSON"
                    } else {
                        "已复制 ISO 时间"
                    };
                    if !st.target_expanded {
                        st.require_hover_exit = true;
                        st.hover_in_since = None;
                        show_chibi_bubble(&mut st, &isl, tip, 1600);
                    } else {
                        notify_island(&mut st, &isl, tip);
                    }
                }
            } else if let Some(dr) = &mut st.drawer {
                dr.detail_open = !dr.detail_open;
                let open = dr.detail_open;
                isl.set_drawer_detail_open(open);
                isl.set_drawer_secondary_label(if open { "收起" } else { "预览" }.into());
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pill_open_messages(move |app| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                let app_s = app.as_str().trim();
                // Keep unread messages visible inside Message Center until user clicks "打开" or switches to the app!
                let filter = if app_s.is_empty() || app_s == "all" {
                    clear_all_unread(&mut st, &isl);
                    "all"
                } else {
                    clear_app_badge_only(&mut st, &isl, app_s);
                    app_s
                };
                isl.set_msg_filter(filter.into());
                isl.set_msg_inbox_open(true);
                set_island_expanded(&mut st, &isl, true, false);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pill_clear_app_messages(move |app| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                let app_s = app.as_str().trim();
                if app_s.is_empty() || app_s == "all" {
                    clear_all_unread(&mut st, &isl);
                } else {
                    clear_app_unread(&mut st, &isl, app_s);
                }
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_msg_delete(move |id| {
            if let Some(isl) = w.upgrade() {
                delete_recent_message(&mut c.borrow_mut(), &isl, id.as_str());
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_msg_focus(move |id| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                isl.set_msg_inbox_open(false);
                if st.target_expanded {
                    set_island_expanded(&mut st, &isl, false, false);
                }
                focus_message_app(&mut st, &isl, id.as_str());
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_msg_start_drag_pin(move |id| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                spawn_tearoff_drag(
                    &mut st,
                    &isl,
                    TearOffPayload::Message(id.to_string()),
                    Some("拖出即可把对话贴到桌面"),
                );
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_msg_clear(move || {
            if let Some(isl) = w.upgrade() {
                clear_recent_messages(&mut c.borrow_mut(), &isl);
                isl.set_msg_inbox_open(false);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_queue_enqueue_clip(move |id| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if let Some(clip) = st.clips.iter().find(|x| x.id == id.as_str()).cloned() {
                st.paste_queue.push_back(QueueEntry {
                    clip_id: clip.id,
                    title: clip.title.clone(),
                    is_image: clip.kind == ClipKind::Image,
                });
                if st.paste_queue.len() > 30 {
                    st.paste_queue.pop_front();
                }
                sync_queue_to_island(&st, &isl);
                let q_len = st.paste_queue.len();
                notify_island(&mut st, &isl, format!("已入队 · 待粘共 {} 项", q_len));
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_queue_paste_next(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if !st.target_expanded {
                st.require_hover_exit = true;
                st.hover_in_since = None;
            }
            paste_queue_next(&mut st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_queue_clear(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            st.paste_queue.clear();
            sync_queue_to_island(&st, &isl);
            if !st.target_expanded {
                st.require_hover_exit = true;
                st.hover_in_since = None;
                show_chibi_bubble(&mut st, &isl, "已清空待粘队列", 1400);
            } else {
                notify_island(&mut st, &isl, "已清空待粘队列");
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pill_open_pomo(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            isl.set_active_tab(2);
            isl.set_active_tool(3);
            set_island_expanded(&mut st, &isl, true, false);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pomo_toggle(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            st.pomo.active = true;
            st.pomo.running = !st.pomo.running;
            sync_pomo_to_island(&st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pomo_reset(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            st.pomo.running = false;
            st.pomo.active = false;
            st.pomo.is_break = false;
            let mins = st.pomo.preset_mins.max(1);
            st.pomo.total_secs = (mins as f32) * 60.0;
            st.pomo.remain_secs = st.pomo.total_secs;
            st.pomo.last_displayed_sec = mins * 60;
            sync_pomo_to_island(&st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pomo_skip(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            st.pomo.is_break = !st.pomo.is_break;
            let mins = if st.pomo.is_break { 5 } else { st.pomo.preset_mins.max(1) };
            st.pomo.total_secs = (mins as f32) * 60.0;
            st.pomo.remain_secs = st.pomo.total_secs;
            st.pomo.last_displayed_sec = mins * 60;
            st.pomo.active = true;
            st.pomo.running = true;
            sync_pomo_to_island(&st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pomo_set_preset(move |mins, is_break| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let m = mins.clamp(1, 120);
            if !is_break {
                st.pomo.preset_mins = m;
            }
            st.pomo.is_break = is_break;
            st.pomo.total_secs = (m as f32) * 60.0;
            st.pomo.remain_secs = st.pomo.total_secs;
            st.pomo.last_displayed_sec = m * 60;
            st.pomo.active = true;
            st.pomo.running = true;
            sync_pomo_to_island(&st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pill_open_latest_capture(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if let Some(first_id) = st.captures.first().map(|x| x.id.clone()) {
                open_capture_in_json_tool(&mut st, &isl, &first_id);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pill_open_stash(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            isl.set_active_tab(1);
            set_island_expanded(&mut st, &isl, true, false);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_pill_recopy_latest_clip(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if let Some(first_id) = st.clips.first().map(|x| x.id.clone()) {
                let msg = paste_or_copy_clip(&st, &first_id, true);
                show_drawer(&mut st, &isl, "clip", format!("re-{}", Uuid::new_v4().simple()), msg);
            }
        });
    }

    // Clipboard tab & Unified Command Palette callbacks
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_search_changed(move |_| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                refresh_clips(&mut st, &isl);
                isl.set_clip_scroll_y(0.0);
                if !st.palette_active {
                    if let Some(first_id) = st.clips.first().map(|x| x.id.clone()) {
                        select_clip_detail(&mut st, &isl, &first_id);
                    } else {
                        st.selected_clip_id.clear();
                        isl.set_selected_clip_id("".into());
                    }
                }
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_palette_clear(move || {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                isl.set_clip_query("".into());
                refresh_clips(&mut st, &isl);
                isl.set_clip_scroll_y(0.0);
                if let Some(first_id) = st.clips.first().map(|x| x.id.clone()) {
                    select_clip_detail(&mut st, &isl, &first_id);
                }
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_select(move |id| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                if st.palette_active {
                    select_palette_entry(&mut st, &isl, id.as_str());
                } else {
                    select_clip_detail(&mut st, &isl, id.as_str());
                }
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_hover_select(move |id| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
                if st
                    .keyboard_nav_until
                    .map(|u| Instant::now() < u)
                    .unwrap_or(false)
                {
                    return;
                }
                if st.selected_clip_id != id.as_str() {
                    if st.palette_active {
                        select_palette_entry(&mut st, &isl, id.as_str());
                    } else {
                        select_clip_detail(&mut st, &isl, id.as_str());
                    }
                }
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_move_selection(move |delta| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let ids: Vec<String> = if st.palette_active {
                st.palette_entries.iter().map(|e| e.id.clone()).collect()
            } else {
                st.clips.iter().map(|x| x.id.clone()).collect()
            };
            if ids.is_empty() {
                return;
            }
            let cur_idx = ids
                .iter()
                .position(|id| id == &st.selected_clip_id)
                .map(|i| i as i32)
                .unwrap_or(if delta > 0 { -1 } else { ids.len() as i32 });
            let len = ids.len() as i32;
            let next_idx = (cur_idx + delta).rem_euclid(len) as usize;
            let next_id = ids[next_idx].clone();
            let now = Instant::now();
            st.last_input_activity = now;
            st.keyboard_nav_until = Some(now + Duration::from_millis(280));
            if st.palette_active {
                select_palette_entry(&mut st, &isl, &next_id);
            } else {
                select_clip_detail(&mut st, &isl, &next_id);
            }

            let row_h = 38.0_f32;
            let item_top = next_idx as f32 * row_h;
            let item_bot = item_top + row_h;
            let vp_y = isl.get_clip_scroll_y();
            let vis_h = isl.get_clip_visible_h().max(128.0);
            let view_top = -vp_y;
            let view_bot = view_top + vis_h;
            if item_top < view_top {
                isl.set_clip_scroll_y(-item_top);
            } else if item_bot > view_bot {
                isl.set_clip_scroll_y(-(item_bot - vis_h));
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_paste_selected(move |shift_plain| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.palette_active {
                let target_id = if !st.selected_clip_id.is_empty() {
                    st.selected_clip_id.clone()
                } else if let Some(first) = st.palette_entries.first() {
                    first.id.clone()
                } else {
                    return;
                };
                execute_palette_entry(&mut st, &isl, &target_id, shift_plain);
                return;
            }
            let target_id = if !st.selected_clip_id.is_empty() {
                st.selected_clip_id.clone()
            } else if let Some(first) = st.clips.first() {
                first.id.clone()
            } else {
                return;
            };
            paste_clip_and_maybe_collapse(&mut st, &isl, &target_id, false);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_paste_index(move |idx| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.palette_active {
                if let Some(entry) = st.palette_entries.get(idx.max(0) as usize) {
                    let id = entry.id.clone();
                    execute_palette_entry(&mut st, &isl, &id, false);
                }
                return;
            }
            if let Some(item) = st.clips.get(idx.max(0) as usize) {
                let id = item.id.clone();
                paste_clip_and_maybe_collapse(&mut st, &isl, &id, false);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_start_drag_pin(move |id| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.palette_active {
                return;
            }
            spawn_tearoff_drag(
                &mut st,
                &isl,
                TearOffPayload::Clip(id.to_string()),
                Some("拖出面板即可贴到桌面"),
            );
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_paste(move |id, copy_only| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.palette_active {
                execute_palette_entry(&mut st, &isl, id.as_str(), copy_only);
            } else {
                paste_clip_and_maybe_collapse(&mut st, &isl, id.as_str(), copy_only);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_toggle_pin(move |id| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if let Ok(mut d) = st.db.lock() {
                let _ = d.toggle_pin(id.as_str());
            }
            refresh_clips(&mut st, &isl);
            select_clip_detail(&mut st, &isl, id.as_str());
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_delete(move |id| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if let Ok(mut d) = st.db.lock() {
                let _ = d.delete_clip(id.as_str());
            }
            if st.selected_clip_id == id.as_str() {
                st.selected_clip_id.clear();
                isl.set_selected_clip_id("".into());
            }
            refresh_clips(&mut st, &isl);
            notify_island(&mut st, &isl, "已删除记录");
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_clear_unpinned(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let removed = st
                .db
                .lock()
                .ok()
                .and_then(|mut d| d.clear_unpinned().ok())
                .unwrap_or(0);
            refresh_clips(&mut st, &isl);
            notify_island(&mut st, &isl, format!("已清理 {} 条未置顶记录", removed));
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_open_json(move |id| {
            if let Some(isl) = w.upgrade() {
                open_clip_in_json_tool(&mut c.borrow_mut(), &isl, id.as_str());
            }
        });
    }

    // Stash tab callbacks
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_stash_pick_files(move || {
            c.borrow_mut().modal_dialog_open = true;
            let picked = rfd::FileDialog::new().pick_files();
            c.borrow_mut().modal_dialog_open = false;
            if let Some(paths) = picked {
                let strs: Vec<String> = paths
                    .into_iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect();
                if let Some(isl) = w.upgrade() {
                    let mut st = c.borrow_mut();
                    let added = st
                        .db
                        .lock()
                        .ok()
                        .and_then(|mut d| d.add_stash_files(&strs).ok());
                    if let Some(files) = added {
                        st.stash_files = files;
                    }
                    push_stash_to_island(&st, &isl);
                    update_pill_widgets(&mut st, &isl);
                    notify_island(&mut st, &isl, format!("已暂存 {} 个文件", strs.len()));
                }
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_stash_start_drag_file(move |path, name, size_label| {
            let Some(isl) = w.upgrade() else { return };
            let path_s = path.to_string();
            let name_s = name.to_string();
            let size_s = size_label.to_string();
            if path_s.trim().is_empty() {
                return;
            }
            let flag = {
                let mut st = c.borrow_mut();
                if st
                    .is_sticky_dragging
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    return;
                }
                if st.target_expanded || st.morph > 0.05 {
                    st.target_expanded = false;
                    st.morph = 0.0;
                    st.morph_from = 0.0;
                    st.morph_elapsed = 1.0;
                    st.panel_pinned = false;
                    st.expanded_had_foreground = false;
                    st.require_hover_exit = true;
                    st.hover_cooldown_until = Some(Instant::now() + Duration::from_millis(500));
                    isl.set_panel_pinned(false);
                    isl.set_morph_progress(0.0);
                    isl.set_expanded(false);
                    if st.island_hwnd != 0 {
                        st.last_hittest = false;
                        let _ = isl.window().with_winit_window(|ww| ww.set_cursor_hittest(false));
                        ledge_win32::window::apply_island_styles(st.island_hwnd, false, false);
                        position_island_window(&st, &isl, false, false);
                    }
                }
                st.is_sticky_dragging.clone()
            };
            let outcome = ledge_win32::files::start_smart_file_drag(&path_s, true);
            flag.store(false, Ordering::Release);
            match outcome {
                SmartFileDragOutcome::PinToDesktop(x, y) => {
                    pin_file_to_desktop_at(&c, &w, &path_s, &name_s, &size_s, x, y);
                }
                SmartFileDragOutcome::DroppedExternal => {
                    let mut st = c.borrow_mut();
                    st.chibi.trigger_event(ChibiEvent::HeadPat);
                    let (bx, by) = island_burst_origin(&isl);
                    st.outer_fx.trigger_event_burst(bx, by, "#10b981", 12);
                }
                SmartFileDragOutcome::Cancelled => {}
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_stash_copy_file(move |path| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            match ledge_win32::files::copy_files_to_clipboard(&[path.to_string()]) {
                Ok(n) => notify_island(&mut st, &isl, format!("已复制 {} 个文件到粘贴板", n)),
                Err(e) => notify_island(&mut st, &isl, e.to_string()),
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_stash_copy_all(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let valid: Vec<String> = st
                .stash_files
                .iter()
                .filter(|f| f.exists)
                .map(|f| f.path.clone())
                .collect();
            match ledge_win32::files::copy_files_to_clipboard(&valid) {
                Ok(n) => notify_island(&mut st, &isl, format!("已复制全部 {} 个文件", n)),
                Err(e) => notify_island(&mut st, &isl, e.to_string()),
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_stash_remove_file(move |id| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let updated = st.db.lock().ok().map(|mut d| {
                let _ = d.remove_stash_file(id.as_str());
                d.list_stash_files().unwrap_or_default()
            });
            if let Some(files) = updated {
                st.stash_files = files;
            }
            push_stash_to_island(&st, &isl);
            update_pill_widgets(&mut st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_stash_clear_all(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if let Ok(mut d) = st.db.lock() {
                let _ = d.clear_stash_files();
            }
            st.stash_files.clear();
            push_stash_to_island(&st, &isl);
            update_pill_widgets(&mut st, &isl);
            notify_island(&mut st, &isl, "已清空暂存文件");
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_note_edited(move |txt| {
            let mut st = c.borrow_mut();
            st.note.content = txt.to_string();
            st.note_dirty_since = Some(Instant::now());
            if let Some(isl) = w.upgrade() {
                isl.set_note_saved_hint("保存中…".into());
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_note_start_drag_pin(move |txt| {
            let Some(isl) = w.upgrade() else { return };
            let trimmed = txt.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            let mut st = c.borrow_mut();
            spawn_tearoff_drag(
                &mut st,
                &isl,
                TearOffPayload::Note(trimmed),
                Some("拖出面板即可把便签贴到桌面"),
            );
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_copy_plain(move |txt| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let _ = ledge_win32::clipboard::write_text_clipboard(txt.as_str());
            notify_island(&mut st, &isl, "已复制到粘贴板");
        });
    }

    // Large JSON Inspector callbacks
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_load_clipboard(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            match ledge_win32::clipboard::read_text_clipboard(32_000_000) {
                Ok(raw) if !raw.trim().is_empty() => {
                    spawn_json_parse(&mut st, &isl, raw, "系统粘贴板".into(), None);
                }
                Ok(_) => isl.set_json_error("粘贴板为空".into()),
                Err(e) => isl.set_json_error(e.to_string().into()),
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_load_file(move || {
            c.borrow_mut().modal_dialog_open = true;
            let picked = rfd::FileDialog::new()
                .add_filter("JSON / 文本文件", &["json", "txt", "log"])
                .pick_file();
            c.borrow_mut().modal_dialog_open = false;
            if let Some(path) = picked {
                let Some(isl) = w.upgrade() else { return };
                let mut st = c.borrow_mut();
                match std::fs::read_to_string(&path) {
                    Ok(raw) => {
                        let name = path
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "文件".into());
                        spawn_json_parse(&mut st, &isl, raw, name, None);
                    }
                    Err(e) => isl.set_json_error(format!("读取失败: {}", e).into()),
                }
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_load_capture(move |id| {
            if let Some(isl) = w.upgrade() {
                open_capture_in_json_tool(&mut c.borrow_mut(), &isl, id.as_str());
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_delete_capture(move |id| {
            let Some(isl) = w.upgrade() else { return };
            let id_s = id.to_string();
            let mut st = c.borrow_mut();
            if let Ok(mut s) = st.capture_store.lock() {
                s.remove(&id_s);
            }
            st.captures.retain(|item| item.id != id_s);
            if !st.capture_host_filter.is_empty()
                && !st
                    .captures
                    .iter()
                    .any(|item| capture_host_display(item) == st.capture_host_filter)
            {
                st.capture_host_filter.clear();
            }
            if st.active_capture_id.as_deref() == Some(id_s.as_str()) {
                st.active_capture_id = None;
                reset_json_inspector_view(&mut st, &isl);
            }
            push_captures_to_island(&st, &isl);
            update_pill_widgets(&mut st, &isl);
            notify_island(&mut st, &isl, "已删除该条捕获记录");
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_set_host_filter(move |host| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            st.capture_host_filter = host.to_string();
            push_captures_to_island(&st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_clear_captures(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.capture_host_filter.is_empty() {
                if let Ok(mut s) = st.capture_store.lock() {
                    s.clear();
                }
                st.captures.clear();
                if st.active_capture_id.take().is_some() {
                    reset_json_inspector_view(&mut st, &isl);
                }
                push_captures_to_island(&st, &isl);
                update_pill_widgets(&mut st, &isl);
                notify_island(&mut st, &isl, "已清空全部捕获记录");
            } else {
                let target_host = st.capture_host_filter.clone();
                let to_remove: Vec<String> = st
                    .captures
                    .iter()
                    .filter(|item| capture_host_display(item) == target_host)
                    .map(|item| item.id.clone())
                    .collect();
                if let Ok(mut s) = st.capture_store.lock() {
                    for rid in &to_remove {
                        s.remove(rid);
                    }
                }
                st.captures
                    .retain(|item| capture_host_display(item) != target_host);
                if st
                    .active_capture_id
                    .as_ref()
                    .map(|aid| to_remove.iter().any(|r| r == aid))
                    .unwrap_or(false)
                {
                    st.active_capture_id = None;
                    reset_json_inspector_view(&mut st, &isl);
                }
                st.capture_host_filter.clear();
                push_captures_to_island(&st, &isl);
                update_pill_widgets(&mut st, &isl);
                notify_island(&mut st, &isl, "已清空当前域名下的捕获记录");
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_copy_full(move |pretty| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let mode = if pretty { "pretty" } else { "minify" };
            let res = st
                .json_session
                .as_ref()
                .ok_or_else(|| "请先载入 JSON".to_string())
                .and_then(|s| s.serialize_node_for_copy("$", mode));
            match res {
                Ok(txt) => {
                    let _ = ledge_win32::clipboard::write_text_clipboard(&txt);
                    notify_island(
                        &mut st,
                        &isl,
                        if pretty { "已复制格式化全文" } else { "已复制压缩全文" },
                    );
                }
                Err(e) => notify_island(&mut st, &isl, e),
            }
        });
    }
    {
        let w = iw.clone();
        island.on_json_toggle_mode(move |raw| {
            if let Some(isl) = w.upgrade() {
                isl.set_json_raw_mode(raw);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_parse_raw(move |raw| {
            if let Some(isl) = w.upgrade() {
                spawn_json_parse(&mut c.borrow_mut(), &isl, raw.to_string(), "原文编辑".into(), None);
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_format_raw(move |pretty| {
            let Some(isl) = w.upgrade() else { return };
            let raw = isl.get_json_raw_text().to_string();
            match format_json(&raw, pretty) {
                Ok(out) => {
                    isl.set_json_raw_text(out.into());
                    notify_island(&mut c.borrow_mut(), &isl, if pretty { "已格式化" } else { "已压缩" });
                }
                Err(e) => notify_island(&mut c.borrow_mut(), &isl, e),
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_search_changed(move |query, scope| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let q = query.trim().to_string();
            if q.is_empty() {
                isl.set_json_showing_search(false);
                isl.set_json_search_stats("".into());
                return;
            }
            st.json_search_gen += 1;
            let gen = st.json_search_gen;
            if let Some(sess) = &st.json_session {
                let res = sess.search(&q, scope.as_str(), 180);
                let _ = st.tx.send(AppMsg::JsonSearchDone { gen, result: res });
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_copy_search_values(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let q = isl.get_json_search_query().to_string();
            let sc = isl.get_json_search_scope().to_string();
            if let Some(sess) = &st.json_session {
                let out = sess.collect_search_values(&q, &sc, 500);
                let _ = ledge_win32::clipboard::write_text_clipboard(&out);
                notify_island(&mut st, &isl, "已批量复制全部命中值");
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_node_toggle(move |path| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let p = path.to_string();
            if st.json_expanded.contains(&p) {
                st.json_expanded.remove(&p);
            } else {
                st.json_expanded.insert(p.clone());
                if !st.json_children_cache.contains_key(&p) {
                    if let Some(sess) = &st.json_session {
                        if let Ok(page) = sess.get_children(&p, 0, 120) {
                            st.json_children_cache.insert(p, page);
                        }
                    }
                }
            }
            rebuild_json_tree_model(&st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_node_select(move |path| {
            if let Some(isl) = w.upgrade() {
                select_json_node(&mut c.borrow_mut(), &isl, path.as_str());
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_load_more(move |parent, offset| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let p = parent.to_string();
            if let Some(sess) = &st.json_session {
                if let Ok(next_page) = sess.get_children(&p, offset.max(0) as usize, 120) {
                    if let Some(existing) = st.json_children_cache.get_mut(&p) {
                        existing.items.extend(next_page.items);
                        existing.has_more = next_page.has_more;
                    } else {
                        st.json_children_cache.insert(p, next_page);
                    }
                }
            }
            rebuild_json_tree_model(&st, &isl);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_copy_node(move |path, pretty| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let mode = if pretty { "pretty" } else { "raw" };
            let res = st
                .json_session
                .as_ref()
                .ok_or_else(|| "无 JSON 会话".to_string())
                .and_then(|s| s.serialize_node_for_copy(path.as_str(), mode));
            match res {
                Ok(txt) => {
                    let _ = ledge_win32::clipboard::write_text_clipboard(&txt);
                    notify_island(&mut st, &isl, "已复制节点内容");
                }
                Err(e) => notify_island(&mut st, &isl, e),
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_json_parse_nested(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let path = st.json_selected_path.clone();
            let nested = st
                .json_session
                .as_ref()
                .and_then(|s| s.extract_nested_json_string(&path).ok());
            if let Some(raw) = nested {
                spawn_json_parse(&mut st, &isl, raw, format!("嵌套 {}", path), None);
            }
        });
    }

    // Timestamp & Quick Commands callbacks
    {
        let w = iw.clone();
        island.on_ts_convert(move |val| {
            let Some(isl) = w.upgrade() else { return };
            let trimmed = val.trim();
            let res = if trimmed.is_empty() {
                Ok(now_timestamp())
            } else {
                convert_timestamp(trimmed)
            };
            match res {
                Ok(r) => {
                    isl.set_ts_error("".into());
                    isl.set_ts_out_local(r.local_formatted.into());
                    isl.set_ts_out_utc(r.iso_utc.into());
                    isl.set_ts_out_sec(r.seconds.to_string().into());
                    isl.set_ts_out_ms(r.milliseconds.to_string().into());
                }
                Err(e) => {
                    isl.set_ts_error(e.into());
                    isl.set_ts_out_local("".into());
                }
            }
        });
    }
    {
        let w = iw.clone();
        island.on_ts_use_now(move || {
            let Some(isl) = w.upgrade() else { return };
            let res = now_timestamp();
            isl.set_ts_input("".into());
            isl.set_ts_error("".into());
            isl.set_ts_out_local(res.local_formatted.into());
            isl.set_ts_out_utc(res.iso_utc.into());
            isl.set_ts_out_sec(res.seconds.to_string().into());
            isl.set_ts_out_ms(res.milliseconds.to_string().into());
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_cmd_add(move |name, kind, val| {
            let Some(isl) = w.upgrade() else { return };
            let n = name.trim().to_string();
            let v = val.trim().to_string();
            if n.is_empty() || v.is_empty() {
                return;
            }
            let mut st = c.borrow_mut();
            let cmd = QuickCommand {
                id: Uuid::new_v4().simple().to_string(),
                name: n,
                description: String::new(),
                command: v,
                kind: kind.to_string(),
                enabled: true,
            };
            let updated = st
                .db
                .lock()
                .ok()
                .and_then(|mut d| d.upsert_quick_command(&cmd).ok());
            if let Some(list) = updated {
                st.quick_cmds = list;
            }
            push_quick_cmds_to_island(&st, &isl);
            if st.palette_active {
                let q = isl.get_clip_query().to_string();
                if matches!(parse_palette_mode(&q), Some(PaletteMode::QuickCommand(_))) {
                    sync_palette_to_island(&mut st, &isl, &q);
                }
            }
            isl.set_new_cmd_name("".into());
            isl.set_new_cmd_value("".into());
            notify_island(&mut st, &isl, "已添加快捷指令");
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_cmd_exec(move |kind, cmd| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let msg = if kind == "snippet" {
                let _ = ledge_win32::clipboard::write_text_clipboard(cmd.as_str());
                st.paste_tracker
                    .paste_into_last_target()
                    .unwrap_or_else(|_| "片段已复制到粘贴板".into())
            } else {
                match ledge_win32::files::run_quick_command(kind.as_str(), cmd.as_str()) {
                    Ok(()) => "已执行快捷指令".into(),
                    Err(e) => e.to_string(),
                }
            };
            notify_island(&mut st, &isl, msg);
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_cmd_delete(move |id| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let updated = st
                .db
                .lock()
                .ok()
                .and_then(|mut d| d.delete_quick_command(id.as_str()).ok());
            if let Some(list) = updated {
                st.quick_cmds = list;
            }
            push_quick_cmds_to_island(&st, &isl);
            if st.palette_active {
                let q = isl.get_clip_query().to_string();
                if matches!(parse_palette_mode(&q), Some(PaletteMode::QuickCommand(_))) {
                    sync_palette_to_island(&mut st, &isl, &q);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_bubble_and_clip_labels_stay_concise_and_themed() {
        assert_eq!(clip_kind_side_label(ClipKind::Text), "文本");
        assert_eq!(clip_kind_side_label(ClipKind::Image), "图片");
        assert_eq!(clip_kind_side_label(ClipKind::Url), "链接");
        assert_eq!(clip_kind_side_label(ClipKind::Code), "代码");
        assert_eq!(clip_kind_side_label(ClipKind::Command), "命令");

        assert_eq!(
            derive_side_bubble("入队 #3 · some long preview text"),
            ("sky", "+1".into(), "队列 3".into(), "已入队".into())
        );
        assert_eq!(
            derive_side_bubble("已粘出 hello · 剩 2 项"),
            ("emerald", "出队".into(), "剩 2 项".into(), "已粘贴".into())
        );
        assert_eq!(
            derive_side_bubble("已粘出 hello · 队列已全部粘完"),
            ("emerald", "OK".into(), "已粘完".into(), "队列空".into())
        );
        assert_eq!(
            derive_side_bubble("夜深了，记得喝口水歇会儿"),
            ("sky", "夜深".into(), "歇会儿".into(), "喝口水".into())
        );
        assert_eq!(
            derive_side_bubble("高负载冲刺中！"),
            ("amber", "CPU".into(), "高负载".into(), "冲刺中".into())
        );
        assert_eq!(
            derive_side_bubble("摸头充能完成 ♥"),
            ("rose", "♥".into(), "充能完成".into(), String::new())
        );
        assert_eq!(
            derive_side_bubble("补充水分完成，继续元气满满 ♥"),
            ("emerald", "水".into(), "已补水".into(), "元气满满".into())
        );
        assert_eq!(
            derive_side_bubble("好的，10 分钟后再提醒你喝水"),
            ("sky", "水".into(), "10分后".into(), "再提醒".into())
        );
    }
}

