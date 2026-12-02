#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod annotator;
mod chibi_engine;
mod clipboard_ctrl;
mod command_palette;
mod hotkey;
mod island_ctrl;
mod json_ctrl;
mod msg_ctrl;
mod outer_fx;
mod settings_ctrl;
mod state;
mod sticky_mgr;
mod tick;
mod tray;

use crate::chibi_engine::{ChibiEngine, BUILTIN_PRESETS};
use crate::clipboard_ctrl::{
    clip_list_limit, push_clips_to_island, push_quick_cmds_to_island, push_stash_to_island,
    sync_queue_to_island,
};
use crate::hotkey::HotkeyController;
use crate::island_ctrl::{
    apply_theme_and_settings_to_island, ensure_island_win32_ready, update_clock_and_timestamp,
    wire_island_callbacks,
};
use crate::json_ctrl::start_proxy_if_enabled;
use crate::outer_fx::OuterFxEngine;
use crate::state::{
    bench_log, make_bg_flags, resolve_data_dir, AppCore, AppMsg, PomodoroState, SedentaryState,
    TypingRhythmState,
};
use crate::tick::run_frame_tick;
use crate::tray::TrayController;

use chrono::{Datelike, Local};
use ledge_core::packs::scan_custom_packs;
use ledge_core::proxy::CaptureStore;
use ledge_core::{NoteItem, SettingsStore};
use ledge_storage::LedgeDb;
use ledge_win32::clipboard::CapturedClip;
use ledge_win32::input_rhythm::TypingPulseMonitor;
use ledge_win32::monitor::SysStats;
use ledge_win32::paste::PasteTracker;

use slint::winit_030::{winit, WinitWindowAccessor};
use slint::{ComponentHandle, SharedString, Timer, TimerMode};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use winit::platform::windows::WindowAttributesExtWindows;

slint::include_modules!();

fn poll_once_sync<F: std::future::Future>(f: F) -> Option<F::Output> {
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => Some(v),
        std::task::Poll::Pending => None,
    }
}

/// Create ONE shared DX12 WGPU Instance + Adapter + Device + Queue for the whole process.
/// Sharing a single `wgpu::Device` across Island, Settings, and every StickyNoteWindow avoids
/// per-window DXGI enumeration + ID3D12Device creation AND reuses wgpu_hal's DX12 FXC shader_cache
/// across all windows (zero redundant D3DCompile stalls after the first frame!).
fn init_shared_wgpu_dx12() -> Option<slint::wgpu_30::WGPUConfiguration> {
    use slint::wgpu_30::wgpu;

    let t0 = Instant::now();
    let mut backend_options = wgpu::BackendOptions::from_env_or_default();
    #[cfg(windows)]
    {
        // Composition swapchain is required for per-pixel alpha transparency under DX12 on Windows.
        backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    }

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        flags: wgpu::InstanceFlags::empty(),
        backend_options,
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let t1 = Instant::now();

    let adapters = poll_once_sync(instance.enumerate_adapters(wgpu::Backends::DX12))?;
    let adapter = adapters
        .into_iter()
        .filter(|a| a.get_info().device_type != wgpu::DeviceType::Cpu)
        .max_by_key(|a| match a.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu => 3,
            wgpu::DeviceType::IntegratedGpu => 2,
            wgpu::DeviceType::VirtualGpu => 1,
            _ => 0,
        })?;
    let adapter_name = adapter.get_info().name.clone();
    let t2 = Instant::now();

    let (device, queue) = poll_once_sync(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ledge-shared-dx12"),
        // femtovg requires no optional features; avoid enabling MAPPABLE_PRIMARY_BUFFERS on discrete GPUs!
        required_features: wgpu::Features::empty(),
        required_limits: adapter.limits(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        trace: wgpu::Trace::default(),
    }))?
    .ok()?;
    let t3 = Instant::now();

    bench_log(&format!(
        "init_shared_wgpu_dx12 ok ({}): instance={:.1}ms enum={:.1}ms device={:.1}ms total={:.1}ms",
        adapter_name,
        t1.duration_since(t0).as_secs_f64() * 1000.0,
        t2.duration_since(t1).as_secs_f64() * 1000.0,
        t3.duration_since(t2).as_secs_f64() * 1000.0,
        t3.duration_since(t0).as_secs_f64() * 1000.0,
    ));

    Some(slint::wgpu_30::WGPUConfiguration::Manual {
        instance,
        adapter,
        device,
        queue,
    })
}


