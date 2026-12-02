use crate::chibi_engine::{hex_color, BuiltinKey, ChibiEvent, BUILTIN_PRESETS};
use crate::clipboard_ctrl::{format_clip_storage_summary, sync_queue_to_island};
use crate::hotkey::{format_hotkey_display, slint_key_to_combo};
use crate::island_ctrl::{
    apply_effective_dock_and_visibility, apply_theme_and_settings_to_island,
    evaluate_app_dock_rules, format_effective_dock_status, island_burst_origin, notify_settings,
    set_island_expanded, show_drawer_full, update_pill_widgets,
};
use crate::json_ctrl::start_proxy_if_enabled;
use crate::msg_ctrl::{
    accent_hex_to_slint_color, push_recent_messages_to_island, simulate_demo_message,
    sync_active_msg_drawer_text,
};
use crate::state::{
    bench_log, extract_hwnd, make_bg_flags, resolved_is_dark, AppCore, CUSTOM_CHARACTER_DOCS,
};
use crate::sticky_mgr::{
    apply_sticky_guardian_setting, guardian_display_name, sync_guardian_names_to_settings,
};
use crate::{AppDockRuleRow, IslandWindow, MsgSourceRow, RosterRow, SettingsWindow, Theme};

use ledge_core::packs::{ensure_characters_dir, scan_custom_packs};
use ledge_core::{
    make_custom_app_source, normalize_app_rule_name, AppDockRule, AppRuleAction, AppRuleTrigger,
    AppSettings, AuraPalette, DockEdge, RunMode, RunwayWidthMode, ShowcaseMode, ThemeMode,
};
use slint::winit_030::WinitWindowAccessor;
#[cfg(windows)]
use slint::winit_030::winit::platform::windows::WindowExtWindows;
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub(crate) fn commit_settings(
    st: &mut AppCore,
    island: &IslandWindow,
    next: AppSettings,
) -> Result<(), String> {
    let prev = st.settings.clone();

    if prev.launch_at_startup != next.launch_at_startup {
        let _ = ledge_win32::startup::set_logon_startup(next.launch_at_startup);
    }
    if prev.hotkey != next.hotkey {
        st.hotkey.reregister(&next.hotkey)?;
    }
    if prev.queue_mode != next.queue_mode || prev.queue_copy_hotkey != next.queue_copy_hotkey {
        st.hotkey
            .sync_queue_copy_hotkey(next.queue_mode, &next.queue_copy_hotkey)?;
    }
    if prev.queue_mode != next.queue_mode || prev.queue_hotkey != next.queue_hotkey {
        st.hotkey
            .sync_queue_hotkey(next.queue_mode, &next.queue_hotkey)?;
    }
    if prev.http_proxy_enabled != next.http_proxy_enabled
        || prev.http_proxy_port != next.http_proxy_port
    {
        if let Some(old) = st.proxy_guard.take() {
            old.stop();
        }
        st.proxy_guard = start_proxy_if_enabled(
            next.http_proxy_enabled,
            next.http_proxy_port,
            &st.data_dir,
            &st.capture_store,
            &st.tx,
        )?;
    }

    st.settings_store
        .save(&next)
        .map_err(|e| e.to_string())?;
    st.settings = next.clone();

    if prev.sticky_guardian != next.sticky_guardian
        || prev.sticky_guardian_char != next.sticky_guardian_char
        || prev.sticky_guardian_pose != next.sticky_guardian_pose
    {
        let force_pose = (prev.sticky_guardian_pose != next.sticky_guardian_pose)
            .then_some(next.sticky_guardian_pose % 4);
        apply_sticky_guardian_setting(st, next.sticky_guardian, force_pose);
    }

    if let Ok(mut f) = st.shared_flags.lock() {
        *f = make_bg_flags(&st.settings);
    }
    st.typing_monitor.set_enabled(st.settings.typing_rhythm_enabled);

    st.chibi
        .sync_custom_single_media(st.settings.characters.custom_media_path.as_deref());
    apply_theme_and_settings_to_island(st, island);
    if prev.dock_edge != next.dock_edge {
        st.pending_dock_switch = None;
        apply_effective_dock_and_visibility(st, island, next.dock_edge, false, String::new());
    } else if prev.app_dock_rules != next.app_dock_rules
        || prev.hide_on_fullscreen != next.hide_on_fullscreen
    {
        evaluate_app_dock_rules(st, island, true);
    }
    sync_queue_to_island(st, island);
    if st.settings_visible {
        sync_settings_to_window(st);
    }
    Ok(())
}

pub(crate) fn sync_running_msg_apps(st: &AppCore) {
    let Some(sw) = &st.settings_win else {
        return;
    };
    let sources = st.settings.messaging.resolved_sources();
    let apps: Vec<SharedString> = ledge_win32::window::list_visible_desktop_apps()
        .into_iter()
        .filter(|p| !sources.iter().any(|src| src.matches_process(p)))
        .take(8)
        .map(SharedString::from)
        .collect();
    sw.set_running_msg_apps(ModelRc::new(VecModel::from(apps)));
}

