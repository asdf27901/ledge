use crate::chibi_engine::ChibiEvent;
use crate::clipboard_ctrl::{
    copy_and_enqueue_selection, paste_queue_next, refresh_clips, select_clip_detail,
};
use crate::island_ctrl::{
    apply_theme_only, dismiss_drawer, ensure_island_win32_ready, flush_pending_dock_switch,
    handle_app_msg, island_burst_origin, notify_settings, position_island_window,
    set_island_expanded, show_chibi_bubble, show_drawer_full, step_dock_transition,
    sync_pomo_to_island, toggle_island_expand, update_clock_and_timestamp, update_pill_widgets,
};
use crate::msg_ctrl::tick_messaging;
use crate::settings_ctrl::{
    open_or_focus_settings, prewarm_settings_offscreen, sync_health_and_rhythm_stats,
    sync_proxy_status_to_settings, trigger_hydrate_reminder,
};
use crate::state::{
    bench_log, extract_hwnd, make_tiny_dummy_image, resolved_is_dark, AppCore, AppMsg,
    TearOffPayload,
};
use crate::sticky_mgr::{
    handle_tearoff_drag_result, prewarm_spare_sticky, restore_persisted_stickies,
};
use crate::tray::TrayAction;
use crate::IslandWindow;

use chrono::{Datelike, Local, Timelike};
use ledge_core::DockEdge;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub(crate) fn run_frame_tick(
    core_tick: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    frame_counter: &mut u64,
) {
    *frame_counter = frame_counter.wrapping_add(1);
    let frame_counter = *frame_counter;
    let Some(island) = island_weak.upgrade() else {
        return;
    };
    let mut st = core_tick.borrow_mut();
    ensure_island_win32_ready(&mut st, &island);
    let now = Instant::now();
    let dt = now.duration_since(st.last_frame_ts).as_secs_f32().clamp(0.001, 0.05);
    st.last_frame_ts = now;

    // 1. Poll Global Hotkeys (island toggle + FIFO queue copy/paste)
    let (toggle_hk, queue_copy_hk, queue_hk) = st.hotkey.poll_events();
    if toggle_hk {
        toggle_island_expand(&mut st, &island, true);
    }
    if queue_copy_hk {
        copy_and_enqueue_selection(&mut st, &island);
    }
    if queue_hk {
        paste_queue_next(&mut st, &island);
    }

    // 2. Poll Tray Icon & Menu
    let tray_actions = st.tray.poll_actions();
    for act in tray_actions {
        match act {
            TrayAction::ToggleExpand => toggle_island_expand(&mut st, &island, false),
            TrayAction::OpenSettings => {
                drop(st);
                open_or_focus_settings(&core_tick, &island_weak);
                return;
            }
            TrayAction::Quit => {
                let _ = slint::quit_event_loop();
                return;
            }
        }
    }

    // 3. Drain background channel messages (defer TearOffDragResult until after dropping st borrow)
    let mut incoming = Vec::new();
    while let Ok(msg) = st.rx.try_recv() {
        incoming.push(msg);
    }
    let mut pending_tearoffs: Vec<(TearOffPayload, Option<(i32, i32, bool)>)> = Vec::new();
    for msg in incoming {
        if let AppMsg::TearOffDragResult { payload, cursor } = msg {
            pending_tearoffs.push((payload, cursor));
        } else {
            handle_app_msg(&mut st, &island, msg);
        }
    }

    // 4. Debounced auto-save for Scratchpad note (400ms)
    if let Some(dirty_ts) = st.note_dirty_since {
        if now.duration_since(dirty_ts) >= Duration::from_millis(400) {
            st.note_dirty_since = None;
            let id = st.note.id.clone();
            let title = st.note.title.clone();
            let content = st.note.content.clone();
            let saved_note = st
                .db
                .lock()
                .ok()
                .and_then(|mut d| d.save_note(&id, &title, &content).ok());
            if let Some(saved) = saved_note {
                st.note = saved;
            }
            island.set_note_saved_hint("已自动保存".into());
            update_pill_widgets(&mut st, &island);
        }
    }

    // 4b. Debounced clipboard history pruning after max_history changes in Settings (650ms)
    if let Some(prune_at) = st.pending_prune_at {
        if now >= prune_at {
            st.pending_prune_at = None;
            let cap = st.settings.max_history.clamp(30, 2000);
            let removed = st
                .db
                .lock()
                .ok()
                .and_then(|mut d| d.prune_to_capacity(cap).ok())
                .unwrap_or(0);
            refresh_clips(&mut st, &island);
            if !st.selected_clip_id.is_empty()
                && !st.clips.iter().any(|c| c.id == st.selected_clip_id)
            {
                let next_id = st.clips.first().map(|c| c.id.clone()).unwrap_or_default();
                select_clip_detail(&mut st, &island, &next_id);
            }
            if removed > 0 {
                notify_settings(
                    &mut st,
                    format!("已按 {} 条上限清理 {} 条最早的未置顶记录", cap, removed),
                );
            }
        }
    }

    // 5. Clear expired toasts
    if let Some(until) = st.toast_until {
        if now >= until {
            st.toast_until = None;
            island.set_toast_msg("".into());
        }
    }
    if let Some(until) = st.settings_toast_until {
        if now >= until {
            st.settings_toast_until = None;
            if let Some(sw) = &st.settings_win {
                sw.set_toast_msg("".into());
            }
        }
    }
    if let Some(until) = st.chibi_bubble_until {
        if now >= until {
            st.chibi_bubble_until = None;
            island.set_chibi_bubble("".into());
        }
    }

    // 5b. Tick Dynamic Island Pomodoro timer
    if st.pomo.running {
        st.pomo.remain_secs = (st.pomo.remain_secs - dt).max(0.0);
        let disp = st.pomo.remain_secs.ceil() as i32;
        if disp != st.pomo.last_displayed_sec {
            st.pomo.last_displayed_sec = disp;
            sync_pomo_to_island(&st, &island);
        }
        if st.pomo.remain_secs <= 0.0 {
            st.pomo.running = false;
            if !st.pomo.is_break {
                st.pomo.rounds_done += 1;
                st.pomo.is_break = true;
                st.pomo.total_secs = 5.0 * 60.0;
                st.pomo.remain_secs = st.pomo.total_secs;
                st.pomo.last_displayed_sec = 5 * 60;
                sync_pomo_to_island(&st, &island);
                st.chibi.trigger_event(ChibiEvent::PomodoroDone);
                let (bx, by) = island_burst_origin(&island);
                st.outer_fx.trigger_event_burst(bx, by, "#10b981", 22);
                show_drawer_full(
                    &mut st,
                    &island,
                    "pomo",
                    "pomo-break".into(),
                    "专注完成 · 休息 5 分钟喝口水".into(),
                    "开始休息",
                    "",
                    "",
                    "",
                    "",
                );
            } else {
                st.pomo.is_break = false;
                let mins = st.pomo.preset_mins.max(1);
                st.pomo.total_secs = (mins as f32) * 60.0;
                st.pomo.remain_secs = st.pomo.total_secs;
                st.pomo.last_displayed_sec = mins * 60;
                sync_pomo_to_island(&st, &island);
                st.chibi.trigger_event(ChibiEvent::PomodoroDone);
                let (bx, by) = island_burst_origin(&island);
                st.outer_fx.trigger_event_burst(bx, by, "#0ea5e9", 18);
                show_drawer_full(
                    &mut st,
                    &island,
                    "pomo",
                    "pomo-focus".into(),
                    "休息结束 · 准备新一轮专注".into(),
                    "开始专注",
                    "",
                    "",
                    "",
                    "",
                );
            }
        }
    }

    // 5c. Non-blocking typing rhythm & frameless Combo Style 2 HUD
    let key_pulses = st.typing_monitor.take_pulses();
    let today_ymd = {
        let l = Local::now();
        (l.year(), l.month(), l.day())
    };
    let typing_on = st.settings.typing_rhythm_enabled;
    let hit_milestone = st
        .typing_rhythm
        .update(key_pulses, now, dt, typing_on, today_ymd);
    let smooth_typing = st.typing_rhythm.smooth_intensity;
    let cur_combo = st.typing_rhythm.combo_count;
    st.chibi.set_typing_intensity(smooth_typing);

    if key_pulses > 0 && cur_combo >= 5 {
        st.combo_bump = 1.0;
    } else {
        st.combo_bump = (st.combo_bump - dt * 5.5).max(0.0);
    }

    if let Some(until) = st.combo_test_until {
        if now >= until {
            st.combo_test_until = None;
            st.combo_test_started_at = None;
        }
    }

    let settings_on_showcase = st.settings_visible
        && st
            .settings_win
            .as_ref()
            .map(|sw| sw.get_section() == 1)
            .unwrap_or(false);
    let demo_combo = if settings_on_showcase && st.preview_action_id == "typing_burst" {
        Some(st.chibi.demo_combo_tier())
    } else {
        None
    };

    let test_combo: Option<(u8, u32, f32)> = st.combo_test_started_at.map(|start| {
        let elapsed = now.duration_since(start).as_secs_f32();
        let (tier, count, phase_t) = if elapsed < 1.5 {
            (1u8, 8 + (elapsed * 12.0) as u32, elapsed / 1.5)
        } else if elapsed < 3.1 {
            let e = elapsed - 1.5;
            (2u8, 36 + (e * 20.0) as u32, e / 1.6)
        } else {
            let e = elapsed - 3.1;
            (3u8, 88 + (e * 26.0) as u32, (e / 1.7).min(1.0))
        };
        let decay = (1.0 - phase_t * 0.45).clamp(0.25, 1.0);
        if (elapsed * 6.0).fract() < 0.14 {
            st.combo_bump = 0.85;
        }
        (tier, count, decay)
    });

    let live_visible = st.settings.typing_rhythm_enabled
        && st.settings.typing_combo_bubble
        && !st.target_expanded
        && cur_combo >= 5;
    let (live_combo_tier, display_combo_count, combo_decay): (u8, u32, f32) =
        if let Some((t, n, d)) = test_combo {
            (t, n, d)
        } else if live_visible {
            let t = if cur_combo >= 80 {
                3
            } else if cur_combo >= 30 {
                2
            } else {
                1
            };
            (t, cur_combo, st.typing_rhythm.decay_progress(now))
        } else if let Some((t, n, d)) = demo_combo {
            if !st.target_expanded {
                (t, n, d)
            } else {
                (0, 0, 0.0)
            }
        } else {
            (0, 0, 0.0)
        };
    island.set_combo_tier(live_combo_tier as i32);
    island.set_combo_count(display_combo_count as i32);
    island.set_combo_decay(combo_decay);
    island.set_combo_bump(st.combo_bump);

    if let Some(milestone) = hit_milestone {
        st.chibi.trigger_event(ChibiEvent::TypingBurst);
        let burst_hex = if milestone >= 80 { "#38bdf8" } else { "#f97316" };
        let (bx, by) = island_burst_origin(&island);
        st.outer_fx.trigger_event_burst(bx, by, burst_hex, 18);
    }

    // 6. Tick notification drawer countdown (pauses while cursor is on collapsed island or expanded banner)
    let drawer_paused = st.drawer_hovered
        || (!st.target_expanded && st.last_hittest && !st.is_dragging.load(Ordering::Relaxed));
    if !drawer_paused {
        let mut expired_kind: Option<String> = None;
        if let Some(dr) = &mut st.drawer {
            if dr.duration_ms > 0.0 {
                dr.remain_ms -= dt * 1000.0;
                if dr.remain_ms <= 0.0 {
                    expired_kind = Some(dr.kind.clone());
                } else {
                    island.set_drawer_progress((dr.remain_ms / dr.duration_ms).clamp(0.0, 1.0));
                }
            }
        }
        if let Some(kind) = expired_kind {
            dismiss_drawer(&mut st, &island);
            if kind == "hydrate" {
                st.sedentary.reminder_active = false;
                st.sedentary.snooze_until = Some(now + Duration::from_secs(600));
            }
        }
    }

    // 6b. Tick message Flow-Shield release, due Snooze reminders, and Anti-Peep hover peek
    tick_messaging(&mut st, &island, now);

    // 7. Periodic 1s clock + live timestamp + sedentary drink-water reminder + late-night care + topmost watchdog
    if now.duration_since(st.last_clock_tick) >= Duration::from_secs(1) {
        st.last_clock_tick = now;
        if st.island_hwnd != 0
            && !st.island_hidden
            && st.dock_transition.is_none()
            && !st.is_dragging.load(Ordering::Relaxed)
            && !st.is_sticky_dragging.load(Ordering::Relaxed)
        {
            ledge_win32::window::ensure_window_topmost(st.island_hwnd);
        }
        update_clock_and_timestamp(&mut st, &island);
        // Smart sedentary drink-water check (auto-resets on idle, respects fullscreen & active Pomodoro focus)
        let idle_ms = ledge_win32::input_rhythm::idle_duration_ms();
        let pomo_focusing = st.pomo.active && st.pomo.running && !st.pomo.is_break;
        let fs_busy = st.settings.hide_on_fullscreen && ledge_win32::window::is_fullscreen_busy();
        let hydrate_on = st.settings.hydrate_reminder_enabled;
        let hydrate_interval = st.settings.hydrate_interval_mins;
        let hydrate_idle_reset = st.settings.hydrate_idle_reset_mins;
        let should_hydrate = st.sedentary.tick_1s(
            now,
            idle_ms,
            hydrate_on,
            hydrate_interval,
            hydrate_idle_reset,
            pomo_focusing || fs_busy,
        );
        if should_hydrate {
            trigger_hydrate_reminder(&mut st, &island, false);
        }
        if st.settings_visible {
            sync_health_and_rhythm_stats(&st);
        }
        // High CPU chibi sprint reaction (throttled to once every 20s)
        if st.sys_stats.cpu_pct >= 85.0
            && st
                .high_cpu_cooldown
                .map(|u| now >= u)
                .unwrap_or(true)
        {
            st.high_cpu_cooldown = Some(now + Duration::from_secs(20));
            st.chibi.trigger_event(ChibiEvent::HighCpu);
            if !st.target_expanded {
                show_chibi_bubble(&mut st, &island, "高负载冲刺中！", 2200);
            }
        }
        // Gentle late-night chibi care (once per hour between 00:00 and 04:59)
        let hr = Local::now().hour();
        if hr <= 4 && st.last_late_night_hour != Some(hr) {
            st.last_late_night_hour = Some(hr);
            st.chibi.trigger_event(ChibiEvent::LateNight);
            if !st.target_expanded {
                show_chibi_bubble(&mut st, &island, "夜深了，记得喝口水歇会儿", 4000);
            }
        }
    }
    if now.duration_since(st.last_theme_check) >= Duration::from_secs(3) {
        st.last_theme_check = now;
        let sys_dark = ledge_win32::window::read_system_dark_mode();
        if sys_dark != st.system_dark {
            st.system_dark = sys_dark;
            apply_theme_only(&st, &island);
        }
    }
    // Complete Stage 1 offscreen Settings shared-DX12 prewarm ONLY AFTER AfterRendering finished!
    if st.settings_prewarming && !st.settings_visible {
        let hwnd_ready = st
            .settings_win
            .as_ref()
            .and_then(|sw| extract_hwnd(&sw.window()));
        let rendered = st.settings_rendered_frames.load(Ordering::Acquire);
        let timed_out = st
            .settings_prewarm_started_at
            .map(|t| now.duration_since(t) >= Duration::from_millis(2500))
            .unwrap_or(false);
        if let Some(hwnd) = hwnd_ready {
            if rendered >= 1 || timed_out {
                let elapsed = st
                    .settings_prewarm_started_at
                    .map(|t| now.duration_since(t).as_secs_f64() * 1000.0)
                    .unwrap_or(0.0);
                bench_log(&format!(
                    "Settings prewarm done: frames={} elapsed={:.1}ms timed_out={}",
                    rendered, elapsed, timed_out
                ));
                st.settings_prewarming = false;
                st.settings_prewarm_started_at = None;
                // Disable DWM transitions and hide while STAYING parked at (-32000, -32000) with skip_taskbar=true -> ZERO flash!
                ledge_win32::window::set_dwm_transitions_disabled(hwnd, true);
                if let Some(sw) = &st.settings_win {
                    let _ = sw.hide();
                }
                st.prewarming_flag.store(false, Ordering::Release);
                if st.spare_sticky.is_none() && !st.spare_sticky_prewarming {
                    st.next_prewarm_at = Some(now + Duration::from_millis(200));
                }
            }
        }
    }
    if st.settings_pending_center && st.settings_visible {
        let hwnd_ready = st
            .settings_win
            .as_ref()
            .and_then(|sw| extract_hwnd(&sw.window()));
        if let Some(hwnd) = hwnd_ready {
            st.settings_pending_center = false;
            ledge_win32::window::set_dwm_transitions_disabled(hwnd, false);
            ledge_win32::window::center_window_on_cursor_monitor(hwnd);
            ledge_win32::window::focus_window(hwnd);
        }
    }
    // Complete Stage 2 offscreen spare Sticky shared-DX12 prewarm ONLY AFTER both text (frame 1)
    // AND image (frame 2) AfterRendering passes have compiled all WGPURenderer pipelines!
    let mut run_restore_stickies = false;
    if st.spare_sticky_prewarming {
        let hwnd_ready = st
            .spare_sticky
            .as_ref()
            .and_then(|w| extract_hwnd(&w.window()));
        let rendered = st.spare_sticky_rendered_frames.load(Ordering::Acquire);
        let timed_out = st
            .spare_sticky_prewarm_started_at
            .map(|t| now.duration_since(t) >= Duration::from_millis(2500))
            .unwrap_or(false);
        if let Some(hwnd) = hwnd_ready {
            if st.spare_sticky_prewarm_stage == 1 && (rendered >= 1 || timed_out) {
                if timed_out {
                    st.spare_sticky_prewarm_stage = 2;
                } else {
                    st.spare_sticky_prewarm_stage = 2;
                    if let Some(spare) = &st.spare_sticky {
                        spare.set_is_image(true);
                        spare.set_note_image(make_tiny_dummy_image());
                    }
                }
            } else if st.spare_sticky_prewarm_stage >= 2 && (rendered >= 2 || timed_out) {
                let elapsed = st
                    .spare_sticky_prewarm_started_at
                    .map(|t| now.duration_since(t).as_secs_f64() * 1000.0)
                    .unwrap_or(0.0);
                bench_log(&format!(
                    "Spare Sticky prewarm done: frames={} elapsed={:.1}ms timed_out={}",
                    rendered, elapsed, timed_out
                ));
                st.spare_sticky_prewarming = false;
                st.spare_sticky_prewarm_stage = 0;
                st.spare_sticky_prewarm_started_at = None;
                st.prewarming_flag.store(false, Ordering::Release);
                st.creating_sticky_flag.store(false, Ordering::Release);
                ledge_win32::window::set_dwm_transitions_disabled(hwnd, true);
                ledge_win32::window::apply_sticky_styles(hwnd, true);
                if let Some(spare) = &st.spare_sticky {
                    let _ = spare.hide();
                    spare.set_is_image(false);
                    spare.set_note_image(Image::default());
                    spare.set_note_title("".into());
                    spare.set_note_text("".into());
                }
                if !st.stickies_restored {
                    st.stickies_restored = true;
                    run_restore_stickies = true;
                }
            }
        }
    }

    if st.settings_visible
        && now.duration_since(st.last_proxy_poll) >= Duration::from_secs(2)
    {
        st.last_proxy_poll = now;
        sync_proxy_status_to_settings(&st);
    }

    let sticky_drag_flag = st.is_sticky_dragging.clone();
    let sticky_tx = st.tx.clone();
    for sr in &mut st.stickies {
        if let Some(until) = sr.toast_until {
            if now >= until {
                sr.toast_until = None;
                sr.win.set_toast_msg("".into());
            }
        }
        if sr.hwnd == 0 {
            if let Some(h) = extract_hwnd(&sr.win.window()) {
                sr.hwnd = h;
                ledge_win32::window::apply_sticky_styles(h, sr.record.always_on_top);
            }
        }
        if sr.hwnd != 0 && !sr.bounds_applied {
            sr.bounds_applied = true;
            ledge_win32::window::apply_sticky_styles(sr.hwnd, sr.record.always_on_top);
            let scale = ledge_win32::window::window_scale_factor(sr.hwnd);
            let folded_h = ((if sr.record.guardian_key.is_some() { 80.0 } else { 46.0 }) * scale).round() as i32;
            let target_h = if sr.record.folded { folded_h } else { sr.record.height };
            if sr.pending_live_drag {
                if let Some((cx, cy)) = ledge_win32::window::get_cursor_pos() {
                    let g_offset = if sr.record.guardian_key.is_some() { 54.0 } else { 20.0 };
                    sr.record.x = cx - sr.record.width / 2;
                    sr.record.y = (cy - (g_offset * scale).round() as i32).max(0);
                }
            }
            ledge_win32::window::set_window_pos_size(
                sr.hwnd,
                sr.record.x,
                sr.record.y,
                sr.record.width,
                target_h,
            );
            if sr.pending_live_drag {
                sr.pending_live_drag = false;
                if ledge_win32::window::is_primary_button_down() {
                    let hwnd = sr.hwnd;
                    let sid_bg = sr.record.id.clone();
                    let flag = sticky_drag_flag.clone();
                    let tx = sticky_tx.clone();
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
                    sticky_drag_flag.store(false, Ordering::Release);
                }
            }
        }
    }

    // 8. Fluid 60fps Dynamic Island Morph Animation (0.0=pill <-> 1.0=workbench)
    let target_m = if st.target_expanded { 1.0_f32 } else { 0.0_f32 };
    let dur = if st.target_expanded { 0.25 } else { 0.19 };
    if st.morph != target_m || island.get_expanded() != st.target_expanded {
        st.morph_elapsed = (st.morph_elapsed + dt).min(dur);
        let t = (st.morph_elapsed / dur).clamp(0.0, 1.0);
        // Smooth spring-like cubic ease-out
        let eased = 1.0 - (1.0 - t).powi(3);
        let next_m = (st.morph_from + (target_m - st.morph_from) * eased).clamp(0.0, 1.0);

        if t >= 1.0 || (next_m - target_m).abs() <= 0.0005 {
            st.morph = target_m;
            st.morph_elapsed = dur;
            island.set_morph_progress(target_m);
            if !st.target_expanded {
                island.set_expanded(false);
                if st.island_hwnd != 0 {
                    ledge_win32::window::apply_island_styles(st.island_hwnd, false, false);
                    position_island_window(&st, &island, false, false);
                }
            } else {
                island.set_expanded(true);
            }
        } else {
            st.morph = next_m;
            island.set_morph_progress(st.morph);
        }
    }

    // 8a. Apply any debounced/deferred per-app dock edge or visibility switch once collapsed & idle
    flush_pending_dock_switch(&mut st, &island, now);
    step_dock_transition(&mut st, &island, now);

    // 8b. Smooth 60fps B1 Liquid-Fill Rise Morph (in-place vertical glass tank)
    let is_side_dock = st.effective_dock_edge.is_side();
    let has_side_notice = is_side_dock
        && !st.target_expanded
        && (st.drawer.is_some()
            || !island.get_drop_hover_hint().is_empty()
            || !island.get_chibi_bubble().is_empty());
    let target_side_notice: f32 = if has_side_notice { 1.0 } else { 0.0 };
    if (st.side_notice_morph - target_side_notice).abs() > 0.002 {
        st.side_notice_morph +=
            (target_side_notice - st.side_notice_morph) * (dt * 11.5).clamp(0.0, 1.0);
        if (st.side_notice_morph - target_side_notice).abs() <= 0.004 {
            st.side_notice_morph = target_side_notice;
        }
        island.set_side_notice_morph(st.side_notice_morph);
    } else if st.side_notice_morph != target_side_notice {
        st.side_notice_morph = target_side_notice;
        island.set_side_notice_morph(target_side_notice);
    }

    // 9. 60fps Visuals: Rotating Aura Rim + Audio Wave + ChibiRunner + OuterFx
    let is_dark = resolved_is_dark(&st.settings, st.system_dark);
    if st.settings.fx.rim_glow {
        st.rim_angle_deg = (st.rim_angle_deg + dt * 60.0) % 360.0;
        island.set_rim_angle(st.rim_angle_deg);
    }
    if st.settings.fx.audio_wave && st.morph < 0.25 {
        st.wave_phase += dt * 7.5;
        island.set_eq_bar_1(0.32 + 0.65 * (st.wave_phase * 1.0).sin().abs());
        island.set_eq_bar_2(0.32 + 0.65 * (st.wave_phase * 1.3 + 0.9).sin().abs());
        island.set_eq_bar_3(0.32 + 0.65 * (st.wave_phase * 0.85 + 1.8).sin().abs());
    }

    let show_expanded_visual = st.morph > 0.35;
    let settings_clone = st.settings.clone();
    let cpu_pct = st.sys_stats.cpu_pct;
    let effective_edge = st.effective_dock_edge;
    let is_left_dock = effective_edge == DockEdge::Left;

    st.chibi
        .set_combo_tier(demo_combo.map(|(t, _, _)| t).unwrap_or(live_combo_tier));

    // Island chibi gaze tracking (horizontal Top runway OR vertical Side wind-tunnel!)
    if !show_expanded_visual && st.island_hwnd != 0 {
        let chibi_w = island.get_chibi_w() as f64;
        let chibi_h = island.get_chibi_h() as f64;
        let hx_now = island.get_hitbox_x() as f64;
        let hy_now = island.get_hitbox_y() as f64;
        let hw_now = island.get_hitbox_w() as f64;
        let hh_now = island.get_hitbox_h() as f64;
        if chibi_w > 10.0 {
            let attentive = !island.get_drop_hover_hint().is_empty()
                || st.is_sticky_dragging.load(Ordering::Relaxed);
            if let Some((lx, ly)) = ledge_win32::window::cursor_local_logical(st.island_hwnd) {
                if !is_side_dock {
                    let max_y = if attentive { 440.0 } else { 220.0 };
                    let pad_x = if attentive { 260.0 } else { 160.0 };
                    if ly >= -10.0
                        && ly <= max_y
                        && lx >= hx_now - pad_x
                        && lx <= hx_now + hw_now + pad_x
                    {
                        let runway_x0 = hx_now + 2.0;
                        st.chibi.set_gaze_target(Some((
                            (lx - runway_x0) as f32,
                            ly as f32,
                            attentive,
                        )));
                    } else {
                        st.chibi.set_gaze_target(None);
                    }
                } else {
                    let tube_x0 = if is_left_dock {
                        hx_now + 2.0
                    } else {
                        hx_now + hw_now - 70.0
                    };
                    let tube_y0 = hy_now + 4.0;
                    let pad_x = if attentive { 360.0 } else { 220.0 };
                    let pad_y = if attentive { 200.0 } else { 120.0 };
                    if lx >= tube_x0 - pad_x
                        && lx <= tube_x0 + 70.0 + pad_x
                        && ly >= tube_y0 - pad_y
                        && ly <= tube_y0 + hh_now.max(chibi_h) + pad_y
                    {
                        st.chibi.set_gaze_target(Some((
                            (lx - tube_x0) as f32,
                            (ly - tube_y0) as f32,
                            attentive,
                        )));
                    } else {
                        st.chibi.set_gaze_target(None);
                    }
                }
            } else {
                st.chibi.set_gaze_target(None);
            }
        } else {
            st.chibi.set_gaze_target(None);
        }
    } else {
        st.chibi.set_gaze_target(None);
    }

    if !show_expanded_visual {
        let (img, w, h) = if is_side_dock {
            st.chibi.step_and_render_wind_tunnel(
                dt,
                &settings_clone,
                cpu_pct,
                is_dark,
                is_left_dock,
            )
        } else {
            st.chibi
                .step_and_render(dt, &settings_clone, cpu_pct, is_dark, false)
        };
        island.set_chibi_img(img);
        island.set_chibi_w(w);
        island.set_chibi_h(h);
    } else {
        let (img, w, h) = st
            .chibi
            .step_and_render(dt, &settings_clone, cpu_pct, is_dark, true);
        island.set_chibi_compact_img(img);
        island.set_chibi_compact_w(w);
        island.set_chibi_compact_h(h);
    }

    // Live preview inside Settings window ONLY when Settings is actually visible on Showcase section!
    if settings_on_showcase {
        // When side-docked + rehearsing a specific skill action, show the horizontal skill stage in Settings;
        // otherwise mirror the live island stage (horizontal runway OR live vertical wind tunnel!)
        let force_horiz_rehearsal = is_side_dock && st.preview_action_id != "auto";
        let preview_img = if force_horiz_rehearsal {
            st.chibi
                .step_and_render(dt, &settings_clone, 15.0, is_dark, false)
        } else if !show_expanded_visual {
            (
                island.get_chibi_img(),
                island.get_chibi_w(),
                island.get_chibi_h(),
            )
        } else if is_side_dock {
            st.chibi
                .step_and_render_wind_tunnel(0.0, &settings_clone, 15.0, is_dark, is_left_dock)
        } else {
            st.chibi
                .step_and_render(0.0, &settings_clone, 15.0, is_dark, false)
        };
        if let Some(sw) = &st.settings_win {
            sw.set_preview_stage_img(preview_img.0);
            sw.set_preview_stage_w(preview_img.1);
            sw.set_preview_stage_h(preview_img.2);
            if let Some((tier, demo_n, decay)) = demo_combo {
                sw.set_preview_combo_tier(tier as i32);
                sw.set_preview_combo_count(demo_n as i32);
                sw.set_preview_combo_decay(decay);
            } else if sw.get_preview_combo_tier() != 0 {
                sw.set_preview_combo_tier(0);
                sw.set_preview_combo_count(0);
                sw.set_preview_combo_decay(0.0);
            }
        }
    }

    // Animate perched chibi guardians on desktop stickies (30fps: poses, gaze tracking & buddy heart waves!)
    if frame_counter % 2 == 0 {
        st.guardian_clock += dt * 2.0;
        let g_clock = st.guardian_clock;

        // Periodic cross-sticky buddy wave when 2+ stickies have guardians
        let guarded_indices: Vec<usize> = st
            .stickies
            .iter()
            .enumerate()
            .filter_map(|(i, sr)| sr.record.guardian_key.is_some().then_some(i))
            .collect();
        if guarded_indices.len() >= 2 && now >= st.next_buddy_chat_at {
            let n = guarded_indices.len();
            let ia = guarded_indices[st.buddy_chat_seed % n];
            let ib = guarded_indices[(st.buddy_chat_seed + 1) % n];
            st.buddy_chat_seed = st.buddy_chat_seed.wrapping_add(1);
            let next_gap = 15 + (st.buddy_chat_seed % 8) as u64;
            st.next_buddy_chat_at = now + Duration::from_secs(next_gap);

            let ax = st.stickies[ia].record.x + st.stickies[ia].record.width / 2;
            let bx = st.stickies[ib].record.x + st.stickies[ib].record.width / 2;
            let until = now + Duration::from_millis(2600);
            st.stickies[ia].guardian_buddy_until = Some(until);
            st.stickies[ia].guardian_buddy_flip = Some(bx < ax);
            st.stickies[ib].guardian_buddy_until = Some(until);
            st.stickies[ib].guardian_buddy_flip = Some(ax < bx);
        }

        let cursor_pos = ledge_win32::window::get_cursor_pos();
        let mut guardian_jobs: Vec<(usize, String, u8, bool, bool, bool)> = Vec::new();
        for (idx, sr) in st.stickies.iter_mut().enumerate() {
            if let Some(key) = &sr.record.guardian_key {
                let happy = sr.guardian_happy_until.map(|u| now < u).unwrap_or(false);
                let wave_buddy = sr.guardian_buddy_until.map(|u| now < u).unwrap_or(false);
                if !wave_buddy {
                    sr.guardian_buddy_until = None;
                    sr.guardian_buddy_flip = None;
                }
                let flip = if wave_buddy {
                    sr.guardian_buddy_flip.unwrap_or(sr.guardian_last_flip)
                } else {
                    if let Some((cx, cy)) = cursor_pos {
                        let scale = if sr.hwnd != 0 {
                            ledge_win32::window::window_scale_factor(sr.hwnd)
                        } else {
                            1.0
                        };
                        let gx = sr.record.x + sr.record.width - (34.0 * scale).round() as i32;
                        let gy = sr.record.y + (24.0 * scale).round() as i32;
                        let dx = cx - gx;
                        let dy = cy - gy;
                        let range = (280.0 * scale).round() as i32;
                        let deadband = (10.0 * scale).round() as i32;
                        if dx.abs() <= range && dy.abs() <= range && dx.abs() > deadband {
                            sr.guardian_last_flip = dx < 0;
                        }
                    }
                    sr.guardian_last_flip
                };
                guardian_jobs.push((
                    idx,
                    key.clone(),
                    sr.record.guardian_pose,
                    happy,
                    wave_buddy,
                    flip,
                ));
            }
        }
        for (idx, key, pose, happy, wave_buddy, flip) in guardian_jobs {
            let img = st
                .chibi
                .render_guardian(&key, g_clock, pose, happy, wave_buddy, flip, is_dark);
            if let Some(sr) = st.stickies.get(idx) {
                sr.win.set_guardian_img(img);
            }
        }
    }

    // Render outer motes & expand ripple rings around the live morphing island!
    let hx = island.get_hitbox_x() as f64;
    let hy = island.get_hitbox_y() as f64;
    let hw = island.get_hitbox_w() as f64;
    let hh = island.get_hitbox_h() as f64;
    let animating_morph = (st.morph - target_m).abs() > 0.005;
    if st.dock_transition.is_none() && (animating_morph || frame_counter % 2 == 0) {
        let fx_dt = if animating_morph { dt } else { dt * 2.0 };
        let fx_img = st.outer_fx.step_and_render(
            fx_dt,
            1080.0,
            670.0,
            hx as f32,
            hy as f32,
            hw as f32,
            hh as f32,
            effective_edge,
            settings_clone.aura_palette,
            settings_clone.fx.particles,
            settings_clone.fx.magic_circle,
            is_dark,
        );
        island.set_outer_fx_img(fx_img);
    }

    // 10. Win32 exact logical hitbox click-through + Hover-to-Expand & Auto-Collapse!
    if hw > 10.0 && hh > 10.0 {
        let rx = (hx - 2.0).max(0.0);
        let ry = hy.max(0.0);
        let rw = hw + 4.0;
        let rh = hh + 4.0;
        if let Ok(mut g) = st.hitbox.lock() {
            *g = (rx, ry, rw, rh);
        }
        if st.island_hwnd != 0 {
            let in_rect =
                ledge_win32::window::cursor_in_logical_rect(st.island_hwnd, rx, ry, rw, rh);
            let dragging = st.is_dragging.load(Ordering::Relaxed);
            let sticky_dragging = st.is_sticky_dragging.load(Ordering::Relaxed);
            let lbtn_down = ledge_win32::window::is_primary_button_down();
            let lbtn_just_pressed = lbtn_down && !st.prev_lbutton_down;
            st.prev_lbutton_down = lbtn_down;

            let should_hit = dragging || in_rect;
            if should_hit != st.last_hittest {
                st.last_hittest = should_hit;
                let _ = island
                    .window()
                    .with_winit_window(|w| w.set_cursor_hittest(should_hit));
                // Re-assert WS_EX_TOOLWINDOW & WS_EX_NOACTIVATE immediately without SW_HIDE!
                ledge_win32::window::apply_island_styles(
                    st.island_hwnd,
                    st.target_expanded,
                    false,
                );
            }

            // Hover-to-Expand + Chibi Head-Pat Gesture on collapsed pill
            if !st.target_expanded
                && st.morph <= 0.05
                && st.dock_transition.is_none()
            {
                if !in_rect {
                    st.require_hover_exit = false;
                    st.hover_in_since = None;
                    st.pat_raw_last_x = None;
                    st.pat_anchor_x = None;
                    st.pat_last_dir = 0;
                    st.pat_reversals = 0;
                } else {
                    // Detect gentle head-pat gesture over chibi runway (horizontal on Top, vertical on Side!)
                    let chibi_w = island.get_chibi_w() as f64;
                    let chibi_h = island.get_chibi_h() as f64;
                    let mut in_chibi = false;
                    let mut petting_active = false;
                    if chibi_w > 12.0 && !dragging && !sticky_dragging && !lbtn_down {
                        in_chibi = if !is_side_dock {
                            ledge_win32::window::cursor_in_logical_rect(
                                st.island_hwnd,
                                hx,
                                hy,
                                chibi_w + 30.0,
                                (island.get_pill_row_height() as f64) + 8.0,
                            )
                        } else {
                            let tube_x = if is_left_dock { hx } else { hx + hw - 72.0 };
                            ledge_win32::window::cursor_in_logical_rect(
                                st.island_hwnd,
                                tube_x,
                                hy,
                                72.0,
                                chibi_h + 10.0,
                            )
                        };
                        if in_chibi {
                            if let Some((cx, cy)) = ledge_win32::window::get_cursor_pos() {
                                let axis = if is_side_dock { cy } else { cx };
                                // Any active glide over chibi suppresses hover-to-expand immediately!
                                if let Some(raw_prev) = st.pat_raw_last_x {
                                    if (axis - raw_prev).abs() >= 2 {
                                        st.pat_last_move_at = now;
                                        st.pat_raw_last_x = Some(axis);
                                    }
                                } else {
                                    st.pat_raw_last_x = Some(axis);
                                    st.pat_last_move_at = now;
                                }

                                if let Some(anchor) = st.pat_anchor_x {
                                    let d = axis - anchor;
                                    if d.abs() >= 5 {
                                        let dir = if d > 0 { 1i8 } else { -1i8 };
                                        if st.pat_last_dir != 0 && dir != st.pat_last_dir {
                                            if now.duration_since(st.pat_window_start)
                                                > Duration::from_millis(1400)
                                            {
                                                st.pat_reversals = 1;
                                                st.pat_window_start = now;
                                            } else {
                                                st.pat_reversals =
                                                    st.pat_reversals.saturating_add(1);
                                            }
                                            let ready = st
                                                .pat_cooldown_until
                                                .map(|u| now >= u)
                                                .unwrap_or(true);
                                            if st.pat_reversals >= 2 && ready {
                                                st.pat_reversals = 0;
                                                st.pat_cooldown_until =
                                                    Some(now + Duration::from_millis(900));
                                                st.hover_cooldown_until =
                                                    Some(now + Duration::from_millis(900));
                                                st.chibi.trigger_event(ChibiEvent::HeadPat);
                                                let (bx, by) = if is_side_dock {
                                                    let tx = if is_left_dock {
                                                        hx + 32.0
                                                    } else {
                                                        hx + hw - 32.0
                                                    };
                                                    (tx as f32, (hy + chibi_h * 0.5) as f32)
                                                } else {
                                                    ((hx + chibi_w * 0.5 + 14.0) as f32, 22.0)
                                                };
                                                st.outer_fx.trigger_event_burst(
                                                    bx,
                                                    by,
                                                    "#fb7185",
                                                    14,
                                                );
                                                const PAT_MSGS: [&str; 4] = [
                                                    "嘿嘿 ♥",
                                                    "好舒服 ♥",
                                                    "干劲满满！",
                                                    "摸头充能完成 ♥",
                                                ];
                                                let msg =
                                                    PAT_MSGS[st.pat_msg_idx % PAT_MSGS.len()];
                                                st.pat_msg_idx =
                                                    st.pat_msg_idx.wrapping_add(1);
                                                show_chibi_bubble(&mut st, &island, msg, 2000);
                                            }
                                        } else if st.pat_last_dir == 0 {
                                            st.pat_window_start = now;
                                        }
                                        st.pat_last_dir = dir;
                                        st.pat_anchor_x = Some(axis);
                                    }
                                } else {
                                    st.pat_anchor_x = Some(axis);
                                }
                            }
                            if now.duration_since(st.pat_last_move_at)
                                < Duration::from_millis(280)
                            {
                                petting_active = true;
                            }
                        } else {
                            st.pat_raw_last_x = None;
                            st.pat_anchor_x = None;
                            st.pat_last_dir = 0;
                            st.pat_reversals = 0;
                        }
                    }

                    if st.settings.hover_expand
                        && !petting_active
                        && !island.get_queue_pill_hovered()
                        && !st.require_hover_exit
                        && !dragging
                        && !sticky_dragging
                        && !st.modal_dialog_open
                        && st.drawer.is_none()
                        && !st.drawer_hovered
                        && !lbtn_down
                    {
                        let cooled = st
                            .hover_cooldown_until
                            .map(|u| now >= u)
                            .unwrap_or(true);
                        if cooled {
                            let dwell_ms = if in_chibi { 360 } else { 180 };
                            let since = *st.hover_in_since.get_or_insert(now);
                            if now.duration_since(since) >= Duration::from_millis(dwell_ms) {
                                st.hover_in_since = None;
                                set_island_expanded(&mut st, &island, true, false);
                            }
                        }
                    } else {
                        st.hover_in_since = None;
                    }
                }
            } else if st.target_expanded && st.morph >= 0.72 {
                // Auto-Collapse when cursor entered then left (380ms grace) or user clicks/switches outside!
                let fg = ledge_win32::window::is_foreground_window(st.island_hwnd);
                if fg {
                    st.expanded_had_foreground = true;
                }
                let in_grace = ledge_win32::window::cursor_in_logical_rect(
                    st.island_hwnd,
                    (rx - 14.0).max(0.0),
                    (ry - 14.0).max(0.0),
                    rw + 28.0,
                    rh + 28.0,
                );
                if in_grace {
                    st.expanded_seen_cursor_inside = true;
                    st.hover_out_since = None;
                } else if st.settings.auto_collapse
                    && !st.panel_pinned
                    && !dragging
                    && !sticky_dragging
                    && !st.modal_dialog_open
                {
                    let after_open_grace =
                        now.duration_since(st.expanded_at) >= Duration::from_millis(400);
                    if after_open_grace
                        && (lbtn_just_pressed || (st.expanded_had_foreground && !fg))
                    {
                        // User clicked outside or switched foreground app -> collapse immediately!
                        st.hover_out_since = None;
                        set_island_expanded(&mut st, &island, false, false);
                    } else if st.expanded_seen_cursor_inside
                        && !lbtn_down
                        && now.duration_since(st.last_input_activity)
                            >= Duration::from_millis(1200)
                    {
                        let delay_ms = st.settings.auto_collapse_delay_ms.clamp(100, 3000) as u64;
                        let since = *st.hover_out_since.get_or_insert(now);
                        if now.duration_since(since) >= Duration::from_millis(delay_ms) {
                            st.hover_out_since = None;
                            set_island_expanded(&mut st, &island, false, false);
                        }
                    }
                } else {
                    st.hover_out_since = None;
                }
            }
        }
    }

    // Schedule Stage 1 offscreen Settings prewarm 180ms after Island's 2nd GPU frame so initial
    // 60fps animation runs silky smooth before the two tiny (~45ms) shared-DX12 prewarms execute.
    if st.settings_win.is_none()
        && !st.settings_prewarming
        && st.next_prewarm_at.is_none()
        && st.island_rendered_frames.load(Ordering::Acquire) >= 2
    {
        st.next_prewarm_at = Some(now + Duration::from_millis(180));
    }

    let idle_for_prewarm = !st.target_expanded
        && !st.settings_visible
        && !st.settings_prewarming
        && !st.spare_sticky_prewarming
        && !st.is_dragging.load(Ordering::Relaxed)
        && !st.is_sticky_dragging.load(Ordering::Relaxed);

    let should_prewarm_settings = idle_for_prewarm
        && st.settings_win.is_none()
        && st.island_rendered_frames.load(Ordering::Acquire) >= 2
        && st.next_prewarm_at.map(|t| now >= t).unwrap_or(false);
    if should_prewarm_settings {
        st.next_prewarm_at = None;
    }

    let should_refill_spare = idle_for_prewarm
        && !should_prewarm_settings
        && st.settings_win.is_some()
        && st.spare_sticky.is_none()
        && (st.next_prewarm_at.map(|t| now >= t).unwrap_or(false)
            || (st.refill_spare_sticky_at.map(|t| now >= t).unwrap_or(false)
                && now.duration_since(st.last_input_activity) >= Duration::from_millis(1500)));
    if should_refill_spare {
        st.next_prewarm_at = None;
        st.refill_spare_sticky_at = None;
    }

    drop(st);
    for (payload, cursor) in pending_tearoffs {
        handle_tearoff_drag_result(&core_tick, &island_weak, payload, cursor);
    }
    if should_prewarm_settings {
        prewarm_settings_offscreen(&core_tick, &island_weak);
    } else if should_refill_spare {
        prewarm_spare_sticky(&core_tick);
    }
    if run_restore_stickies {
        restore_persisted_stickies(&core_tick, &island_weak);
    }
}