fn main() -> Result<(), Box<dyn std::error::Error>> {
    bench_log("main() start");
    tracing_subscriber::fmt()
        .with_env_filter("ledge=info,warn")
        .init();

    // 1. Single-instance guard (if already running, focus existing window and exit)
    let _single_guard = match ledge_win32::window::acquire_single_instance(
        "LedgeNativeSingleInstanceMutex",
        Some("Ledge"),
    ) {
        Some(g) => g,
        None => return Ok(()),
    };

    // 2. Configure pure-native GPU-accelerated shared DX12 transparent backend (with graceful fallback)
    std::env::set_var("WGPU_BACKEND", "dx12");
    let prewarming_flag = Arc::new(AtomicBool::new(false));
    let creating_sticky_flag = Arc::new(AtomicBool::new(false));
    let make_hook = |prewarm: Arc<AtomicBool>, sticky: Arc<AtomicBool>| {
        move |attrs: winit::window::WindowAttributes| -> winit::window::WindowAttributes {
            let is_prewarm = prewarm.load(Ordering::Acquire);
            if sticky.load(Ordering::Acquire) || attrs.title == "Ledge · 桌面贴片" {
                #[cfg(windows)]
                {
                    let a = attrs
                        .with_transparent(true)
                        .with_decorations(false)
                        .with_skip_taskbar(true);
                    if is_prewarm {
                        a.with_position(winit::dpi::PhysicalPosition::new(-32000, -32000))
                            .with_active(false)
                    } else {
                        a
                    }
                }
                #[cfg(not(windows))]
                {
                    attrs.with_transparent(true).with_decorations(false)
                }
            } else if is_prewarm {
                #[cfg(windows)]
                {
                    attrs
                        .with_position(winit::dpi::PhysicalPosition::new(-32000, -32000))
                        .with_skip_taskbar(true)
                        .with_active(false)
                }
                #[cfg(not(windows))]
                {
                    attrs
                        .with_position(winit::dpi::PhysicalPosition::new(-32000, -32000))
                        .with_active(false)
                }
            } else if attrs.title == "Ledge" {
                #[cfg(windows)]
                {
                    attrs
                        .with_transparent(true)
                        .with_decorations(false)
                        .with_skip_taskbar(true)
                        .with_active(false)
                }
                #[cfg(not(windows))]
                {
                    attrs.with_transparent(true).with_decorations(false)
                }
            } else {
                attrs
            }
        }
    };

    let shared_wgpu_ok = if let Some(cfg) = init_shared_wgpu_dx12() {
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("femtovg-wgpu".into())
            .require_wgpu_30(cfg)
            .with_winit_window_attributes_hook(make_hook(
                prewarming_flag.clone(),
                creating_sticky_flag.clone(),
            ))
            .select()
            .is_ok()
    } else {
        false
    };

    if !shared_wgpu_ok
        && slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("femtovg-wgpu".into())
            .with_winit_window_attributes_hook(make_hook(
                prewarming_flag.clone(),
                creating_sticky_flag.clone(),
            ))
            .select()
            .is_err()
    {
        let _ = slint::BackendSelector::new()
            .backend_name("winit".into())
            .with_winit_window_attributes_hook(make_hook(
                prewarming_flag.clone(),
                creating_sticky_flag.clone(),
            ))
            .select();
    }
    bench_log(&format!("backend selected (shared_wgpu={})", shared_wgpu_ok));

    // 3. Init shared Ledge data directory, settings, and SQLite DB
    let data_dir = resolve_data_dir();
    let settings_store = SettingsStore::new(&data_dir)?;
    let mut settings = settings_store.load();
    settings.max_history = settings.max_history.clamp(30, 2000);
    settings.messaging.ensure_sources_initialized();
    settings.launch_at_startup = ledge_win32::startup::is_logon_startup_enabled();
    let db = Arc::new(Mutex::new(LedgeDb::open(&data_dir)?));
    let paste_tracker = Arc::new(PasteTracker::new());
    let capture_store = Arc::new(Mutex::new(CaptureStore::default()));
    let (tx, rx) = mpsc::channel::<AppMsg>();

    // 4. Create transparent top-edge Island window (HWND is created when show() is called!)
    let t_island_new = Instant::now();
    let island = IslandWindow::new()?;
    let island_rendered_frames = Arc::new(AtomicUsize::new(0));
    {
        let frames = island_rendered_frames.clone();
        let _ = island.window().set_rendering_notifier(move |state, _api| match state {
            slint::RenderingState::RenderingSetup => {
                bench_log("IslandWindow RenderingSetup");
            }
            slint::RenderingState::BeforeRendering => {
                if frames.load(Ordering::Acquire) < 3 {
                    bench_log(&format!(
                        "IslandWindow BeforeRendering frame #{}",
                        frames.load(Ordering::Acquire) + 1
                    ));
                }
            }
            slint::RenderingState::AfterRendering => {
                let n = frames.fetch_add(1, Ordering::AcqRel) + 1;
                if n <= 3 {
                    bench_log(&format!("IslandWindow AfterRendering frame #{}", n));
                }
            }
            _ => {}
        });
    }
    bench_log(&format!(
        "IslandWindow::new()={:.1}ms",
        t_island_new.elapsed().as_secs_f64() * 1000.0
    ));

    // Intercept native OS file Drag & Drop directly on the island window!
    let tx_drop = tx.clone();
    island.window().on_winit_window_event(move |_w, ev| {
        match ev {
            winit::event::WindowEvent::HoveredFile(path) => {
                let s = path.to_string_lossy().to_string();
                let _ = tx_drop.send(AppMsg::FileHoverChanged(Some(s)));
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                let _ = tx_drop.send(AppMsg::FileHoverChanged(None));
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                let s = path.to_string_lossy().to_string();
                let _ = tx_drop.send(AppMsg::FileHoverChanged(None));
                let _ = tx_drop.send(AppMsg::FilesDropped(vec![s]));
            }
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });

    let hitbox = Arc::new(Mutex::new((390.0, 0.0, 300.0, 48.0)));
    let is_dragging = Arc::new(AtomicBool::new(false));
    let shared_flags = Arc::new(Mutex::new(make_bg_flags(&settings)));

    // 6. Start Win32 clipboard listener
    let clip_db = db.clone();
    let clip_flags = shared_flags.clone();
    let clip_tx = tx.clone();
    let clipboard_guard = ledge_win32::clipboard::start_listener(move |captured| {
        let (paused, max_hist, ignored) = match clip_flags.lock() {
            Ok(f) => (f.capture_paused, f.max_history, f.ignored_apps.clone()),
            Err(_) => return,
        };
        if paused {
            return;
        }
        let src_app = match &captured {
            CapturedClip::Text { source_app, .. } | CapturedClip::Image { source_app, .. } => {
                source_app.as_str()
            }
        };
        if ignored
            .iter()
            .any(|ig| !ig.is_empty() && src_app.eq_ignore_ascii_case(ig))
        {
            return;
        }
        let saved = match clip_db.lock() {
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
            let _ = clip_tx.send(AppMsg::ClipCaptured(item));
        }
    })
    .ok();

    // 7. Start local HTTP JSON capture proxy
    let proxy_guard = start_proxy_if_enabled(
        settings.http_proxy_enabled,
        settings.http_proxy_port,
        &data_dir,
        &capture_store,
        &tx,
    )
    .ok()
    .flatten();

    // 8. Register global hotkey + FIFO queue copy/paste hotkeys + system tray
    let mut hotkey = HotkeyController::new();
    let _ = hotkey.reregister(&settings.hotkey);
    let _ = hotkey.sync_queue_copy_hotkey(settings.queue_mode, &settings.queue_copy_hotkey);
    let _ = hotkey.sync_queue_hotkey(settings.queue_mode, &settings.queue_hotkey);
    let tray = TrayController::new();

    // 9. Hydrate initial module data + character showcase engine
    let t_hydrate = Instant::now();
    let custom_packs = scan_custom_packs(&data_dir);
    let mut chibi = ChibiEngine::new();
    chibi.sync_custom_packs(&custom_packs);
    chibi.sync_custom_single_media(settings.characters.custom_media_path.as_deref());
    let t_chibi = Instant::now();

    let (clips, stash_files, note, quick_cmds) = {
        let mut d = db.lock().unwrap();
        let _ = d.prune_to_capacity(settings.max_history);
        (
            d.list_clips("", "all", clip_list_limit(settings.max_history))
                .unwrap_or_default(),
            d.list_stash_files().unwrap_or_default(),
            d.get_primary_note().unwrap_or_else(|_| NoteItem {
                id: "default-scratchpad".into(),
                title: "随手便签".into(),
                content: String::new(),
                updated_at: chrono::Utc::now().timestamp_millis(),
            }),
            d.list_quick_commands().unwrap_or_default(),
        )
    };
    let t_db_load = Instant::now();

    let mut builtin_previews = HashMap::new();
    for p in BUILTIN_PRESETS {
        builtin_previews.insert(p.key, chibi.builtin_preview_from_cache(p.key));
    }
    bench_log(&format!(
        "hydrate: chibi={:.1}ms db_list({} clips)={:.1}ms previews={:.1}ms",
        t_chibi.duration_since(t_hydrate).as_secs_f64() * 1000.0,
        clips.len(),
        t_db_load.duration_since(t_chibi).as_secs_f64() * 1000.0,
        t_db_load.elapsed().as_secs_f64() * 1000.0,
    ));

    let now = Instant::now();
    let local_now = Local::now();
    let today_ymd = (local_now.year(), local_now.month(), local_now.day());
    let typing_monitor =
        TypingPulseMonitor::start(Arc::new(AtomicBool::new(settings.typing_rhythm_enabled)));
    let initial_dock_edge = settings.dock_edge;
    let core = Rc::new(RefCell::new(AppCore {
        data_dir,
        settings_store,
        settings,
        db,
        paste_tracker,
        capture_store,
        proxy_guard,
        _clipboard_guard: clipboard_guard,
        typing_monitor,
        hotkey,
        tray,
        island_hwnd: 0,
        win32_bg_started: false,
        last_hittest: true,
        hitbox,
        is_dragging,
        is_sticky_dragging: Arc::new(AtomicBool::new(false)),
        shared_flags,
        tx,
        rx,
        chibi,
        outer_fx: OuterFxEngine::new(),
        custom_packs,
        clips,
        selected_clip_id: String::new(),
        palette_active: false,
        palette_entries: Vec::new(),
        stash_files,
        note,
        note_dirty_since: None,
        pending_prune_at: None,
        quick_cmds,
        captures: Vec::new(),
        capture_host_filter: String::new(),
        active_capture_id: None,
        json_session: None,
        json_parse_gen: 0,
        json_search_gen: 0,
        json_expanded: HashSet::new(),
        json_children_cache: HashMap::new(),
        json_selected_path: String::new(),
        sys_stats: SysStats::default(),
        system_dark: ledge_win32::window::read_system_dark_mode(),
        last_theme_check: now,
        last_clock_tick: now - Duration::from_secs(60),
        last_proxy_poll: now - Duration::from_secs(60),
        last_frame_ts: now,
        rim_angle_deg: 0.0,
        wave_phase: 0.0,
        drawer: None,
        drawer_hovered: false,
        toast_until: None,
        settings_toast_until: None,
        chibi_bubble_until: None,
        combo_bump: 0.0,
        combo_test_started_at: None,
        combo_test_until: None,
        side_notice_morph: 0.0,
        effective_dock_edge: initial_dock_edge,
        matched_rule_label: String::new(),
        island_hidden: false,
        last_fg_app: None,
        last_fs_busy: false,
        pending_dock_switch: None,
        dock_transition: None,
        recent_messages: Vec::new(),
        unread_by_app: HashMap::new(),
        active_msg_notice: None,
        parked_messages: VecDeque::new(),
        msg_burst_tracker: HashMap::new(),
        msg_hover_since: None,
        msg_privacy_peeking: false,
        msg_demo_seq: 0,
        paste_queue: VecDeque::new(),
        suppress_clip_drawer_until: None,
        pomo: PomodoroState::default(),
        typing_rhythm: TypingRhythmState::new(today_ymd),
        sedentary: SedentaryState::new(),
        preview_action_target: String::new(),
        preview_action_id: "auto".into(),
        high_cpu_cooldown: None,
        last_late_night_hour: None,
        pat_raw_last_x: None,
        pat_anchor_x: None,
        pat_last_move_at: now - Duration::from_secs(5),
        pat_last_dir: 0,
        pat_reversals: 0,
        pat_window_start: now,
        pat_cooldown_until: None,
        pat_msg_idx: 0,
        guardian_clock: 0.0,
        next_buddy_chat_at: now + Duration::from_secs(16),
        buddy_chat_seed: 0,
        target_expanded: false,
        morph: 0.0,
        morph_from: 0.0,
        morph_elapsed: 1.0,
        panel_pinned: false,
        hover_in_since: None,
        hover_out_since: None,
        require_hover_exit: false,
        hover_cooldown_until: None,
        last_input_activity: now - Duration::from_secs(10),
        expanded_at: now - Duration::from_secs(10),
        expanded_seen_cursor_inside: false,
        expanded_had_foreground: false,
        keyboard_nav_until: None,
        prev_lbutton_down: false,
        modal_dialog_open: false,
        island_rendered_frames,
        settings_win: None,
        settings_visible: false,
        settings_prewarming: false,
        settings_prewarm_started_at: None,
        settings_rendered_frames: Arc::new(AtomicUsize::new(0)),
        settings_pending_center: false,
        settings_ever_shown: false,
        prewarming_flag,
        creating_sticky_flag,
        spare_sticky: None,
        spare_sticky_prewarming: false,
        spare_sticky_prewarm_stage: 0,
        spare_sticky_prewarm_started_at: None,
        spare_sticky_rendered_frames: Arc::new(AtomicUsize::new(0)),
        next_prewarm_at: None,
        stickies_restored: false,
        refill_spare_sticky_at: None,
        stickies: Vec::new(),
        builtin_previews,
    }));

    // Initial UI sync
    {
        let mut st = core.borrow_mut();
        apply_theme_and_settings_to_island(&mut st, &island);
        island.set_icon_feishu(st.chibi.app_icon_slint_image(ledge_core::MsgAppKind::Feishu));
        island.set_icon_wechat(st.chibi.app_icon_slint_image(ledge_core::MsgAppKind::WeChat));
        sync_queue_to_island(&st, &island);
        push_clips_to_island(&st, &island);
        push_stash_to_island(&st, &island);
        island.set_note_content(SharedString::from(st.note.content.as_str()));
        push_quick_cmds_to_island(&st, &island);
        update_clock_and_timestamp(&mut st, &island);
    }

    // Wire Island callbacks
    wire_island_callbacks(&island, &core);

    // 60fps main UI loop timer (handles animations, hitbox sync, tray/hotkey/background message drain)
    let timer = Timer::default();
    let island_weak = island.as_weak();
    let core_tick = core.clone();
    let mut frame_counter: u64 = 0;
    timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        run_frame_tick(&core_tick, &island_weak, &mut frame_counter);
    });

    let t_show = Instant::now();
    island.show()?;
    // Acquire real Win32 HWND immediately after show(), snap flush to y=0, and start Win32 monitor loop
    ensure_island_win32_ready(&mut core.borrow_mut(), &island);
    bench_log(&format!(
        "island.show() + win32 ready = {:.1}ms",
        t_show.elapsed().as_secs_f64() * 1000.0
    ));

    slint::run_event_loop_until_quit()?;
    Ok(())
}