pub(crate) fn sync_settings_to_window(st: &mut AppCore) {
    let sources = st.settings.messaging.resolved_sources();
    let mut source_rows: Vec<MsgSourceRow> = Vec::with_capacity(sources.len());
    for src in &sources {
        let accent = src.effective_accent_hex();
        let (icon, has_icon) =
            st.chibi
                .source_icon_slint_image(&src.id, &src.process_hints, accent);
        source_rows.push(MsgSourceRow {
            id: src.id.clone().into(),
            name: src.name.clone().into(),
            enabled: src.enabled,
            builtin: src.builtin,
            icon,
            has_icon,
            accent_color: accent_hex_to_slint_color(accent),
            process_hint: src
                .process_hints
                .first()
                .cloned()
                .unwrap_or_default()
                .into(),
        });
    }
    let Some(sw) = &st.settings_win else {
        return;
    };
    let s = &st.settings;
    let dark = resolved_is_dark(s, st.system_dark);
    sw.global::<Theme>().invoke_set_dark(dark);

    sw.set_theme_mode(match s.theme_mode {
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
        ThemeMode::System => "system",
    }.into());
    sw.set_aura_palette(match s.aura_palette {
        AuraPalette::Tri => "tri",
        AuraPalette::Roxy => "roxy",
        AuraPalette::Sylphy => "sylphy",
        AuraPalette::Eris => "eris",
        AuraPalette::Silver => "silver",
    }.into());
    sw.set_dock_edge(s.dock_edge.as_str().into());
    sw.set_active_dock_rule_status(format_effective_dock_status(st).into());
    let rule_rows: Vec<AppDockRuleRow> = s
        .app_dock_rules
        .iter()
        .map(|r| AppDockRuleRow {
            id: r.id.clone().into(),
            app_name: r.app_name.clone().into(),
            trigger: r.trigger.as_str().into(),
            trigger_label: match r.trigger {
                AppRuleTrigger::Maximized => "最大化/全屏",
                AppRuleTrigger::Fullscreen => "仅真全屏",
                AppRuleTrigger::Any => "置前时",
            }
            .into(),
            action: r.action.as_str().into(),
            action_label: match r.action {
                AppRuleAction::Right => "右侧风道",
                AppRuleAction::Left => "左侧风道",
                AppRuleAction::Top => "顶部横岛",
                AppRuleAction::Hide => "自动隐藏",
            }
            .into(),
            enabled: r.enabled,
        })
        .collect();
    sw.set_app_dock_rules(ModelRc::new(VecModel::from(rule_rows)));

    sw.set_fx_run_anim(s.fx.run_anim);
    sw.set_fx_rim_glow(s.fx.rim_glow);
    sw.set_fx_particles(s.fx.particles);
    sw.set_fx_magic_circle(s.fx.magic_circle);
    sw.set_fx_audio_wave(s.fx.audio_wave);
    sw.set_any_fx_on(
        s.fx.run_anim || s.fx.rim_glow || s.fx.particles || s.fx.magic_circle || s.fx.audio_wave,
    );

    sw.set_show_builtin_chars(s.show_builtin_characters);
    let builtin_rows: Vec<RosterRow> = BUILTIN_PRESETS
        .iter()
        .map(|p| {
            let enabled = match p.key {
                BuiltinKey::Sylphy => s.characters.sylphy,
                BuiltinKey::Roxy => s.characters.roxy,
                BuiltinKey::Rudeus => s.characters.rudeus,
                BuiltinKey::Eris => s.characters.eris,
                BuiltinKey::Frieren => s.characters.frieren,
                BuiltinKey::LanYangyang => s.characters.lanyangyang,
            };
            let alias = s.character_aliases.get(p.id).cloned().unwrap_or_default();
            let c = hex_color(p.aura_hex);
            RosterRow {
                id: p.id.into(),
                default_name: p.default_name.into(),
                display_name: alias.into(),
                role_badge: p.role_badge.into(),
                is_sword: p.is_sword,
                enabled,
                is_builtin: true,
                aura_color: slint::Color::from_rgb_u8(
                    (c.red() * 255.0) as u8,
                    (c.green() * 255.0) as u8,
                    (c.blue() * 255.0) as u8,
                ),
                preview_img: st.builtin_previews.get(&p.key).cloned().unwrap_or_default(),
                has_preview: true,
            }
        })
        .collect();
    sw.set_builtin_roster(ModelRc::new(VecModel::from(builtin_rows)));

    let custom_rows: Vec<RosterRow> = st
        .custom_packs
        .iter()
        .map(|p| {
            let alias = s.character_aliases.get(&p.id).cloned().unwrap_or_default();
            let is_sword = p.archetype == "sword" || p.style == "eris";
            let arch_lbl = if is_sword {
                "剑士 · 剑技动作"
            } else if p.archetype == "mage" {
                "法师 · 魔法动作"
            } else {
                "通用 · 展示动作"
            };
            let c = hex_color(&p.aura_color);
            RosterRow {
                id: p.id.clone().into(),
                default_name: p.name.clone().into(),
                display_name: alias.into(),
                role_badge: format!("{} · {}", arch_lbl, p.kind).into(),
                is_sword,
                enabled: s.enabled_custom_packs.contains(&p.id),
                is_builtin: false,
                aura_color: slint::Color::from_rgb_u8(
                    (c.red() * 255.0) as u8,
                    (c.green() * 255.0) as u8,
                    (c.blue() * 255.0) as u8,
                ),
                preview_img: Image::default(),
                has_preview: false,
            }
        })
        .collect();
    sw.set_custom_roster(ModelRc::new(VecModel::from(custom_rows)));
    sw.set_has_custom_media(s.characters.custom_media_path.is_some());

    sw.set_showcase_mode(match s.showcase_mode {
        ShowcaseMode::Random => "random",
        ShowcaseMode::Run => "run",
        ShowcaseMode::Idle => "idle",
    }.into());
    sw.set_run_mode(match s.run_mode {
        RunMode::Treadmill => "treadmill",
        RunMode::Patrol => "patrol",
    }.into());
    sw.set_run_speed(s.run_speed as i32);
    sw.set_runway_width_mode(match s.runway_width_mode {
        RunwayWidthMode::Auto => "auto",
        RunwayWidthMode::Custom => "custom",
    }.into());
    sw.set_runway_custom_width(s.runway_custom_width as i32);
    sw.set_character_scale(s.character_scale as i32);
    sw.set_sticky_guardian(s.sticky_guardian);
    sw.set_sticky_guardian_char(s.sticky_guardian_char.clone().into());
    sw.set_sticky_guardian_pose((s.sticky_guardian_pose % 4) as i32);
    sw.set_preview_action_target(st.preview_action_target.clone().into());
    sw.set_preview_action_id(st.preview_action_id.clone().into());
    sw.set_preview_action_label(
        action_preview_label(s, &st.preview_action_target, &st.preview_action_id).into(),
    );
    sync_guardian_names_to_settings(sw, s);

    // Pill widgets
    sw.set_w_clock(s.pill_widgets.clock);
    sw.set_w_date(s.pill_widgets.date);
    sw.set_w_seconds(s.pill_widgets.seconds);
    sw.set_w_cpu(s.pill_widgets.cpu);
    sw.set_w_ram(s.pill_widgets.ram);
    sw.set_w_net(s.pill_widgets.net);
    sw.set_w_captures(s.pill_widgets.captures);
    sw.set_w_files(s.pill_widgets.files);
    sw.set_w_messages(s.pill_widgets.messages);
    sw.set_w_latest_clip(s.pill_widgets.latest_clip);
    sw.set_w_note_line(s.pill_widgets.note_line);
    if sw.get_w_custom_note().as_str() != s.pill_widgets.custom_note_text {
        sw.set_w_custom_note(s.pill_widgets.custom_note_text.clone().into());
    }

    // Messaging (Dynamic Multi-Source: Feishu / WeChat / QQ / DingTalk / WeCom / Teams / Slack / Discord + Custom)
    sw.set_icon_feishu(st.chibi.app_icon_slint_image(ledge_core::MsgAppKind::Feishu));
    sw.set_icon_wechat(st.chibi.app_icon_slint_image(ledge_core::MsgAppKind::WeChat));
    sw.set_msg_sources(ModelRc::new(VecModel::from(source_rows)));
    sw.set_m_enabled(s.messaging.enabled);
    sw.set_m_feishu(s.messaging.watch_feishu);
    sw.set_m_wechat(s.messaging.watch_wechat);
    sw.set_m_other(s.messaging.watch_other_apps);
    sw.set_m_privacy(s.messaging.privacy_mode);
    sw.set_m_flow_shield(s.messaging.flow_shield_on_combo);
    if sw.get_m_vip_keywords().as_str() != s.messaging.vip_keywords {
        sw.set_m_vip_keywords(s.messaging.vip_keywords.clone().into());
    }
    let live_status = if !s.messaging.enabled {
        "当前状态：消息联动总开关已关闭".to_string()
    } else {
        let running_names = ledge_win32::notifications::probe_running_watched_sources(&sources);
        let waiting_names: Vec<&str> = sources
            .iter()
            .filter(|src| src.enabled && !running_names.iter().any(|r| r == &src.name))
            .map(|src| src.name.as_str())
            .collect();
        if running_names.is_empty() && waiting_names.is_empty() {
            if s.messaging.watch_other_apps {
                "当前状态：监听其他系统应用通知中".to_string()
            } else {
                "当前状态：请在上方勾选至少一个监听来源".to_string()
            }
        } else if waiting_names.is_empty() {
            format!("当前状态：监听中（{} 已运行）", running_names.join("、"))
        } else if running_names.is_empty() {
            format!("当前状态：等待启动（{}）", waiting_names.join("、"))
        } else {
            format!(
                "当前状态：运行中（{}） · 等待启动（{}）",
                running_names.join("、"),
                waiting_names.join("、")
            )
        }
    };
    sw.set_m_live_status(live_status.into());

    // Notifications & Health / Typing Rhythm
    sw.set_n_json_capture(s.notify.notify_json_capture);
    sw.set_n_clip_capture(s.notify.notify_clip_capture);
    sw.set_n_stash_drop(s.notify.notify_stash_drop);
    sw.set_n_json_min_kb(s.notify.json_notify_min_kb as i32);
    sw.set_n_duration_secs(s.notify.duration_secs as i32);
    sw.set_typing_rhythm_enabled(s.typing_rhythm_enabled);
    sw.set_typing_combo_bubble(s.typing_combo_bubble);
    sw.set_hydrate_reminder_enabled(s.hydrate_reminder_enabled);
    sw.set_hydrate_interval_mins(s.hydrate_interval_mins.clamp(15, 120) as i32);
    sw.set_hydrate_idle_reset_mins(s.hydrate_idle_reset_mins.clamp(1, 15) as i32);
    sync_health_and_rhythm_stats(st);

    // System & Proxy
    sw.set_hotkey_display(format_hotkey_display(&s.hotkey).into());
    sw.set_hotkey_has_value(!s.hotkey.trim().is_empty());
    sw.set_queue_mode(s.queue_mode);
    sw.set_queue_copy_hotkey_display(format_hotkey_display(&s.queue_copy_hotkey).into());
    sw.set_queue_copy_hotkey_has_value(!s.queue_copy_hotkey.trim().is_empty());
    sw.set_queue_hotkey_display(format_hotkey_display(&s.queue_hotkey).into());
    sw.set_queue_hotkey_has_value(!s.queue_hotkey.trim().is_empty());
    sw.set_queue_count(st.paste_queue.len() as i32);
    sw.set_launch_at_startup(s.launch_at_startup);
    sw.set_hide_on_fullscreen(s.hide_on_fullscreen);
    sw.set_hover_expand(s.hover_expand);
    sw.set_auto_collapse(s.auto_collapse);
    sw.set_auto_collapse_delay_ms(s.auto_collapse_delay_ms as i32);
    sw.set_single_click_paste(s.single_click_paste);
    sw.set_cpu_reactive_speed(s.cpu_reactive_speed);
    sw.set_capture_paused(s.capture_paused);
    sw.set_max_history(s.max_history.clamp(30, 2000) as i32);
    let (unpinned, pinned) = st
        .db
        .lock()
        .ok()
        .and_then(|d| d.clip_counts().ok())
        .unwrap_or((st.clips.len(), 0));
    sw.set_stored_clip_summary(format_clip_storage_summary(unpinned, pinned).into());
    sw.set_proxy_enabled(s.http_proxy_enabled);
    sync_proxy_status_to_settings(st);
}

pub(crate) fn sync_proxy_status_to_settings(st: &AppCore) {
    let Some(sw) = &st.settings_win else {
        return;
    };
    let port = st
        .proxy_guard
        .as_ref()
        .map(|p| p.port())
        .unwrap_or(st.settings.http_proxy_port);
    sw.set_proxy_addr(format!("127.0.0.1:{}", port).into());
    if let Some(p) = &st.proxy_guard {
        let (tot, cap, last) = p.metrics().snapshot();
        sw.set_proxy_running(true);
        sw.set_proxy_stats(format!("运行中 · 转发 {} 次 / 捕获 {} 条 JSON", tot, cap).into());
        sw.set_proxy_last_event(last.into());
    } else {
        sw.set_proxy_running(false);
        sw.set_proxy_stats("已停止".into());
        sw.set_proxy_last_event("".into());
    }
}

pub(crate) fn sync_health_and_rhythm_stats(st: &AppCore) {
    let Some(sw) = &st.settings_win else {
        return;
    };
    let kps = st.typing_rhythm.current_kps();
    let typing_text = if st.settings.typing_rhythm_enabled {
        format!("今日敲击 {} 次 · {:.1} 次/秒", st.typing_rhythm.today_keystrokes, kps)
    } else {
        String::new()
    };
    sw.set_typing_stats_text(typing_text.into());

    let interval = st.settings.hydrate_interval_mins.clamp(15, 120) as u32;
    let active_mins = (st.sedentary.active_work_secs / 60.0).floor() as u32;
    let hydrate_text = if !st.settings.hydrate_reminder_enabled {
        String::new()
    } else if let Some(until) = st.sedentary.snooze_until {
        let rem_m = until
            .saturating_duration_since(Instant::now())
            .as_secs()
            .div_ceil(60)
            .max(1);
        format!("约 {} 分钟后再次提醒", rem_m)
    } else {
        let rem = interval.saturating_sub(active_mins);
        format!("已专注 {} 分钟 · 距下次提醒 {} 分钟", active_mins, rem)
    };
    sw.set_hydrate_status_text(hydrate_text.into());
}

pub(crate) fn trigger_hydrate_reminder(st: &mut AppCore, island: &IslandWindow, is_test: bool) {
    const HYDRATE_MSGS: [&str; 4] = [
        "起来喝口水、活动一下肩颈吧",
        "休息 1 分钟，补充水分让眼睛也歇会儿",
        "小提示：喝杯温水，伸个懒腰再继续",
        "记得补水哦，站起来走两步状态更好",
    ];
    let tip = HYDRATE_MSGS[st.sedentary.msg_idx % HYDRATE_MSGS.len()];
    st.sedentary.msg_idx = st.sedentary.msg_idx.wrapping_add(1);
    let mins = if is_test {
        st.settings.hydrate_interval_mins.clamp(15, 120)
    } else {
        ((st.sedentary.active_work_secs / 60.0).round() as u16)
            .max(st.settings.hydrate_interval_mins.clamp(15, 120))
    };
    let label = if is_test {
        format!("久坐提醒测试 · {}", tip)
    } else {
        format!("已连续专注 {} 分钟 · {}", mins, tip)
    };
    if is_test && st.target_expanded {
        set_island_expanded(st, island, false, false);
    }
    st.chibi.trigger_event(ChibiEvent::DrinkWater);
    let (bx, by) = island_burst_origin(island);
    st.outer_fx.trigger_event_burst(bx, by, "#38bdf8", 18);
    let hop_until = Instant::now() + Duration::from_millis(2200);
    for sr in &mut st.stickies {
        if sr.record.guardian_key.is_some() {
            sr.guardian_happy_until = Some(hop_until);
            sr.win.set_toast_msg("记得喝水哦 ♥".into());
            sr.toast_until = Some(hop_until);
        }
    }
    show_drawer_full(
        st,
        island,
        "hydrate",
        if is_test { "hydrate-test".into() } else { "hydrate".into() },
        label,
        "已喝水",
        "10分钟后",
        "",
        "",
        "",
    );
}

pub(crate) fn action_preview_required_char(action_id: &str) -> Option<&'static str> {
    if action_id.starts_with("sylphy_") {
        Some("sylphy")
    } else if action_id.starts_with("roxy_") {
        Some("roxy")
    } else if action_id.starts_with("rudeus_") {
        Some("rudeus")
    } else if action_id.starts_with("eris_") {
        Some("eris")
    } else if action_id.starts_with("frieren_") {
        Some("frieren")
    } else if action_id.starts_with("lan_") {
        Some("lanyangyang")
    } else {
        None
    }
}

pub(crate) fn action_preview_label(s: &AppSettings, target: &str, action_id: &str) -> String {
    let subject = match target {
        "sylphy" | "roxy" | "rudeus" | "eris" | "frieren" | "lanyangyang" => {
            guardian_display_name(s, target)
        }
        _ => "角色".to_string(),
    };
    match action_id {
        "run" => format!("{} · 日常慢跑", subject),
        "sprint" => format!("{} · 冲刺加速", subject),
        "hop" => format!("{} · 开心跳跃", subject),
        "wave" => format!("{} · 挥手招呼", subject),
        "dash" => format!("{} · 滑步冲刺", subject),
        "peek" => format!("{} · 探头张望", subject),
        "sit" => format!("{} · 坐下歇息", subject),
        "typing_burst" => format!("{} · 打字连击动效", subject),
        "hydrate" => format!("{} · 久坐喝水提醒", subject),
        "sylphy_glide" => format!("{} · 风之滑翔", guardian_display_name(s, "sylphy")),
        "sylphy_heal" => format!("{} · 治愈绽放", guardian_display_name(s, "sylphy")),
        "sylphy_barrier" => format!("{} · 无咏唱结界", guardian_display_name(s, "sylphy")),
        "sylphy_blade" => format!("{} · 风刃连斩", guardian_display_name(s, "sylphy")),
        "roxy_lightning" => format!("{} · 雷光积雨云", guardian_display_name(s, "roxy")),
        "roxy_icicle" => format!("{} · 冰柱齐射", guardian_display_name(s, "roxy")),
        "roxy_circle" => format!("{} · 水圣魔法阵", guardian_display_name(s, "roxy")),
        "roxy_blink" => format!("{} · 帽檐眨眼", guardian_display_name(s, "roxy")),
        "rudeus_cannon" => format!("{} · 无咏唱岩炮弹", guardian_display_name(s, "rudeus")),
        "rudeus_quagmire" => format!("{} · 泥沼术", guardian_display_name(s, "rudeus")),
        "rudeus_eye" => format!("{} · 预见之眼", guardian_display_name(s, "rudeus")),
        "rudeus_pillar" => format!("{} · 土柱突刺", guardian_display_name(s, "rudeus")),
        "eris_sword" => format!("{} · 光之太刀", guardian_display_name(s, "eris")),
        "eris_maddog" => format!("{} · 狂犬三连斩", guardian_display_name(s, "eris")),
        "eris_touki" => format!("{} · 绯红斗气", guardian_display_name(s, "eris")),
        "eris_tsundere" => format!("{} · 傲娇跺脚", guardian_display_name(s, "eris")),
        "frieren_zoltraak" => format!("{} · 佐尔特拉克", guardian_display_name(s, "frieren")),
        "frieren_flower" => format!("{} · 花田魔法", guardian_display_name(s, "frieren")),
        "frieren_mimic" => format!("{} · 宝箱怪", guardian_display_name(s, "frieren")),
        "frieren_sleepy" => format!("{} · 睡懒觉", guardian_display_name(s, "frieren")),
        "lan_nap" => format!("{} · 云朵午睡", guardian_display_name(s, "lanyangyang")),
        "lan_snack" => format!("{} · 零食大餐", guardian_display_name(s, "lanyangyang")),
        "lan_panic" => format!("{} · 灰太狼来了", guardian_display_name(s, "lanyangyang")),
        "lan_bounce" => format!("{} · 冰淇淋跳", guardian_display_name(s, "lanyangyang")),
        _ => "自动巡演".into(),
    }
}

/* ================= DEDICATED NATIVE SETTINGS WINDOW ================= */

pub(crate) fn ensure_settings_window_created(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    for_offscreen_prewarm: bool,
) {
    if core.borrow().settings_win.is_some() {
        return;
    }

    let t0 = Instant::now();
    if for_offscreen_prewarm {
        core.borrow().prewarming_flag.store(true, Ordering::Release);
    } else {
        core.borrow().prewarming_flag.store(false, Ordering::Release);
    }

    let Ok(sw) = SettingsWindow::new() else {
        core.borrow().prewarming_flag.store(false, Ordering::Release);
        return;
    };

    let frames = core.borrow().settings_rendered_frames.clone();
    frames.store(0, Ordering::Release);
    let _ = sw.window().set_rendering_notifier(move |state, _api| {
        if matches!(state, slint::RenderingState::AfterRendering) {
            let n = frames.fetch_add(1, Ordering::AcqRel) + 1;
            if n <= 5 {
                bench_log(&format!("SettingsWindow AfterRendering frame #{}", n));
            }
        }
    });

    // Hide instead of destroying on close so the Win32 HWND + shared-DX12 swapchain & PSOs stay warm!
    let core_close = core.clone();
    sw.window().on_close_requested(move || {
        let mut st = core_close.borrow_mut();
        if let Some(w) = &st.settings_win {
            w.set_recording_hotkey(false);
            w.set_recording_queue_copy_hotkey(false);
            w.set_recording_queue_hotkey(false);
            w.set_preview_action_target("".into());
            w.set_preview_action_id("auto".into());
            w.set_preview_action_label("自动巡演".into());
            w.set_preview_combo_tier(0);
            w.set_preview_combo_count(0);
            w.set_preview_combo_decay(0.0);
        }
        st.chibi.clear_action_preview();
        st.preview_action_target.clear();
        st.preview_action_id = "auto".into();
        st.hotkey.set_suspended(false);
        st.settings_visible = false;
        slint::CloseRequestResponse::HideWindow
    });

    wire_settings_callbacks(&sw, core, island_weak);

    let mut st = core.borrow_mut();
    st.settings_win = Some(sw);
    st.settings_prewarming = for_offscreen_prewarm;
    st.settings_prewarm_started_at = for_offscreen_prewarm.then(Instant::now);
    sync_settings_to_window(&mut st);
    bench_log(&format!(
        "SettingsWindow::new(prewarm={})={:.1}ms",
        for_offscreen_prewarm,
        t0.elapsed().as_secs_f64() * 1000.0
    ));
}

pub(crate) fn prewarm_settings_offscreen(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
) {
    if core.borrow().settings_win.is_some() {
        return;
    }
    ensure_settings_window_created(core, island_weak, true);
    // Queue offscreen (-32000, -32000, skip_taskbar, no-activate) ShownFirstTime so Slint's event loop
    // ACTUALLY executes ensure_window() -> renderer.resume() -> resize(preferred_size) -> self.draw()!
    // The 60fps loop hides it ONLY AFTER AfterRendering finishes -> ZERO flash & <10ms open!
    if let Some(sw) = &core.borrow().settings_win {
        let _ = sw.show();
    }
}

pub(crate) fn open_or_focus_settings(core: &Rc<RefCell<AppCore>>, island_weak: &slint::Weak<IslandWindow>) {
    let t0 = Instant::now();
    // Collapse the always-on-top island to the slim top pill first so it NEVER overlaps Settings!
    if let Some(island) = island_weak.upgrade() {
        if island.get_expanded() {
            set_island_expanded(&mut core.borrow_mut(), &island, false, false);
        }
    }

    ensure_settings_window_created(core, island_weak, false);

    let mut st = core.borrow_mut();
    st.settings_prewarming = false;
    st.settings_prewarm_started_at = None;
    st.prewarming_flag.store(false, Ordering::Release);
    st.settings_visible = true;
    sync_settings_to_window(&mut st);
    sync_running_msg_apps(&st);
    if let Some(w) = &st.settings_win {
        let apps: Vec<SharedString> = ledge_win32::window::list_visible_desktop_apps()
            .into_iter()
            .take(6)
            .map(SharedString::from)
            .collect();
        w.set_running_app_names(ModelRc::new(VecModel::from(apps)));
    }
    let first_real_show = !st.settings_ever_shown;
    st.settings_ever_shown = true;

    let mut need_pending_center = false;
    if let Some(w) = &st.settings_win {
        if let Some(hwnd) = extract_hwnd(&w.window()) {
            ledge_win32::window::set_dwm_transitions_disabled(hwnd, false);
            if first_real_show {
                ledge_win32::window::center_window_on_cursor_monitor(hwnd);
            }
            #[cfg(windows)]
            {
                let _ = w.window().with_winit_window(|ww| ww.set_skip_taskbar(false));
            }
            let _ = w.show();
            ledge_win32::window::focus_window(hwnd);
        } else {
            need_pending_center = first_real_show;
            let _ = w.show();
        }
    }
    if need_pending_center {
        st.settings_pending_center = true;
    }
    bench_log(&format!(
        "open_or_focus_settings(first={})={:.1}ms",
        first_real_show,
        t0.elapsed().as_secs_f64() * 1000.0
    ));
}

pub(crate) fn wire_settings_callbacks(
    sw: &SettingsWindow,
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
) {
    let apply = |core: &Rc<RefCell<AppCore>>,
                 iw: &slint::Weak<IslandWindow>,
                 mutate: Box<dyn FnOnce(&mut AppSettings)>| {
        let Some(island) = iw.upgrade() else {
            return;
        };
        let mut st = core.borrow_mut();
        let mut next = st.settings.clone();
        mutate(&mut next);
        if let Err(e) = commit_settings(&mut st, &island, next) {
            notify_settings(&mut st, e);
            sync_settings_to_window(&mut st);
        }
    };

    // Theme mode
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_theme_mode(move |m| {
            let mode = match m.as_str() {
                "light" => ThemeMode::Light,
                "dark" => ThemeMode::Dark,
                _ => ThemeMode::System,
            };
            apply(&c, &iw, Box::new(move |s| s.theme_mode = mode));
        });
    }

    // Aura palette
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_aura_palette(move |p| {
            let pal = match p.as_str() {
                "roxy" => AuraPalette::Roxy,
                "sylphy" => AuraPalette::Sylphy,
                "eris" => AuraPalette::Eris,
                "silver" => AuraPalette::Silver,
                _ => AuraPalette::Tri,
            };
            apply(&c, &iw, Box::new(move |s| s.aura_palette = pal));
        });
    }

    // Dock edge (Top horizontal vs Right/Left vertical wind tunnel)
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_dock_edge(move |edge_s| {
            let edge = DockEdge::from_str_lossy(edge_s.as_str());
            apply(&c, &iw, Box::new(move |s| s.dock_edge = edge));
            let label = match edge {
                DockEdge::Top => "已切换默认位置为顶部横岛",
                DockEdge::Right => "已切换默认位置为右侧动态风道",
                DockEdge::Left => "已切换默认位置为左侧动态风道",
            };
            notify_settings(&mut c.borrow_mut(), label);
        });
    }

    // Per-app dynamic dock rules
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_add_app_dock_rule(move |app_raw, trig_s, act_s| {
            let norm = normalize_app_rule_name(app_raw.as_str());
            if norm.is_empty() {
                return;
            }
            let trigger = AppRuleTrigger::from_str_lossy(trig_s.as_str());
            let action = AppRuleAction::from_str_lossy(act_s.as_str());
            let rule = AppDockRule {
                id: format!("rule-{}", uuid::Uuid::new_v4().simple()),
                app_name: norm.clone(),
                trigger,
                action,
                enabled: true,
            };
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    if let Some(existing) = s
                        .app_dock_rules
                        .iter_mut()
                        .find(|r| r.app_name.eq_ignore_ascii_case(&rule.app_name) && r.trigger == rule.trigger)
                    {
                        existing.action = rule.action;
                        existing.enabled = true;
                    } else {
                        s.app_dock_rules.push(rule);
                    }
                }),
            );
            notify_settings(&mut c.borrow_mut(), format!("已保存应用规则：{}", norm));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_app_dock_rule(move |id| {
            let id_s = id.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    if let Some(r) = s.app_dock_rules.iter_mut().find(|r| r.id == id_s) {
                        r.enabled = !r.enabled;
                    }
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_app_dock_rule_trigger(move |id, trig| {
            let id_s = id.to_string();
            let tr = AppRuleTrigger::from_str_lossy(&trig);
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    if let Some(r) = s.app_dock_rules.iter_mut().find(|r| r.id == id_s) {
                        r.trigger = tr;
                    }
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_app_dock_rule_action(move |id, act| {
            let id_s = id.to_string();
            let ac = AppRuleAction::from_str_lossy(&act);
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    if let Some(r) = s.app_dock_rules.iter_mut().find(|r| r.id == id_s) {
                        r.action = ac;
                    }
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_delete_app_dock_rule(move |id| {
            let id_s = id.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    s.app_dock_rules.retain(|r| r.id != id_s);
                }),
            );
            notify_settings(&mut c.borrow_mut(), "已删除应用规则");
        });
    }
    {
        let c = core.clone();
        sw.on_refresh_running_apps(move || {
            let st = c.borrow();
            if let Some(sw_ref) = &st.settings_win {
                let apps: Vec<SharedString> = ledge_win32::window::list_visible_desktop_apps()
                    .into_iter()
                    .take(6)
                    .map(SharedString::from)
                    .collect();
                sw_ref.set_running_app_names(ModelRc::new(VecModel::from(apps)));
            }
        });
    }

    // Independent FX switches
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_fx(move |key| {
            let k = key.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| match k.as_str() {
                    "runAnim" => s.fx.run_anim = !s.fx.run_anim,
                    "rimGlow" => s.fx.rim_glow = !s.fx.rim_glow,
                    "particles" => s.fx.particles = !s.fx.particles,
                    "magicCircle" => s.fx.magic_circle = !s.fx.magic_circle,
                    "audioWave" => s.fx.audio_wave = !s.fx.audio_wave,
                    "typingCombo" => {
                        let next_on = !(s.typing_rhythm_enabled && s.typing_combo_bubble);
                        s.typing_rhythm_enabled = next_on;
                        s.typing_combo_bubble = next_on;
                    }
                    _ => {}
                }),
            );
        });
    }

    // Live desktop typing combo test (shows Style 2 HUD + speed streaks right on the desktop island!)
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_test_typing_combo(move || {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.target_expanded {
                set_island_expanded(&mut st, &island, false, false);
            }
            if !st.settings.typing_rhythm_enabled || !st.settings.typing_combo_bubble {
                let mut next = st.settings.clone();
                next.typing_rhythm_enabled = true;
                next.typing_combo_bubble = true;
                let _ = commit_settings(&mut st, &island, next);
            }
            let now = Instant::now();
            st.combo_test_started_at = Some(now);
            st.combo_test_until = Some(now + Duration::from_millis(4800));
            st.combo_bump = 1.0;
            st.chibi.trigger_event(ChibiEvent::TypingBurst);
            let (bx, by) = island_burst_origin(&island);
            st.outer_fx.trigger_event_burst(bx, by, "#f97316", 16);
            notify_settings(&mut st, "正在桌面展示打字连击动效");
        });
    }

    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_all_fx(move || {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            let any_on = st.settings.fx.run_anim
                || st.settings.fx.rim_glow
                || st.settings.fx.particles
                || st.settings.fx.magic_circle
                || st.settings.fx.audio_wave;
            let mut next = st.settings.clone();
            let v = !any_on;
            next.fx.run_anim = v;
            next.fx.rim_glow = v;
            next.fx.particles = v;
            next.fx.magic_circle = v;
            next.fx.audio_wave = v;
            if let Ok(()) = commit_settings(&mut st, &island, next) {
                notify_settings(
                    &mut st,
                    if any_on { "已一键静默全部动画与光效" } else { "已恢复全部动画与光效" },
                );
            }
        });
    }

    // Showcase & Roster
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_show_builtins(move || {
            apply(&c, &iw, Box::new(|s| s.show_builtin_characters = !s.show_builtin_characters));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_all_builtins(move |on| {
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    s.characters.sylphy = on;
                    s.characters.roxy = on;
                    s.characters.rudeus = on;
                    s.characters.eris = on;
                    s.characters.frieren = on;
                    s.characters.lanyangyang = on;
                    s.characters.custom_media_path = None;
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_roster_item(move |id, is_builtin| {
            let id_s = id.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    if is_builtin {
                        match id_s.as_str() {
                            "builtin:sylphy" => s.characters.sylphy = !s.characters.sylphy,
                            "builtin:roxy" => s.characters.roxy = !s.characters.roxy,
                            "builtin:rudeus" => s.characters.rudeus = !s.characters.rudeus,
                            "builtin:eris" => s.characters.eris = !s.characters.eris,
                            "builtin:frieren" => s.characters.frieren = !s.characters.frieren,
                            "builtin:lanyangyang" => {
                                s.characters.lanyangyang = !s.characters.lanyangyang
                            }
                            _ => {}
                        }
                    } else if let Some(pos) =
                        s.enabled_custom_packs.iter().position(|x| x == &id_s)
                    {
                        s.enabled_custom_packs.remove(pos);
                    } else {
                        s.enabled_custom_packs.push(id_s);
                    }
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_commit_alias(move |id, val| {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            let id_s = id.to_string();
            let trimmed = val.trim().to_string();
            let mut next = st.settings.clone();
            if trimmed.is_empty() {
                next.character_aliases.remove(&id_s);
            } else {
                next.character_aliases.insert(id_s, trimmed);
            }
            // Save without rebuilding the entire roster model while user is typing (preserves cursor!)
            let _ = st.settings_store.save(&next);
            st.settings = next;
            if let Some(sw_ref) = &st.settings_win {
                sync_guardian_names_to_settings(sw_ref, &st.settings);
            }
            apply_theme_and_settings_to_island(&mut st, &island);
        });
    }
    {
        let c = core.clone();
        sw.on_open_characters_dir(move || {
            let mut st = c.borrow_mut();
            let dir = ensure_characters_dir(&st.data_dir);
            let _ = ledge_win32::files::run_quick_command("open", &dir.to_string_lossy());
            notify_settings(&mut st, "已打开自定义角色目录");
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_rescan_packs(move || {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            let packs = scan_custom_packs(&st.data_dir);
            let cnt = packs.len();
            st.chibi.sync_custom_packs(&packs);
            st.custom_packs = packs;
            apply_theme_and_settings_to_island(&mut st, &island);
            sync_settings_to_window(&mut st);
            notify_settings(&mut st, format!("已扫描角色目录，发现 {} 个自定义角色", cnt));
        });
    }
    {
        let c = core.clone();
        sw.on_open_character_docs(move || {
            let mut st = c.borrow_mut();
            let dir = ensure_characters_dir(&st.data_dir);
            let doc = dir.join("自定义角色接入文档.md");
            let _ = std::fs::write(&doc, CUSTOM_CHARACTER_DOCS);
            let _ = ledge_win32::files::run_quick_command("open", &doc.to_string_lossy());
            notify_settings(&mut st, "已打开自定义角色接入文档");
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_pick_custom_media(move || {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("透明动图 / 图片", &["gif", "webp", "png"])
                .pick_file()
            {
                let p = path.to_string_lossy().to_string();
                apply(
                    &c,
                    &iw,
                    Box::new(move |s| s.characters.custom_media_path = Some(p)),
                );
                notify_settings(&mut c.borrow_mut(), "已应用自定义高清动图素材");
            }
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_clear_custom_media(move || {
            apply(&c, &iw, Box::new(|s| s.characters.custom_media_path = None));
            notify_settings(&mut c.borrow_mut(), "已恢复角色展示台");
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_showcase_mode(move |m| {
            let mode = match m.as_str() {
                "run" => ShowcaseMode::Run,
                "idle" => ShowcaseMode::Idle,
                _ => ShowcaseMode::Random,
            };
            apply(&c, &iw, Box::new(move |s| s.showcase_mode = mode));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_run_mode(move |m| {
            let mode = if m == "patrol" { RunMode::Patrol } else { RunMode::Treadmill };
            apply(&c, &iw, Box::new(move |s| s.run_mode = mode));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_run_speed(move |v| {
            apply(&c, &iw, Box::new(move |s| s.run_speed = v.clamp(1, 10) as u8));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_runway_width_mode(move |m| {
            let mode = if m == "custom" {
                RunwayWidthMode::Custom
            } else {
                RunwayWidthMode::Auto
            };
            apply(&c, &iw, Box::new(move |s| s.runway_width_mode = mode));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_runway_custom_width(move |v| {
            apply(
                &c,
                &iw,
                Box::new(move |s| s.runway_custom_width = v.clamp(140, 520) as u16),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_character_scale(move |v| {
            apply(
                &c,
                &iw,
                Box::new(move |s| s.character_scale = v.clamp(28, 46) as u8),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_sticky_guardian_char(move |ch| {
            let val = match ch.as_str() {
                "sylphy" | "roxy" | "rudeus" | "eris" | "frieren" | "lanyangyang" => ch.to_string(),
                _ => "auto".to_string(),
            };
            let val_for_label = val.clone();
            apply(&c, &iw, Box::new(move |s| s.sticky_guardian_char = val));
            let mut st = c.borrow_mut();
            let label = if val_for_label == "auto" {
                "默认守卫已设为自动轮换".to_string()
            } else {
                format!("默认守卫已设为 {}", guardian_display_name(&st.settings, &val_for_label))
            };
            notify_settings(&mut st, label);
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_sticky_guardian_pose(move |pose| {
            let p = pose.clamp(0, 3) as u8;
            let pose_lbl = match p {
                1 => "挥手",
                2 => "绝技",
                3 => "小跑",
                _ => "打盹",
            };
            apply(&c, &iw, Box::new(move |s| s.sticky_guardian_pose = p));
            notify_settings(&mut c.borrow_mut(), format!("默认守卫姿态已设为 {}", pose_lbl));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_action_preview(move |tgt, act| {
            let tgt_s = tgt.to_string();
            let act_s = act.to_string();
            let mut st = c.borrow_mut();
            if act_s != "auto" {
                let req_char = action_preview_required_char(&act_s).or_else(|| match tgt_s.as_str() {
                    "sylphy" => Some("sylphy"),
                    "roxy" => Some("roxy"),
                    "rudeus" => Some("rudeus"),
                    "eris" => Some("eris"),
                    "frieren" => Some("frieren"),
                    "lanyangyang" => Some("lanyangyang"),
                    _ => None,
                });
                if let Some(req) = req_char {
                    let enabled = st.settings.show_builtin_characters
                        && match req {
                            "sylphy" => st.settings.characters.sylphy,
                            "roxy" => st.settings.characters.roxy,
                            "rudeus" => st.settings.characters.rudeus,
                            "eris" => st.settings.characters.eris,
                            "frieren" => st.settings.characters.frieren,
                            "lanyangyang" => st.settings.characters.lanyangyang,
                            _ => false,
                        };
                    if !enabled {
                        let name = guardian_display_name(&st.settings, req);
                        notify_settings(&mut st, format!("请先在下方开启「{}」再演练动作", name));
                        return;
                    }
                }
                if !st.settings.fx.run_anim {
                    notify_settings(&mut st, "当前已关闭角色跑动动效，请先在「外观与动效」中开启");
                    return;
                }
            }
            let eff_target = if act_s == "auto" {
                String::new()
            } else {
                action_preview_required_char(&act_s)
                    .map(str::to_string)
                    .unwrap_or(tgt_s)
            };
            st.preview_action_target = eff_target.clone();
            st.preview_action_id = act_s.clone();
            st.chibi.set_action_preview(&eff_target, &act_s);
            let (bx, by) = iw
                .upgrade()
                .map(|isl| island_burst_origin(&isl))
                .unwrap_or((540.0, 26.0));
            if act_s == "typing_burst" {
                st.outer_fx.trigger_event_burst(bx, by, "#f59e0b", 16);
            } else if act_s == "hydrate" {
                st.outer_fx.trigger_event_burst(bx, by, "#38bdf8", 16);
            }
            let lbl = action_preview_label(&st.settings, &eff_target, &act_s);
            if let Some(w) = &st.settings_win {
                w.set_preview_action_target(eff_target.into());
                w.set_preview_action_id(act_s.into());
                w.set_preview_action_label(lbl.into());
            }
        });
    }

    // Pill widgets
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_pill_widget(move |key| {
            let k = key.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| match k.as_str() {
                    "clock" => s.pill_widgets.clock = !s.pill_widgets.clock,
                    "date" => s.pill_widgets.date = !s.pill_widgets.date,
                    "seconds" => s.pill_widgets.seconds = !s.pill_widgets.seconds,
                    "cpu" => s.pill_widgets.cpu = !s.pill_widgets.cpu,
                    "ram" => s.pill_widgets.ram = !s.pill_widgets.ram,
                    "net" => s.pill_widgets.net = !s.pill_widgets.net,
                    "captures" => s.pill_widgets.captures = !s.pill_widgets.captures,
                    "files" => s.pill_widgets.files = !s.pill_widgets.files,
                    "messages" => s.pill_widgets.messages = !s.pill_widgets.messages,
                    "latestClip" => s.pill_widgets.latest_clip = !s.pill_widgets.latest_clip,
                    "noteLine" => s.pill_widgets.note_line = !s.pill_widgets.note_line,
                    _ => {}
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_custom_note(move |val| {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            st.settings.pill_widgets.custom_note_text = val.to_string();
            let _ = st.settings_store.save(&st.settings);
            update_pill_widgets(&mut st, &island);
        });
    }

    // Notifications & Health / Typing Rhythm
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_notify(move |k| {
            let ks = k.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| match ks.as_str() {
                    "json" => s.notify.notify_json_capture = !s.notify.notify_json_capture,
                    "clip" => s.notify.notify_clip_capture = !s.notify.notify_clip_capture,
                    "stash" => s.notify.notify_stash_drop = !s.notify.notify_stash_drop,
                    "typingRhythm" => s.typing_rhythm_enabled = !s.typing_rhythm_enabled,
                    "typingComboBubble" => s.typing_combo_bubble = !s.typing_combo_bubble,
                    "hydrateReminder" => s.hydrate_reminder_enabled = !s.hydrate_reminder_enabled,
                    _ => {}
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_notify_min_kb(move |kb| {
            apply(&c, &iw, Box::new(move |s| s.notify.json_notify_min_kb = kb.max(0) as u32));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_notify_duration(move |sec| {
            let clamped = sec.clamp(0, 60) as u8;
            {
                let st = c.borrow();
                if st.settings.notify.duration_secs == clamped {
                    return;
                }
            }
            apply(&c, &iw, Box::new(move |s| s.notify.duration_secs = clamped));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_test_notify_preview(move || {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.target_expanded {
                set_island_expanded(&mut st, &island, false, false);
            }
            let secs = st.settings.notify.duration_secs;
            let label = if secs == 0 {
                "测试提醒 · 手动关闭".to_string()
            } else {
                format!("测试提醒 · {} 秒后消失", secs)
            };
            show_drawer_full(
                &mut st,
                &island,
                "clip",
                "notify-preview".into(),
                label,
                "",
                "",
                "",
                "",
                "",
            );
            notify_settings(&mut st, "已在顶岛发送测试提醒");
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_msg_setting(move |k| {
            let ks = k.to_string();
            let is_privacy = ks == "privacy";
            apply(
                &c,
                &iw,
                Box::new(move |s| match ks.as_str() {
                    "enabled" => s.messaging.enabled = !s.messaging.enabled,
                    "feishu" => {
                        let cur = s.messaging.watch_feishu;
                        s.messaging.set_source_enabled("feishu", !cur);
                    }
                    "wechat" => {
                        let cur = s.messaging.watch_wechat;
                        s.messaging.set_source_enabled("wechat", !cur);
                    }
                    "other" => s.messaging.watch_other_apps = !s.messaging.watch_other_apps,
                    "privacy" => s.messaging.privacy_mode = !s.messaging.privacy_mode,
                    "flowShield" => {
                        s.messaging.flow_shield_on_combo = !s.messaging.flow_shield_on_combo
                    }
                    _ => {}
                }),
            );
            if is_privacy {
                if let Some(island) = iw.upgrade() {
                    let mut st = c.borrow_mut();
                    push_recent_messages_to_island(&mut st, &island);
                    sync_active_msg_drawer_text(&st, &island);
                }
            }
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_msg_source(move |id| {
            let id_s = id.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    s.messaging.ensure_sources_initialized();
                    let cur = s
                        .messaging
                        .sources
                        .iter()
                        .find(|x| x.id == id_s)
                        .map(|x| x.enabled)
                        .unwrap_or(false);
                    s.messaging.set_source_enabled(&id_s, !cur);
                }),
            );
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_add_custom_msg_source(move |raw| {
            let Some(mut new_src) = make_custom_app_source(raw.as_str()) else {
                notify_settings(
                    &mut c.borrow_mut(),
                    "请输入有效的应用名或进程名（例如 QQ、Telegram）",
                );
                return;
            };
            for h in ledge_win32::notifications::discover_aumid_hints_for_processes(
                &new_src.process_hints,
            ) {
                if !new_src.aumid_hints.iter().any(|x| x.eq_ignore_ascii_case(&h)) {
                    new_src.aumid_hints.push(h);
                }
            }
            let display_name = new_src.name.clone();
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    s.messaging.ensure_sources_initialized();
                    if let Some(existing) = s.messaging.sources.iter_mut().find(|x| {
                        x.id.eq_ignore_ascii_case(&new_src.id)
                            || x.name.eq_ignore_ascii_case(&new_src.name)
                            || new_src
                                .process_hints
                                .iter()
                                .any(|h| x.matches_process(h))
                    }) {
                        existing.enabled = true;
                        let eid = existing.id.clone();
                        s.messaging.set_source_enabled(&eid, true);
                    } else {
                        s.messaging.sources.push(new_src);
                    }
                }),
            );
            let mut st = c.borrow_mut();
            if let Some(sw_ref) = &st.settings_win {
                sw_ref.set_custom_msg_app_input("".into());
            }
            sync_running_msg_apps(&st);
            notify_settings(&mut st, format!("已添加监听来源：{}", display_name));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_remove_custom_msg_source(move |id| {
            let id_s = id.to_string();
            apply(
                &c,
                &iw,
                Box::new(move |s| {
                    s.messaging.ensure_sources_initialized();
                    s.messaging.sources.retain(|x| x.builtin || x.id != id_s);
                }),
            );
            let mut st = c.borrow_mut();
            sync_running_msg_apps(&st);
            notify_settings(&mut st, "已移除自定义监听来源");
        });
    }
    {
        let c = core.clone();
        sw.on_refresh_running_msg_apps(move || {
            sync_running_msg_apps(&c.borrow());
        });
    }
    {
        let c = core.clone();
        sw.on_set_msg_vip_keywords(move |val| {
            let mut st = c.borrow_mut();
            st.settings.messaging.vip_keywords = val.to_string();
            let _ = st.settings_store.save(&st.settings);
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_simulate_msg(move |preset| {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            if st.target_expanded {
                set_island_expanded(&mut st, &island, false, false);
            }
            let p = preset.to_string();
            simulate_demo_message(&mut st, &island, &p);
            let toast = match p.as_str() {
                "wechat" => "已在灵动岛触发「微信传信」全员动效",
                "vip" => "已在灵动岛触发「VIP 惊跳」全员动效",
                "spam" => "已在灵动岛触发「刷屏闪避」全员动效",
                _ => "已在灵动岛触发「飞书举信」全员动效",
            };
            notify_settings(&mut st, toast);
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_hydrate_interval(move |mins| {
            let clamped = mins.clamp(15, 120) as u16;
            {
                let st = c.borrow();
                if st.settings.hydrate_interval_mins == clamped {
                    return;
                }
            }
            apply(&c, &iw, Box::new(move |s| s.hydrate_interval_mins = clamped));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_hydrate_idle_reset(move |mins| {
            let clamped = mins.clamp(1, 15) as u8;
            {
                let st = c.borrow();
                if st.settings.hydrate_idle_reset_mins == clamped {
                    return;
                }
            }
            apply(&c, &iw, Box::new(move |s| s.hydrate_idle_reset_mins = clamped));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_test_hydrate_reminder(move || {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            trigger_hydrate_reminder(&mut st, &island, true);
            notify_settings(&mut st, "已在顶岛触发久坐喝水提醒预览");
        });
    }
    {
        let c = core.clone();
        sw.on_reset_hydrate_timer(move || {
            let mut st = c.borrow_mut();
            st.sedentary.active_work_secs = 0.0;
            st.sedentary.snooze_until = None;
            st.sedentary.reminder_active = false;
            sync_health_and_rhythm_stats(&st);
            notify_settings(&mut st, "已重置久坐专注计时");
        });
    }

    // Hotkey & System & Proxy
    {
        let c = core.clone();
        sw.on_toggle_hotkey_recording(move || {
            let mut st = c.borrow_mut();
            let next_rec = st
                .settings_win
                .as_ref()
                .map(|w| !w.get_recording_hotkey())
                .unwrap_or(false);
            if let Some(w) = &st.settings_win {
                w.set_recording_hotkey(next_rec);
                if next_rec {
                    w.set_recording_queue_copy_hotkey(false);
                    w.set_recording_queue_hotkey(false);
                }
            }
            st.hotkey.set_suspended(next_rec);
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_record_hotkey_event(move |text, ctrl, alt, shift, meta| {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            if text.as_str() == "\u{001b}" && !ctrl && !alt && !shift && !meta {
                if let Some(w) = &st.settings_win {
                    w.set_recording_hotkey(false);
                }
                st.hotkey.set_suspended(false);
                return;
            }
            match slint_key_to_combo(text.as_str(), ctrl, alt, shift, meta) {
                Ok(None) => {}
                Ok(Some(combo)) => {
                    if let Some(w) = &st.settings_win {
                        w.set_recording_hotkey(false);
                    }
                    st.hotkey.set_suspended(false);
                    let mut next = st.settings.clone();
                    next.hotkey = combo.clone();
                    match commit_settings(&mut st, &island, next) {
                        Ok(()) => notify_settings(
                            &mut st,
                            format!("已绑定热键：{}", format_hotkey_display(&combo)),
                        ),
                        Err(err) => {
                            notify_settings(&mut st, err);
                            sync_settings_to_window(&mut st);
                        }
                    }
                }
                Err(msg) => notify_settings(&mut st, msg),
            }
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_clear_hotkey(move || {
            apply(&c, &iw, Box::new(|s| s.hotkey.clear()));
            notify_settings(&mut c.borrow_mut(), "已关闭全局唤出热键");
        });
    }
    {
        let c = core.clone();
        sw.on_toggle_queue_copy_hotkey_recording(move || {
            let mut st = c.borrow_mut();
            let next_rec = st
                .settings_win
                .as_ref()
                .map(|w| !w.get_recording_queue_copy_hotkey())
                .unwrap_or(false);
            if let Some(w) = &st.settings_win {
                w.set_recording_queue_copy_hotkey(next_rec);
                if next_rec {
                    w.set_recording_hotkey(false);
                    w.set_recording_queue_hotkey(false);
                }
            }
            st.hotkey.set_suspended(next_rec);
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_record_queue_copy_hotkey_event(move |text, ctrl, alt, shift, meta| {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            if text.as_str() == "\u{001b}" && !ctrl && !alt && !shift && !meta {
                if let Some(w) = &st.settings_win {
                    w.set_recording_queue_copy_hotkey(false);
                }
                st.hotkey.set_suspended(false);
                return;
            }
            match slint_key_to_combo(text.as_str(), ctrl, alt, shift, meta) {
                Ok(None) => {}
                Ok(Some(combo)) => {
                    if let Some(w) = &st.settings_win {
                        w.set_recording_queue_copy_hotkey(false);
                    }
                    st.hotkey.set_suspended(false);
                    let mut next = st.settings.clone();
                    next.queue_copy_hotkey = combo.clone();
                    match commit_settings(&mut st, &island, next) {
                        Ok(()) => notify_settings(
                            &mut st,
                            format!("已绑定入队热键：{}", format_hotkey_display(&combo)),
                        ),
                        Err(err) => {
                            notify_settings(&mut st, err);
                            sync_settings_to_window(&mut st);
                        }
                    }
                }
                Err(msg) => notify_settings(&mut st, msg),
            }
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_clear_queue_copy_hotkey(move || {
            apply(&c, &iw, Box::new(|s| s.queue_copy_hotkey.clear()));
            notify_settings(&mut c.borrow_mut(), "已清空复制入队热键");
        });
    }
    {
        let c = core.clone();
        sw.on_toggle_queue_hotkey_recording(move || {
            let mut st = c.borrow_mut();
            let next_rec = st
                .settings_win
                .as_ref()
                .map(|w| !w.get_recording_queue_hotkey())
                .unwrap_or(false);
            if let Some(w) = &st.settings_win {
                w.set_recording_queue_hotkey(next_rec);
                if next_rec {
                    w.set_recording_hotkey(false);
                    w.set_recording_queue_copy_hotkey(false);
                }
            }
            st.hotkey.set_suspended(next_rec);
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_record_queue_hotkey_event(move |text, ctrl, alt, shift, meta| {
            let Some(island) = iw.upgrade() else { return };
            let mut st = c.borrow_mut();
            if text.as_str() == "\u{001b}" && !ctrl && !alt && !shift && !meta {
                if let Some(w) = &st.settings_win {
                    w.set_recording_queue_hotkey(false);
                }
                st.hotkey.set_suspended(false);
                return;
            }
            match slint_key_to_combo(text.as_str(), ctrl, alt, shift, meta) {
                Ok(None) => {}
                Ok(Some(combo)) => {
                    if let Some(w) = &st.settings_win {
                        w.set_recording_queue_hotkey(false);
                    }
                    st.hotkey.set_suspended(false);
                    let mut next = st.settings.clone();
                    next.queue_hotkey = combo.clone();
                    match commit_settings(&mut st, &island, next) {
                        Ok(()) => notify_settings(
                            &mut st,
                            format!("已绑定队列热键：{}", format_hotkey_display(&combo)),
                        ),
                        Err(err) => {
                            notify_settings(&mut st, err);
                            sync_settings_to_window(&mut st);
                        }
                    }
                }
                Err(msg) => notify_settings(&mut st, msg),
            }
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_clear_queue_hotkey(move || {
            apply(&c, &iw, Box::new(|s| s.queue_hotkey.clear()));
            notify_settings(&mut c.borrow_mut(), "已清空队列粘贴热键");
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_clear_queue(move || {
            let mut st = c.borrow_mut();
            st.paste_queue.clear();
            if let Some(island) = iw.upgrade() {
                sync_queue_to_island(&st, &island);
            }
            if let Some(w) = &st.settings_win {
                w.set_queue_count(0);
            }
            notify_settings(&mut st, "已清空粘贴队列");
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_toggle_system_flag(move |k| {
            let Some(island) = iw.upgrade() else { return };
            let ks = k.to_string();
            let mut st = c.borrow_mut();
            let mut next = st.settings.clone();
            match ks.as_str() {
                "stickyGuardian" => next.sticky_guardian = !next.sticky_guardian,
                "queueMode" => next.queue_mode = !next.queue_mode,
                "hoverExpand" => next.hover_expand = !next.hover_expand,
                "autoCollapse" => next.auto_collapse = !next.auto_collapse,
                "singleClickPaste" => next.single_click_paste = !next.single_click_paste,
                "startup" => next.launch_at_startup = !next.launch_at_startup,
                "fullscreen" => next.hide_on_fullscreen = !next.hide_on_fullscreen,
                "cpuSpeed" => next.cpu_reactive_speed = !next.cpu_reactive_speed,
                "pauseClip" => next.capture_paused = !next.capture_paused,
                "proxy" => next.http_proxy_enabled = !next.http_proxy_enabled,
                _ => {}
            }
            match commit_settings(&mut st, &island, next) {
                Ok(()) => match ks.as_str() {
                    "queueMode" => {
                        let msg = if st.settings.queue_mode {
                            format!(
                                "队列快捷键已开启 · {} 入队 / {} 粘出",
                                format_hotkey_display(&st.settings.queue_copy_hotkey),
                                format_hotkey_display(&st.settings.queue_hotkey)
                            )
                        } else {
                            "已关闭队列快捷键".into()
                        };
                        notify_settings(&mut st, msg);
                    }
                    "stickyGuardian" => {
                        let msg = if st.settings.sticky_guardian {
                            "已开启桌面贴片守卫"
                        } else {
                            "已关闭桌面贴片守卫"
                        };
                        notify_settings(&mut st, msg);
                    }
                    "pauseClip" => {
                        let msg = if st.settings.capture_paused {
                            "已关闭粘贴板自动监听"
                        } else {
                            "已开启粘贴板自动监听"
                        };
                        notify_settings(&mut st, msg);
                    }
                    _ => {}
                },
                Err(e) => {
                    notify_settings(&mut st, e);
                    sync_settings_to_window(&mut st);
                }
            }
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_auto_collapse_delay(move |ms| {
            let clamped = ms.clamp(100, 3000) as u32;
            apply(&c, &iw, Box::new(move |s| s.auto_collapse_delay_ms = clamped));
        });
    }
    {
        let c = core.clone();
        let iw = island_weak.clone();
        sw.on_set_max_history(move |limit| {
            let Some(island) = iw.upgrade() else {
                return;
            };
            let clamped = limit.clamp(30, 2000) as usize;
            let mut st = c.borrow_mut();
            if st.settings.max_history == clamped {
                return;
            }
            let mut next = st.settings.clone();
            next.max_history = clamped;
            if let Err(e) = commit_settings(&mut st, &island, next) {
                notify_settings(&mut st, e);
                sync_settings_to_window(&mut st);
            } else {
                st.pending_prune_at = Some(Instant::now() + Duration::from_millis(650));
            }
        });
    }
    {
        let c = core.clone();
        sw.on_copy_proxy_addr(move || {
            let mut st = c.borrow_mut();
            let addr = format!("127.0.0.1:{}", st.settings.http_proxy_port);
            let _ = ledge_win32::clipboard::write_text_clipboard(&addr);
            notify_settings(&mut st, format!("已复制代理地址 {}", addr));
        });
    }
}

