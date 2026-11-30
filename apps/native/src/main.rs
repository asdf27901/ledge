#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod annotator;
mod chibi_engine;
mod hotkey;
mod outer_fx;
mod tray;

use crate::annotator::{
    build_preview_pixmap, canvas_to_norm, export_annotated_png, render_preview_image, AnnotTool,
    Annotation,
};
use crate::chibi_engine::{
    hex_color, pixmap_to_slint_image, rgba_to_premul_pixmap, BuiltinKey, ChibiEngine, ChibiEvent,
    BUILTIN_PRESETS,
};
use tiny_skia::Pixmap;
use crate::hotkey::{format_hotkey_display, slint_key_to_combo, HotkeyController};
use crate::outer_fx::{palette_slint_colors, OuterFxEngine};
use crate::tray::{TrayAction, TrayController};

use chrono::{Datelike, Local, TimeZone, Timelike};
use directories::ProjectDirs;
use ledge_core::packs::{ensure_characters_dir, scan_custom_packs};
use ledge_core::proxy::{extract_host_display, CaptureStore, HttpCaptureProxy};
use ledge_core::{
    convert_timestamp, format_json, inspect_smart_clip, now_timestamp, AppSettings, AuraPalette,
    ClipItem, ClipKind, CustomCharacterPack, DesktopStickyRecord, JsonCaptureMeta,
    JsonChildrenPage, JsonSearchResult, JsonSession, JsonSummary, NoteItem, QuickCommand, RunMode,
    RunwayWidthMode, SettingsStore, ShowcaseMode, StashFile, ThemeMode,
};
use ledge_storage::LedgeDb;
use ledge_win32::clipboard::{CapturedClip, ClipboardListenerHandle};
use ledge_win32::input_rhythm::TypingPulseMonitor;
use ledge_win32::monitor::{SysMonitor, SysStats};
use ledge_win32::paste::PasteTracker;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::{winit, WinitWindowAccessor};
use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[cfg(windows)]
use winit::platform::windows::{WindowAttributesExtWindows, WindowExtWindows};

slint::include_modules!();

const CUSTOM_CHARACTER_DOCS: &str = include_str!("../../../docs/custom-characters.md");

#[derive(Clone)]
struct DrawerNotice {
    id: String,
    kind: String, // "http-json" | "clip-json" | "clip" | "stash" | "smart-ts" | "smart-jwt" | "smart-url" | "smart-b64" | "pomo"
    primary_value: String,
    secondary_value: String,
    detail_open: bool,
    duration_ms: f32,
    remain_ms: f32,
}

#[derive(Clone)]
struct QueueEntry {
    clip_id: String,
    title: String,
    is_image: bool,
}

struct PomodoroState {
    active: bool,
    running: bool,
    is_break: bool,
    preset_mins: i32,
    total_secs: f32,
    remain_secs: f32,
    rounds_done: i32,
    last_displayed_sec: i32,
}

impl Default for PomodoroState {
    fn default() -> Self {
        Self {
            active: false,
            running: false,
            is_break: false,
            preset_mins: 25,
            total_secs: 25.0 * 60.0,
            remain_secs: 25.0 * 60.0,
            rounds_done: 0,
            last_displayed_sec: 25 * 60,
        }
    }
}

struct StickyRuntime {
    record: DesktopStickyRecord,
    win: StickyNoteWindow,
    hwnd: isize,
    expanded_h: i32,
    toast_until: Option<Instant>,
    guardian_happy_until: Option<Instant>,
    guardian_buddy_until: Option<Instant>,
    guardian_buddy_flip: Option<bool>,
    guardian_last_flip: bool,
    bounds_applied: bool,
    pending_live_drag: bool,
    base_rgba: Option<(Vec<u8>, u32, u32)>,
    preview_base: Option<Pixmap>,
    preview_work: Option<Pixmap>,
    annotations: Vec<Annotation>,
    annot_draft: Option<Annotation>,
    annot_mode: bool,
    annot_tool: AnnotTool,
    annot_color: u8,
    annot_next_step: u32,
    annot_last_render: Instant,
}

enum AppMsg {
    ClipCaptured(ClipItem),
    JsonCaptured(JsonCaptureMeta),
    SysStats(SysStats),
    DragFinished(f32),
    StickyBoundsUpdated {
        id: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    TearOffDragResult {
        clip_id: String,
        cursor: Option<(i32, i32, bool)>,
    },
    StickyActionToast {
        id: String,
        msg: String,
    },
    StickyImageLoaded {
        id: String,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    IslandToast(String),
    QueueEnqueued(ClipItem),
    QueuePasted(String),
    FileHoverChanged(Option<String>),
    FilesDropped(Vec<String>),
    JsonParsed {
        gen: u64,
        capture_id: Option<String>,
        result: Result<(JsonSession, JsonSummary), String>,
    },
    JsonSearchDone {
        gen: u64,
        result: JsonSearchResult,
    },
}

struct TypingRhythmState {
    recent_pulses: VecDeque<Instant>,
    combo_count: u32,
    next_milestone: u32,
    last_pulse_at: Option<Instant>,
    smooth_intensity: f32,
    today_keystrokes: u64,
    today_ymd: (i32, u32, u32),
}

impl TypingRhythmState {
    fn new(now_ymd: (i32, u32, u32)) -> Self {
        Self {
            recent_pulses: VecDeque::with_capacity(64),
            combo_count: 0,
            next_milestone: 30,
            last_pulse_at: None,
            smooth_intensity: 0.0,
            today_keystrokes: 0,
            today_ymd: now_ymd,
        }
    }

    fn update(
        &mut self,
        pulses: u32,
        now: Instant,
        dt: f32,
        enabled: bool,
        now_ymd: (i32, u32, u32),
    ) -> Option<u32> {
        if self.today_ymd != now_ymd {
            self.today_ymd = now_ymd;
            self.today_keystrokes = 0;
        }
        if !enabled {
            self.recent_pulses.clear();
            self.combo_count = 0;
            self.next_milestone = 30;
            self.smooth_intensity = 0.0;
            return None;
        }
        let capped = pulses.min(4);
        if capped > 0 {
            if let Some(prev) = self.last_pulse_at {
                if now.duration_since(prev) > Duration::from_millis(2400) {
                    self.combo_count = 0;
                    self.next_milestone = 30;
                }
            }
            for _ in 0..capped {
                self.recent_pulses.push_back(now);
            }
            self.combo_count = self.combo_count.saturating_add(capped);
            self.today_keystrokes = self.today_keystrokes.saturating_add(capped as u64);
            self.last_pulse_at = Some(now);
        }
        while let Some(&front) = self.recent_pulses.front() {
            if now.duration_since(front) > Duration::from_secs(3) {
                self.recent_pulses.pop_front();
            } else {
                break;
            }
        }
        if let Some(prev) = self.last_pulse_at {
            if now.duration_since(prev) > Duration::from_millis(2400) {
                self.combo_count = 0;
                self.next_milestone = 30;
            }
        }
        let kps = self.recent_pulses.len() as f32 / 3.0;
        let target = ((kps - 1.5) / 5.5).clamp(0.0, 1.0);
        let rate = if target > self.smooth_intensity { 4.2 } else { 1.15 };
        self.smooth_intensity += (target - self.smooth_intensity) * (dt * rate).clamp(0.0, 1.0);

        if self.combo_count >= self.next_milestone && kps >= 3.0 {
            let hit = self.next_milestone;
            self.next_milestone = match hit {
                30 => 60,
                60 => 100,
                _ => hit + 50,
            };
            return Some(hit);
        }
        None
    }

    fn current_kps(&self) -> f32 {
        self.recent_pulses.len() as f32 / 3.0
    }
}

struct SedentaryState {
    active_work_secs: f32,
    snooze_until: Option<Instant>,
    reminder_active: bool,
    msg_idx: usize,
}

impl SedentaryState {
    fn new() -> Self {
        Self {
            active_work_secs: 0.0,
            snooze_until: None,
            reminder_active: false,
            msg_idx: 0,
        }
    }

    fn tick_1s(
        &mut self,
        now: Instant,
        idle_ms: u64,
        enabled: bool,
        interval_mins: u16,
        idle_reset_mins: u8,
        dnd_blocked: bool,
    ) -> bool {
        let reset_ms = (idle_reset_mins.clamp(1, 15) as u64) * 60_000;
        if idle_ms >= reset_ms {
            self.active_work_secs = 0.0;
            self.snooze_until = None;
            self.reminder_active = false;
            return false;
        }
        if idle_ms < 60_000 {
            self.active_work_secs += 1.0;
        }
        if !enabled || self.reminder_active || dnd_blocked {
            return false;
        }
        if let Some(until) = self.snooze_until {
            if now < until {
                return false;
            }
            self.snooze_until = None;
        }
        let target_secs = (interval_mins.clamp(15, 180) as f32) * 60.0;
        if self.active_work_secs >= target_secs {
            self.reminder_active = true;
            return true;
        }
        false
    }
}

struct AppCore {
    data_dir: PathBuf,
    settings_store: SettingsStore,
    settings: AppSettings,
    db: Arc<Mutex<LedgeDb>>,
    paste_tracker: Arc<PasteTracker>,
    capture_store: Arc<Mutex<CaptureStore>>,
    proxy_guard: Option<HttpCaptureProxy>,
    _clipboard_guard: Option<ClipboardListenerHandle>,
    typing_monitor: TypingPulseMonitor,
    hotkey: HotkeyController,
    tray: TrayController,

    // Shared with Win32 background thread
    island_hwnd: isize,
    win32_bg_started: bool,
    last_hittest: bool,
    hitbox: Arc<Mutex<(f64, f64, f64, f64)>>,
    is_dragging: Arc<AtomicBool>,
    is_sticky_dragging: Arc<AtomicBool>,
    shared_flags: Arc<Mutex<BgFlags>>,
    tx: Sender<AppMsg>,
    rx: Receiver<AppMsg>,

    // Runtime UI state
    chibi: ChibiEngine,
    outer_fx: OuterFxEngine,
    custom_packs: Vec<CustomCharacterPack>,
    clips: Vec<ClipItem>,
    selected_clip_id: String,
    stash_files: Vec<StashFile>,
    note: NoteItem,
    note_dirty_since: Option<Instant>,
    pending_prune_at: Option<Instant>,
    quick_cmds: Vec<QuickCommand>,
    captures: Vec<JsonCaptureMeta>,
    capture_host_filter: String,
    active_capture_id: Option<String>,

    // Large-JSON explorer state
    json_session: Option<JsonSession>,
    json_parse_gen: u64,
    json_search_gen: u64,
    json_expanded: HashSet<String>,
    json_children_cache: HashMap<String, JsonChildrenPage>,
    json_selected_path: String,

    // Live visuals & notifications
    sys_stats: SysStats,
    system_dark: bool,
    last_theme_check: Instant,
    last_clock_tick: Instant,
    last_proxy_poll: Instant,
    last_frame_ts: Instant,
    rim_angle_deg: f32,
    wave_phase: f32,
    drawer: Option<DrawerNotice>,
    drawer_hovered: bool,
    toast_until: Option<Instant>,
    settings_toast_until: Option<Instant>,
    chibi_bubble_until: Option<Instant>,
    combo_flame_until: Option<Instant>,
    combo_flame_tier: u8,

    // FIFO Paste Queue, Pomodoro, Typing Rhythm, Sedentary Care, Chibi Reactions & Head-Pat
    paste_queue: VecDeque<QueueEntry>,
    suppress_clip_drawer_until: Option<Instant>,
    pomo: PomodoroState,
    typing_rhythm: TypingRhythmState,
    sedentary: SedentaryState,
    preview_action_target: String,
    preview_action_id: String,
    high_cpu_cooldown: Option<Instant>,
    last_late_night_hour: Option<u32>,
    pat_raw_last_x: Option<i32>,
    pat_anchor_x: Option<i32>,
    pat_last_move_at: Instant,
    pat_last_dir: i8,
    pat_reversals: u8,
    pat_window_start: Instant,
    pat_cooldown_until: Option<Instant>,
    pat_msg_idx: usize,
    guardian_clock: f32,
    next_buddy_chat_at: Instant,
    buddy_chat_seed: usize,

    // Fluid Dynamic Island morph + hover expand / auto-collapse state machine
    target_expanded: bool,
    morph: f32,
    morph_from: f32,
    morph_elapsed: f32,
    panel_pinned: bool,
    hover_in_since: Option<Instant>,
    hover_out_since: Option<Instant>,
    require_hover_exit: bool,
    hover_cooldown_until: Option<Instant>,
    last_input_activity: Instant,
    expanded_at: Instant,
    expanded_seen_cursor_inside: bool,
    expanded_had_foreground: bool,
    keyboard_nav_until: Option<Instant>,
    prev_lbutton_down: bool,
    modal_dialog_open: bool,

    // Secondary Settings window & pre-warmed spare sticky pool (zero-flash offscreen shared-DX12 pre-warm!)
    island_rendered_frames: Arc<AtomicUsize>,
    settings_win: Option<SettingsWindow>,
    settings_visible: bool,
    settings_prewarming: bool,
    settings_prewarm_started_at: Option<Instant>,
    settings_rendered_frames: Arc<AtomicUsize>,
    settings_pending_center: bool,
    settings_ever_shown: bool,
    prewarming_flag: Arc<AtomicBool>,
    creating_sticky_flag: Arc<AtomicBool>,
    spare_sticky: Option<StickyNoteWindow>,
    spare_sticky_prewarming: bool,
    spare_sticky_prewarm_stage: u8, // 0=idle, 1=text frame, 2=image frame
    spare_sticky_prewarm_started_at: Option<Instant>,
    spare_sticky_rendered_frames: Arc<AtomicUsize>,
    next_prewarm_at: Option<Instant>,
    stickies_restored: bool,
    refill_spare_sticky_at: Option<Instant>,
    stickies: Vec<StickyRuntime>,
    builtin_previews: HashMap<BuiltinKey, Image>,
}

#[derive(Clone)]
struct BgFlags {
    hide_on_fullscreen: bool,
    need_cpu: bool,
    need_ram: bool,
    need_net: bool,
    capture_paused: bool,
    max_history: usize,
    ignored_apps: Vec<String>,
}

fn resolve_data_dir() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("dev", "Ledge", "Ledge") {
        return proj.data_local_dir().to_path_buf();
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Ledge")
}

fn format_compact_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn format_net_speed(bps: u64) -> String {
    if bps < 1024 {
        "0K".into()
    } else if bps < 1024 * 1024 {
        format!("{}K", (bps as f64 / 1024.0).round() as u64)
    } else {
        format!("{:.1}M", bps as f64 / (1024.0 * 1024.0))
    }
}

fn format_age(ms: i64) -> String {
    let now = chrono::Utc::now().timestamp_millis();
    let diff = ((now - ms) / 1000).max(0);
    if diff < 60 {
        "刚刚".into()
    } else if diff < 3600 {
        format!("{} 分钟前", diff / 60)
    } else if diff < 86400 {
        format!("{} 小时前", diff / 3600)
    } else {
        format!("{} 天前", diff / 86400)
    }
}

fn kind_label(kind: ClipKind) -> &'static str {
    match kind {
        ClipKind::Text => "文本",
        ClipKind::Json => "JSON",
        ClipKind::Url => "链接",
        ClipKind::Command => "命令",
        ClipKind::Code => "代码",
        ClipKind::Image => "图片",
    }
}

static BENCH_STATE: OnceLock<Option<(Instant, PathBuf)>> = OnceLock::new();

fn bench_log(msg: &str) {
    let state = BENCH_STATE.get_or_init(|| {
        if std::env::var_os("LEDGE_BENCH").is_some() {
            let p = resolve_data_dir().join("bench.log");
            let _ = std::fs::write(&p, "");
            Some((Instant::now(), p))
        } else {
            None
        }
    });
    if let Some((start, path)) = state {
        use std::io::Write;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "[+{:8.2} ms] {}", ms, msg);
        }
    }
}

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

fn make_tiny_dummy_image() -> Image {
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(2, 2);
    for px in buf.make_mut_slice() {
        *px = slint::Rgba8Pixel::new(16, 185, 129, 4);
    }
    Image::from_rgba8_premultiplied(buf)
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
        combo_flame_until: None,
        combo_flame_tier: 0,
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
        frame_counter = frame_counter.wrapping_add(1);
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
        let mut pending_tearoffs: Vec<(String, Option<(i32, i32, bool)>)> = Vec::new();
        for msg in incoming {
            if let AppMsg::TearOffDragResult { clip_id, cursor } = msg {
                pending_tearoffs.push((clip_id, cursor));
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
                update_pill_widgets(&st, &island);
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
        if let Some(until) = st.combo_flame_until {
            if now >= until || !st.settings.typing_rhythm_enabled || !st.settings.typing_combo_bubble {
                st.combo_flame_until = None;
                st.combo_flame_tier = 0;
                island.set_combo_flame_tier(0);
                island.set_combo_bubble_text("".into());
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
                    st.outer_fx.trigger_event_burst(540.0, 28.0, "#10b981", 22);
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
                    st.outer_fx.trigger_event_burst(540.0, 28.0, "#0ea5e9", 18);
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

        // 5b. Non-blocking typing rhythm combo linkage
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
        if st.settings.typing_rhythm_enabled
            && st.settings.typing_combo_bubble
            && !st.target_expanded
            && key_pulses > 0
            && cur_combo >= 15
        {
            let (tier, msg) = if cur_combo >= 100 {
                (3u8, format!("苍炎爆燃 · {} 连击！", cur_combo))
            } else if cur_combo >= 30 {
                (2u8, format!("烈焰全开 · {} 连击！", cur_combo))
            } else {
                (1u8, format!("手感火热 · {} 连击", cur_combo))
            };
            show_combo_flame_bubble(&mut st, &island, msg, tier, 1900);
        }
        if let Some(milestone) = hit_milestone {
            st.chibi.trigger_event(ChibiEvent::TypingBurst);
            let burst_hex = if milestone >= 100 { "#38bdf8" } else { "#f97316" };
            st.outer_fx.trigger_event_burst(540.0, 26.0, burst_hex, 18);
            if st.settings.typing_combo_bubble && !st.target_expanded {
                let (tier, msg) = if milestone >= 100 {
                    (3u8, format!("苍炎爆燃 · {} 连击！", milestone))
                } else if milestone >= 60 {
                    (2u8, format!("烈焰全开 · {} 连击！", milestone))
                } else {
                    (2u8, format!("手感火热 · {} 连击！", milestone))
                };
                show_combo_flame_bubble(&mut st, &island, msg, tier, 2100);
            }
        }

        // 6. Tick notification drawer countdown (pauses while cursor is on collapsed island or expanded banner!)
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
                st.drawer = None;
                st.drawer_hovered = false;
                island.set_drawer_visible(false);
                if kind == "hydrate" {
                    st.sedentary.reminder_active = false;
                    st.sedentary.snooze_until = Some(now + Duration::from_secs(600));
                }
            }
        }

        // 7. Periodic 1s clock + live timestamp + sedentary drink-water reminder + late-night care
        if now.duration_since(st.last_clock_tick) >= Duration::from_secs(1) {
            st.last_clock_tick = now;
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
                        let cw = island.get_collapsed_pref_w() as f64;
                        let vis_w = if cw > 40.0 && cw < 880.0 { cw } else { 320.0 };
                        ledge_win32::window::position_at_top_edge(
                            st.island_hwnd,
                            st.settings.top_offset_pct,
                            false,
                            Some(vis_w),
                        );
                    }
                } else {
                    island.set_expanded(true);
                }
            } else {
                st.morph = next_m;
                island.set_morph_progress(st.morph);
            }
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

        // Top-island chibi gaze tracking (follows nearby cursor & attentively watches dragged files/clips!)
        if !show_expanded_visual && st.island_hwnd != 0 {
            let chibi_w = island.get_chibi_w() as f64;
            let hx_now = island.get_hitbox_x() as f64;
            let hw_now = island.get_hitbox_w() as f64;
            if chibi_w > 10.0 {
                let attentive = !island.get_drop_hover_hint().is_empty()
                    || st.is_sticky_dragging.load(Ordering::Relaxed);
                let max_y = if attentive { 440.0 } else { 220.0 };
                let pad_x = if attentive { 260.0 } else { 160.0 };
                if let Some((lx, ly)) = ledge_win32::window::cursor_local_logical(st.island_hwnd) {
                    if ly >= -10.0
                        && ly <= max_y
                        && lx >= hx_now - pad_x
                        && lx <= hx_now + hw_now + pad_x
                    {
                        let runway_x0 = hx_now + 16.0;
                        st.chibi
                            .set_gaze_target(Some(((lx - runway_x0) as f32, ly as f32, attentive)));
                    } else {
                        st.chibi.set_gaze_target(None);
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
            let (img, w, h) = st
                .chibi
                .step_and_render(dt, &settings_clone, cpu_pct, is_dark, false);
            island.set_chibi_img(img);
            island.set_chibi_w(w);
            island.set_chibi_h(h);
            if st.combo_flame_tier > 0 {
                let fw = island.get_collapsed_pref_w().clamp(180.0, 520.0);
                let f_tier = st.combo_flame_tier;
                let fimg = st.chibi.render_combo_flame_strip(
                    fw,
                    28.0,
                    f_tier,
                    smooth_typing.max(0.68),
                );
                island.set_combo_flame_img(fimg);
            }
        } else {
            let (img, w, h) = st
                .chibi
                .step_and_render(dt, &settings_clone, cpu_pct, is_dark, true);
            island.set_chibi_compact_img(img);
            island.set_chibi_compact_w(w);
            island.set_chibi_compact_h(h);
        }

        // Live preview inside Settings window ONLY when Settings is actually visible on Showcase section!
        let settings_on_showcase = st.settings_visible
            && st
                .settings_win
                .as_ref()
                .map(|sw| sw.get_section() == 1)
                .unwrap_or(false);
        if settings_on_showcase {
            let preview_img = if !show_expanded_visual {
                (island.get_chibi_img(), island.get_chibi_w(), island.get_chibi_h())
            } else {
                st.chibi
                    .step_and_render(0.0, &settings_clone, 15.0, is_dark, false)
            };
            let demo_flame = if st.preview_action_id == "typing_burst" {
                let (tier, demo_n) = st.chibi.demo_combo_tier();
                let txt = match tier {
                    3 => format!("苍炎爆燃 · {} 连击！", demo_n),
                    2 => format!("烈焰全开 · {} 连击！", demo_n),
                    _ => format!("手感火热 · {} 连击", demo_n),
                };
                let fimg = st.chibi.render_combo_flame_strip(360.0, 28.0, tier, 0.95);
                Some((tier, txt, fimg))
            } else {
                None
            };
            if let Some(sw) = &st.settings_win {
                sw.set_preview_stage_img(preview_img.0);
                sw.set_preview_stage_w(preview_img.1);
                sw.set_preview_stage_h(preview_img.2);
                if let Some((tier, txt, fimg)) = demo_flame {
                    sw.set_preview_combo_flame_tier(tier as i32);
                    sw.set_preview_combo_text(txt.into());
                    sw.set_preview_combo_flame_img(fimg);
                } else if sw.get_preview_combo_flame_tier() != 0 {
                    sw.set_preview_combo_flame_tier(0);
                    sw.set_preview_combo_text("".into());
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
        if animating_morph || frame_counter % 2 == 0 {
            let fx_dt = if animating_morph { dt } else { dt * 2.0 };
            let fx_img = st.outer_fx.step_and_render(
                fx_dt,
                1080.0,
                670.0,
                hx as f32,
                hw as f32,
                hh as f32,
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
                if !st.target_expanded && st.morph <= 0.05 {
                    if !in_rect {
                        st.require_hover_exit = false;
                        st.hover_in_since = None;
                        st.pat_raw_last_x = None;
                        st.pat_anchor_x = None;
                        st.pat_last_dir = 0;
                        st.pat_reversals = 0;
                    } else {
                        // Detect gentle left-right head-pat gesture over the chibi runway
                        let chibi_w = island.get_chibi_w() as f64;
                        let mut in_chibi = false;
                        let mut petting_active = false;
                        if chibi_w > 12.0 && !dragging && !sticky_dragging && !lbtn_down {
                            in_chibi = ledge_win32::window::cursor_in_logical_rect(
                                st.island_hwnd,
                                hx,
                                hy,
                                chibi_w + 30.0,
                                (island.get_pill_row_height() as f64) + 8.0,
                            );
                            if in_chibi {
                                if let Some((cx, _)) = ledge_win32::window::get_cursor_pos() {
                                    // Any active horizontal glide over chibi suppresses hover-to-expand immediately!
                                    if let Some(raw_prev) = st.pat_raw_last_x {
                                        if (cx - raw_prev).abs() >= 2 {
                                            st.pat_last_move_at = now;
                                            st.pat_raw_last_x = Some(cx);
                                        }
                                    } else {
                                        st.pat_raw_last_x = Some(cx);
                                        st.pat_last_move_at = now;
                                    }

                                    if let Some(anchor) = st.pat_anchor_x {
                                        let dx = cx - anchor;
                                        if dx.abs() >= 5 {
                                            let dir = if dx > 0 { 1i8 } else { -1i8 };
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
                                                    st.outer_fx.trigger_event_burst(
                                                        (hx + chibi_w * 0.5 + 14.0) as f32,
                                                        22.0,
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
                                            st.pat_anchor_x = Some(cx);
                                        }
                                    } else {
                                        st.pat_anchor_x = Some(cx);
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
                        ry,
                        rw + 28.0,
                        rh + 16.0,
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
        for (clip_id, cursor) in pending_tearoffs {
            handle_tearoff_drag_result(&core_tick, &island_weak, &clip_id, cursor);
        }
        if should_prewarm_settings {
            prewarm_settings_offscreen(&core_tick, &island_weak);
        } else if should_refill_spare {
            prewarm_spare_sticky(&core_tick);
        }
        if run_restore_stickies {
            restore_persisted_stickies(&core_tick, &island_weak);
        }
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

fn ensure_island_win32_ready(st: &mut AppCore, island: &IslandWindow) {
    if st.island_hwnd == 0 {
        #[cfg(windows)]
        {
            let _ = island.window().with_winit_window(|w| w.set_skip_taskbar(true));
        }
        if let Some(hwnd) = extract_hwnd(&island.window()) {
            st.island_hwnd = hwnd;
            ledge_win32::window::set_dwm_transitions_disabled(hwnd, true);
            let vis_w = {
                let hw = island.get_hitbox_w() as f64;
                if hw > 40.0 { hw } else { 320.0 }
            };
            ledge_win32::window::apply_island_styles(hwnd, false, true);
            ledge_win32::window::position_at_top_edge(
                hwnd,
                st.settings.top_offset_pct,
                false,
                Some(vis_w),
            );
        }
    }

    if st.island_hwnd != 0 && !st.win32_bg_started {
        st.win32_bg_started = true;
        let hwnd = st.island_hwnd;
        let bg_tracker = st.paste_tracker.clone();
        let bg_flags = st.shared_flags.clone();
        let bg_tx = st.tx.clone();
        let _ = std::thread::Builder::new()
            .name("ledge-native-win32-loop".into())
            .spawn(move || {
                let mut hidden_for_fs = false;
                let mut fs_streak: u8 = 0;
                let mut monitor = SysMonitor::new();
                let mut tick = 0u64;

                loop {
                    tick = tick.wrapping_add(1);

                    if tick == 1 || tick % 8 == 0 {
                        bg_tracker.observe();
                    }

                    if tick % 30 == 0 {
                        let hide_fs = bg_flags
                            .lock()
                            .map(|f| f.hide_on_fullscreen)
                            .unwrap_or(true);
                        if hide_fs {
                            let fs = ledge_win32::window::is_fullscreen_busy();
                            if fs {
                                fs_streak = fs_streak.saturating_add(1);
                                // Require 2 consecutive detections (~1.9s) so brief screenshot / overlay
                                // transitions never flicker-hide the top island.
                                if fs_streak >= 2 && !hidden_for_fs {
                                    hidden_for_fs = true;
                                    ledge_win32::window::set_window_visible(hwnd, false);
                                }
                            } else {
                                fs_streak = 0;
                                if hidden_for_fs {
                                    hidden_for_fs = false;
                                    ledge_win32::window::set_window_visible(hwnd, true);
                                }
                            }
                        } else {
                            fs_streak = 0;
                            if hidden_for_fs {
                                hidden_for_fs = false;
                                ledge_win32::window::set_window_visible(hwnd, true);
                            }
                        }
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

                    std::thread::sleep(Duration::from_millis(32));
                }
            });
    }
}

fn extract_hwnd(window: &slint::Window) -> Option<isize> {
    window
        .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        })
        .flatten()
}

fn make_bg_flags(s: &AppSettings) -> BgFlags {
    BgFlags {
        hide_on_fullscreen: s.hide_on_fullscreen,
        need_cpu: (s.cpu_reactive_speed && s.fx.run_anim) || s.pill_widgets.cpu,
        need_ram: s.pill_widgets.ram,
        need_net: s.pill_widgets.net,
        capture_paused: s.capture_paused,
        max_history: s.max_history,
        ignored_apps: s.ignored_apps.clone(),
    }
}

fn resolved_is_dark(s: &AppSettings, sys_dark: bool) -> bool {
    match s.theme_mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => sys_dark,
    }
}

fn apply_theme_only(st: &AppCore, island: &IslandWindow) {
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

fn apply_theme_and_settings_to_island(st: &mut AppCore, island: &IslandWindow) {
    apply_theme_only(st, island);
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

fn update_pill_widgets(st: &AppCore, island: &IslandWindow) {
    let pw = &st.settings.pill_widgets;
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
    let net = if pw.net {
        format!("↓{}", format_net_speed(st.sys_stats.down_bps))
    } else {
        String::new()
    };
    let cap_cnt = if pw.captures { st.captures.len() as i32 } else { 0 };
    let file_cnt = if pw.files { st.stash_files.len() as i32 } else { 0 };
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
    island.set_captures_badge_count(cap_cnt);
    island.set_files_badge_count(file_cnt);
    island.set_latest_clip_badge(latest_clip.clone().into());
    island.set_note_banner_text(note_line.clone().into());

    let clock_nonempty = !island.get_clock_text().is_empty();
    let has_widget = st.settings.fx.audio_wave
        || !cpu.is_empty()
        || !ram.is_empty()
        || !net.is_empty()
        || cap_cnt > 0
        || file_cnt > 0
        || !latest_clip.is_empty()
        || !note_line.is_empty()
        || clock_nonempty;
    island.set_show_fallback_brand(!has_widget && st.chibi.active_count(&st.settings) == 0);
}

fn update_clock_and_timestamp(st: &mut AppCore, island: &IslandWindow) {
    let now = Local::now();
    let pw = &st.settings.pill_widgets;
    let mut parts = Vec::new();
    if pw.date {
        let wd = match now.weekday() {
            chrono::Weekday::Mon => "周一",
            chrono::Weekday::Tue => "周二",
            chrono::Weekday::Wed => "周三",
            chrono::Weekday::Thu => "周四",
            chrono::Weekday::Fri => "周五",
            chrono::Weekday::Sat => "周六",
            chrono::Weekday::Sun => "周日",
        };
        parts.push(format!("{}/{} {}", now.month(), now.day(), wd));
    }
    if pw.clock {
        if pw.seconds {
            parts.push(format!("{:02}:{:02}:{:02}", now.hour(), now.minute(), now.second()));
        } else {
            parts.push(format!("{:02}:{:02}", now.hour(), now.minute()));
        }
    }
    island.set_clock_text(parts.join(" ").into());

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
    update_pill_widgets(st, island);
}

fn notify_island(st: &mut AppCore, island: &IslandWindow, msg: impl Into<String>) {
    island.set_toast_msg(msg.into().into());
    st.toast_until = Some(Instant::now() + Duration::from_millis(2400));
}

fn notify_settings(st: &mut AppCore, msg: impl Into<String>) {
    let m: SharedString = msg.into().into();
    if let Some(sw) = &st.settings_win {
        sw.set_toast_msg(m);
    }
    st.settings_toast_until = Some(Instant::now() + Duration::from_millis(3200));
}

fn show_chibi_bubble(st: &mut AppCore, island: &IslandWindow, msg: impl Into<String>, dur_ms: u64) {
    island.set_chibi_bubble(msg.into().into());
    st.chibi_bubble_until = Some(Instant::now() + Duration::from_millis(dur_ms));
}

fn show_combo_flame_bubble(
    st: &mut AppCore,
    island: &IslandWindow,
    msg: impl Into<String>,
    tier: u8,
    dur_ms: u64,
) {
    st.combo_flame_tier = tier;
    island.set_combo_flame_tier(tier as i32);
    island.set_combo_bubble_text(msg.into().into());
    st.combo_flame_until = Some(Instant::now() + Duration::from_millis(dur_ms));
}

fn format_pomo_time(secs: f32) -> String {
    let total = secs.ceil().max(0.0) as i32;
    let m = total / 60;
    let s = total % 60;
    format!("{:02}:{:02}", m, s)
}

fn sync_pomo_to_island(st: &AppCore, island: &IslandWindow) {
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

fn sync_queue_to_island(st: &AppCore, island: &IslandWindow) {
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

fn copy_and_enqueue_selection(st: &mut AppCore, island: &IslandWindow) {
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
                let _ = tx.send(AppMsg::QueuePasted("未能读取剪贴板内容".into()));
            }
            Ok(false) => {
                let _ = tx.send(AppMsg::QueuePasted("请先选中内容再入队".into()));
            }
            Err(e) => {
                let _ = tx.send(AppMsg::QueuePasted(e.to_string()));
            }
        });
}

fn paste_queue_next(st: &mut AppCore, island: &IslandWindow) {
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

fn is_json_file_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".json") || lower.ends_with(".jsonl") || lower.ends_with(".ndjson")
}

fn open_json_file_path(st: &mut AppCore, island: &IslandWindow, path: &str) {
    let p = PathBuf::from(path);
    let name = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "JSON 文件".into());

    island.set_active_tab(2);
    island.set_active_tool(0);
    set_island_expanded(st, island, true, false);
    st.chibi.trigger_event(ChibiEvent::BigJson);
    st.outer_fx.trigger_event_burst(540.0, 26.0, "#3b82f6", 16);

    st.json_parse_gen += 1;
    let gen = st.json_parse_gen;
    st.active_capture_id = None;
    st.json_session = None;
    st.json_expanded.clear();
    st.json_children_cache.clear();
    st.json_selected_path.clear();
    island.set_json_loading(true);
    island.set_json_error("".into());
    island.set_json_showing_search(false);
    island.set_json_search_query("".into());
    island.set_json_search_stats("".into());
    island.set_json_summary_line(format!("正在读取并解析 {} …", name).into());

    let tx = st.tx.clone();
    let _ = std::thread::Builder::new()
        .name("ledge-json-file".into())
        .spawn(move || {
            let res = std::fs::read_to_string(&p)
                .map_err(|e| format!("读取文件失败: {}", e))
                .and_then(|raw| JsonSession::parse(&raw, name));
            let _ = tx.send(AppMsg::JsonParsed {
                gen,
                capture_id: None,
                result: res,
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn show_drawer_full(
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
    island.set_drawer_kind(kind.into());
    island.set_drawer_label(label.into());
    island.set_drawer_action_label(action_label.into());
    island.set_drawer_secondary_label(secondary_label.into());
    island.set_drawer_detail_open(false);
    island.set_drawer_detail_text(detail_text.into());
    island.set_drawer_has_timer(dur_ms > 0.0);
    island.set_drawer_progress(1.0);
    island.set_drawer_visible(true);
}

fn show_drawer(st: &mut AppCore, island: &IslandWindow, kind: &str, id: String, label: String) {
    let action_label = match kind {
        "http-json" | "clip-json" => "检索",
        "stash" => "查看",
        _ => "",
    };
    show_drawer_full(st, island, kind, id, label, action_label, "", "", "", "");
}

fn set_island_expanded(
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

    if expanded {
        let now = Instant::now();
        if st.morph <= 0.05 {
            let cw = island.get_collapsed_pref_w().clamp(120.0, 880.0);
            let ch = island.get_collapsed_pref_h().clamp(38.0, 120.0);
            island.set_anim_base_w(cw);
            island.set_anim_base_h(ch);
        }
        st.expanded_at = now;
        st.expanded_seen_cursor_inside = false;
        st.expanded_had_foreground = false;
        island.set_expanded(true);
        // Preserve active notification drawer seamlessly into the expanded top banner!
        st.drawer_hovered = false;
        st.outer_fx.trigger_burst(540.0, 26.0, true);

        // Auto-select newest clip so ↑↓ / Enter work immediately upon expanding!
        if st.selected_clip_id.is_empty() {
            if let Some(first_id) = st.clips.first().map(|c| c.id.clone()) {
                select_clip_detail(st, island, &first_id);
            }
        }

        if st.island_hwnd != 0 {
            ledge_win32::window::set_window_visible(st.island_hwnd, true);
            ledge_win32::window::apply_island_styles(st.island_hwnd, true, false);
            ledge_win32::window::position_at_top_edge(
                st.island_hwnd,
                st.settings.top_offset_pct,
                follow_cursor_monitor,
                Some(960.0),
            );
            ledge_win32::window::focus_window(st.island_hwnd);
        }
        island.invoke_focus_panel();
    } else {
        let cw = island.get_collapsed_pref_w().clamp(120.0, 880.0);
        let ch = island.get_collapsed_pref_h().clamp(38.0, 120.0);
        island.set_anim_base_w(cw);
        island.set_anim_base_h(ch);
        st.panel_pinned = false;
        st.expanded_had_foreground = false;
        st.drawer_hovered = false;
        island.set_panel_pinned(false);
        st.require_hover_exit = true;
        st.hover_cooldown_until = Some(Instant::now() + Duration::from_millis(350));
        st.outer_fx.trigger_burst(540.0, 26.0, false);
    }
}

fn toggle_island_expand(st: &mut AppCore, island: &IslandWindow, follow_cursor: bool) {
    let next = !st.target_expanded;
    set_island_expanded(st, island, next, follow_cursor);
}

fn handle_app_msg(st: &mut AppCore, island: &IslandWindow, msg: AppMsg) {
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
            if item.kind == ClipKind::Json && len >= 2048 {
                st.chibi.trigger_event(ChibiEvent::BigJson);
                st.outer_fx.trigger_event_burst(540.0, 26.0, "#3b82f6", 16);
                if st.settings.notify.notify_clip_capture && !st.target_expanded {
                    let lbl = format!("{} · {}", format_compact_size(len), item.title);
                    show_drawer(st, island, "clip-json", item.id, lbl);
                }
            } else if st.settings.notify.notify_clip_capture && !st.target_expanded {
                let smart = if item.kind != ClipKind::Image {
                    item.text.as_deref().and_then(inspect_smart_clip)
                } else {
                    None
                };
                if let Some(ins) = smart {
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
                }
            }
        }
        AppMsg::JsonCaptured(meta) => {
            st.captures.retain(|c| c.id != meta.id);
            st.captures.insert(0, meta.clone());
            st.captures.truncate(12);
            push_captures_to_island(st, island);
            update_pill_widgets(st, island);
            st.chibi.trigger_event(ChibiEvent::BigJson);
            st.outer_fx.trigger_event_burst(540.0, 26.0, "#3b82f6", 16);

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
        AppMsg::DragFinished(pct) => {
            st.settings.top_offset_pct = pct;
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
                st.outer_fx.trigger_event_burst(540.0, 24.0, "#38bdf8", 10);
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
                st.outer_fx.trigger_event_burst(540.0, 24.0, "#10b981", 10);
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
    }
}

fn start_proxy_if_enabled(
    enabled: bool,
    port: u16,
    data_dir: &PathBuf,
    capture_store: &Arc<Mutex<CaptureStore>>,
    tx: &Sender<AppMsg>,
) -> Result<Option<HttpCaptureProxy>, String> {
    if !enabled {
        return Ok(None);
    }
    let store = capture_store.clone();
    let tx_cb = tx.clone();
    let log_path = Some(data_dir.join("proxy.log"));
    let proxy = HttpCaptureProxy::start(port, log_path, move |meta, raw_json| {
        if let Ok(mut s) = store.lock() {
            s.push(meta.clone(), raw_json);
        }
        let _ = tx_cb.send(AppMsg::JsonCaptured(meta));
    })?;
    Ok(Some(proxy))
}

/* ================= CLIPBOARD / STASH / JSON HELPERS ================= */

fn clip_list_limit(max_history: usize) -> usize {
    (max_history.clamp(30, 2000) + 50).min(240)
}

fn format_clip_storage_summary(unpinned: usize, pinned: usize) -> String {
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

fn sync_clip_counts(st: &AppCore, island: &IslandWindow) {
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

fn refresh_clips(st: &mut AppCore, island: &IslandWindow) {
    let q = island.get_clip_query().to_string();
    let limit = clip_list_limit(st.settings.max_history);
    if let Ok(d) = st.db.lock() {
        st.clips = d.list_clips(&q, "all", limit).unwrap_or_default();
    }
    push_clips_to_island(st, island);
    update_pill_widgets(st, island);
}

fn push_clips_to_island(st: &AppCore, island: &IslandWindow) {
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

const MAX_DISPLAY_CHARS: usize = 12_000;

fn cap_display_text(text: &str, full_len: usize) -> String {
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

fn select_clip_detail(st: &mut AppCore, island: &IslandWindow, id: &str) {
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
    island.set_selected_clip_is_json(c.kind == ClipKind::Json);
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

fn push_stash_to_island(st: &AppCore, island: &IslandWindow) {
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

fn capture_host_display(meta: &JsonCaptureMeta) -> String {
    if !meta.host.trim().is_empty() {
        meta.host.trim().to_string()
    } else {
        extract_host_display(&meta.url)
    }
}

fn format_capture_hms(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--:--".to_string())
}

fn host_color_bucket(host: &str) -> i32 {
    let mut hash: u32 = 2166136261;
    for b in host.to_ascii_lowercase().bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    (hash % 5) as i32
}

fn is_ip_or_local_host(host: &str) -> bool {
    let low = host.to_ascii_lowercase();
    low.starts_with("localhost")
        || host
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
}

fn strip_port_from_host(host: &str) -> (&str, Option<&str>) {
    if let Some((d, p)) = host.rsplit_once(':') {
        if p.parse::<u16>().is_ok() {
            return (d, Some(p));
        }
    }
    (host, None)
}

/// Extracts concise, high-signal environment/diff short tags & semantic color tones
/// for a set of unique hosts (e.g. `api-tools.svc-demo.testing.example.com` -> `testing`).
fn compute_host_tag_map(unique_hosts: &[String]) -> HashMap<String, (String, i32)> {
    const ENV_WORDS: &[&str] = &[
        "test",
        "testing",
        "dev",
        "develop",
        "stg",
        "stage",
        "staging",
        "pre",
        "uat",
        "prod",
        "production",
        "gray",
        "canary",
        "beta",
        "alpha",
        "qa",
        "sandbox",
    ];

    let domain_parts: Vec<(&String, &str, Vec<&str>, Option<&str>)> = unique_hosts
        .iter()
        .map(|h| {
            let (dom, port) = strip_port_from_host(h);
            (h, dom, dom.split('.').collect::<Vec<_>>(), port)
        })
        .collect();

    // Only keep `:port` on domain short-tags if two distinct hosts share the same domain with different ports
    let mut domain_counts: HashMap<String, usize> = HashMap::new();
    for (_, dom, _, _) in &domain_parts {
        *domain_counts.entry(dom.to_ascii_lowercase()).or_insert(0) += 1;
    }

    let mut raw_tags: Vec<(String, String, i32)> = Vec::with_capacity(unique_hosts.len());
    for (host, dom, parts, port) in &domain_parts {
        if host.is_empty() {
            raw_tags.push(((*host).clone(), "直推".into(), 0));
            continue;
        }
        if is_ip_or_local_host(host) {
            raw_tags.push(((*host).clone(), (*host).clone(), 2));
            continue;
        }
        let env_seg = parts.iter().copied().find(|seg| {
            let low = seg.to_ascii_lowercase();
            ENV_WORDS.contains(&low.as_str())
                || low
                    .split(['-', '_'])
                    .any(|tok| ENV_WORDS.contains(&tok))
        });
        let diff_seg = parts.iter().enumerate().find_map(|(idx, seg)| {
            let differs = domain_parts.iter().any(|(oh, _, op, _)| {
                *oh != *host
                    && !is_ip_or_local_host(oh)
                    && op.get(idx).map(|os| os != seg).unwrap_or(false)
            });
            if differs {
                Some(*seg)
            } else {
                None
            }
        });
        let mut label = env_seg
            .or(diff_seg)
            .or_else(|| parts.first().copied())
            .unwrap_or(host.as_str())
            .to_string();
        if domain_counts.get(&dom.to_ascii_lowercase()).copied().unwrap_or(0) > 1 {
            if let Some(p) = port {
                label = format!("{}:{}", label, p);
            }
        }
        let low = label.to_ascii_lowercase();
        let tone = if low.contains("prod") {
            1 // emerald: production
        } else if low.contains("test")
            || low.contains("dev")
            || low.contains("stg")
            || low.contains("stage")
            || low.contains("uat")
            || low.contains("pre")
            || low.contains("qa")
            || low.contains("canary")
            || low.contains("gray")
        {
            4 // rose: testing / non-prod
        } else {
            host_color_bucket(host)
        };
        raw_tags.push(((*host).clone(), label, tone));
    }

    // Disambiguate colliding short tags (e.g. two distinct services both in `testing`)
    let mut tag_counts: HashMap<String, usize> = HashMap::new();
    for (_, lbl, _) in &raw_tags {
        *tag_counts.entry(lbl.clone()).or_insert(0) += 1;
    }

    let mut out = HashMap::with_capacity(raw_tags.len());
    for (idx, (host, lbl, tone)) in raw_tags.into_iter().enumerate() {
        let final_lbl = if tag_counts.get(&lbl).copied().unwrap_or(0) > 1 {
            let (_, _, parts, _) = &domain_parts[idx];
            let first = parts.first().copied().unwrap_or("");
            if !first.is_empty() && !first.eq_ignore_ascii_case(&lbl) {
                format!("{}·{}", first, lbl)
            } else {
                lbl
            }
        } else {
            lbl
        };
        out.insert(host, (final_lbl, tone));
    }
    out
}

fn reset_json_inspector_view(st: &mut AppCore, island: &IslandWindow) {
    st.json_session = None;
    st.json_expanded.clear();
    st.json_children_cache.clear();
    st.json_selected_path.clear();
    island.set_json_has_doc(false);
    island.set_json_loading(false);
    island.set_json_error("".into());
    island.set_json_summary_tag("".into());
    island.set_json_summary_tone(0);
    island.set_json_summary_line("".into());
    island.set_json_summary_meta("".into());
    island.set_json_search_query("".into());
    island.set_json_showing_search(false);
    island.set_json_search_stats("".into());
    island.set_json_tree_rows(ModelRc::new(VecModel::<JsonTreeRow>::default()));
    island.set_json_search_hits(ModelRc::new(VecModel::<JsonSearchRow>::default()));
    island.set_json_sel_path("".into());
    island.set_json_sel_meta("".into());
    island.set_json_sel_preview("".into());
    island.set_json_sel_nested_json(false);
}

fn push_captures_to_island(st: &AppCore, island: &IslandWindow) {
    let mut host_order: Vec<String> = Vec::new();
    let mut host_counts: HashMap<String, usize> = HashMap::new();
    for c in &st.captures {
        let h = capture_host_display(c);
        if !host_counts.contains_key(&h) {
            host_order.push(h.clone());
        }
        *host_counts.entry(h).or_insert(0) += 1;
    }

    let tag_map = compute_host_tag_map(&host_order);
    let eff_filter = if !st.capture_host_filter.is_empty()
        && host_counts.contains_key(&st.capture_host_filter)
    {
        st.capture_host_filter.as_str()
    } else {
        ""
    };

    let filter_rows: Vec<CaptureHostFilter> = host_order
        .iter()
        .map(|h| {
            let (tag, tone) = tag_map
                .get(h)
                .cloned()
                .unwrap_or_else(|| (h.clone(), host_color_bucket(h)));
            CaptureHostFilter {
                host: h.clone().into(),
                short_tag: tag.into(),
                tone,
                count: host_counts.get(h).copied().unwrap_or(0) as i32,
                active: eff_filter == h.as_str(),
            }
        })
        .collect();

    let rows: Vec<CaptureRow> = st
        .captures
        .iter()
        .filter(|c| eff_filter.is_empty() || capture_host_display(c) == eff_filter)
        .map(|c| {
            let host = capture_host_display(c);
            let (tag, tone) = tag_map
                .get(&host)
                .cloned()
                .unwrap_or_else(|| (host.clone(), host_color_bucket(&host)));
            CaptureRow {
                id: c.id.clone().into(),
                host: host.into(),
                host_tag: tag.into(),
                host_tone: tone,
                method: c.method.clone().into(),
                status: c.status as i32,
                short_path: c.short_path.clone().into(),
                size_label: format_compact_size(c.size_bytes).into(),
                captured_time: format_capture_hms(c.captured_at).into(),
                url: c.url.clone().into(),
                active: st.active_capture_id.as_deref() == Some(c.id.as_str()),
            }
        })
        .collect();

    island.set_captures_total_count(st.captures.len() as i32);
    island.set_capture_host_filter(eff_filter.into());
    island.set_capture_host_filters(ModelRc::new(VecModel::from(filter_rows)));
    island.set_captures(ModelRc::new(VecModel::from(rows)));
}

fn push_quick_cmds_to_island(st: &AppCore, island: &IslandWindow) {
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

fn spawn_json_parse(
    st: &mut AppCore,
    island: &IslandWindow,
    raw: String,
    source_label: String,
    capture_id: Option<String>,
) {
    st.json_parse_gen += 1;
    let gen = st.json_parse_gen;
    island.set_json_loading(true);
    island.set_json_error("".into());
    let tx = st.tx.clone();
    std::thread::spawn(move || {
        let res = JsonSession::parse(&raw, source_label);
        let _ = tx.send(AppMsg::JsonParsed {
            gen,
            capture_id,
            result: res,
        });
    });
}

fn rebuild_json_tree_model(st: &AppCore, island: &IslandWindow) {
    let Some(sess) = &st.json_session else {
        island.set_json_tree_rows(ModelRc::new(VecModel::from(Vec::<JsonTreeRow>::new())));
        return;
    };
    let summary = sess.summary();
    let mut rows = Vec::new();
    let root_expanded = st.json_expanded.contains("$");
    rows.push(JsonTreeRow {
        path: "$".into(),
        key: "$".into(),
        value_type: summary.root_type.clone().into(),
        preview: format!("{} · {} 项", summary.root_type, summary.root_child_count).into(),
        depth: 0,
        expandable: summary.root_child_count > 0,
        expanded: root_expanded,
        is_load_more: false,
        load_more_parent: "".into(),
        load_more_offset: 0,
        selected: st.json_selected_path == "$",
    });
    if root_expanded {
        flatten_json_children(st, "$", 1, &mut rows);
    }
    island.set_json_tree_rows(ModelRc::new(VecModel::from(rows)));
}

fn flatten_json_children(
    st: &AppCore,
    parent: &str,
    depth: i32,
    out: &mut Vec<JsonTreeRow>,
) {
    let Some(page) = st.json_children_cache.get(parent) else {
        return;
    };
    for item in &page.items {
        let is_exp = st.json_expanded.contains(&item.path);
        out.push(JsonTreeRow {
            path: item.path.clone().into(),
            key: item.key.clone().into(),
            value_type: item.value_type.clone().into(),
            preview: item.preview.clone().into(),
            depth,
            expandable: item.expandable,
            expanded: is_exp,
            is_load_more: false,
            load_more_parent: "".into(),
            load_more_offset: 0,
            selected: st.json_selected_path == item.path,
        });
        if is_exp {
            flatten_json_children(st, &item.path, depth + 1, out);
        }
    }
    if page.has_more {
        let remaining = page.total.saturating_sub(page.items.len());
        out.push(JsonTreeRow {
            path: format!("__more__{}", parent).into(),
            key: "".into(),
            value_type: "".into(),
            preview: format!("加载更多 · 剩余 {} 项", remaining).into(),
            depth,
            expandable: false,
            expanded: false,
            is_load_more: true,
            load_more_parent: parent.into(),
            load_more_offset: page.items.len() as i32,
            selected: false,
        });
    }
}

fn select_json_node(st: &mut AppCore, island: &IslandWindow, path: &str) {
    st.json_selected_path = path.to_string();
    if let Some(sess) = &st.json_session {
        if let Ok(prev) = sess.inspect_node(path) {
            island.set_json_sel_path(prev.path.into());
            island.set_json_sel_meta(
                format!(
                    "类型: {} · {} 项{}",
                    prev.value_type,
                    prev.child_count,
                    if prev.truncated { " · 预览已截断" } else { "" }
                )
                .into(),
            );
            island.set_json_sel_preview(prev.preview_text.into());
            island.set_json_sel_nested_json(prev.looks_like_nested_json);
        }
    }
    rebuild_json_tree_model(st, island);
}

/* ================= SETTINGS SAVE & SYNC ================= */

fn commit_settings(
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
    sync_queue_to_island(st, island);
    if st.settings_visible {
        sync_settings_to_window(st);
    }
    Ok(())
}

fn sync_settings_to_window(st: &AppCore) {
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
    sw.set_w_latest_clip(s.pill_widgets.latest_clip);
    sw.set_w_note_line(s.pill_widgets.note_line);
    if sw.get_w_custom_note().as_str() != s.pill_widgets.custom_note_text {
        sw.set_w_custom_note(s.pill_widgets.custom_note_text.clone().into());
    }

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

fn sync_proxy_status_to_settings(st: &AppCore) {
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

fn sync_health_and_rhythm_stats(st: &AppCore) {
    let Some(sw) = &st.settings_win else {
        return;
    };
    let kps = st.typing_rhythm.current_kps();
    let typing_text = if st.settings.typing_rhythm_enabled {
        format!(
            "仅统计敲击频次，绝不记录内容 · 今日已敲击 {} 次 · 当前 {:.1} 次/秒",
            st.typing_rhythm.today_keystrokes, kps
        )
    } else {
        "仅统计非阻塞敲击频次，绝不读取或记录任何按键内容".to_string()
    };
    sw.set_typing_stats_text(typing_text.into());

    let interval = st.settings.hydrate_interval_mins.clamp(15, 120) as u32;
    let active_mins = (st.sedentary.active_work_secs / 60.0).floor() as u32;
    let hydrate_text = if !st.settings.hydrate_reminder_enabled {
        "离开键鼠超时自动重置，全屏游戏与番茄钟专注期间自动免打扰".to_string()
    } else if let Some(until) = st.sedentary.snooze_until {
        let rem_m = until
            .saturating_duration_since(Instant::now())
            .as_secs()
            .div_ceil(60)
            .max(1);
        format!("已顺延提醒 · 约 {} 分钟后再次提醒喝水", rem_m)
    } else {
        let rem = interval.saturating_sub(active_mins);
        format!(
            "已连续专注 {} 分钟 · 距下次喝水提醒还有 {} 分钟",
            active_mins, rem
        )
    };
    sw.set_hydrate_status_text(hydrate_text.into());
}

fn trigger_hydrate_reminder(st: &mut AppCore, island: &IslandWindow, is_test: bool) {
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
    st.outer_fx.trigger_event_burst(540.0, 26.0, "#38bdf8", 18);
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

fn action_preview_required_char(action_id: &str) -> Option<&'static str> {
    if action_id.starts_with("sylphy_") {
        Some("sylphy")
    } else if action_id.starts_with("roxy_") {
        Some("roxy")
    } else if action_id.starts_with("rudeus_") {
        Some("rudeus")
    } else if action_id.starts_with("eris_") {
        Some("eris")
    } else {
        None
    }
}

fn action_preview_label(s: &AppSettings, target: &str, action_id: &str) -> String {
    let subject = match target {
        "sylphy" | "roxy" | "rudeus" | "eris" => guardian_display_name(s, target),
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
        "typing_burst" => format!("{} · 打字连击火焰", subject),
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
        _ => "自动巡演".into(),
    }
}

/* ================= DEDICATED NATIVE SETTINGS WINDOW ================= */

fn ensure_settings_window_created(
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
            w.set_preview_combo_flame_tier(0);
            w.set_preview_combo_text("".into());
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
    sync_settings_to_window(&st);
    bench_log(&format!(
        "SettingsWindow::new(prewarm={})={:.1}ms",
        for_offscreen_prewarm,
        t0.elapsed().as_secs_f64() * 1000.0
    ));
}

fn prewarm_settings_offscreen(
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

fn open_or_focus_settings(core: &Rc<RefCell<AppCore>>, island_weak: &slint::Weak<IslandWindow>) {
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
    sync_settings_to_window(&st);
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

fn wire_settings_callbacks(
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
            sync_settings_to_window(&st);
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
                    _ => {}
                }),
            );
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
            sync_settings_to_window(&st);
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
                "sylphy" | "roxy" | "rudeus" | "eris" => ch.to_string(),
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
                    _ => None,
                });
                if let Some(req) = req_char {
                    let enabled = st.settings.show_builtin_characters
                        && match req {
                            "sylphy" => st.settings.characters.sylphy,
                            "roxy" => st.settings.characters.roxy,
                            "rudeus" => st.settings.characters.rudeus,
                            "eris" => st.settings.characters.eris,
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
            if act_s == "typing_burst" {
                st.outer_fx.trigger_event_burst(540.0, 26.0, "#f59e0b", 16);
            } else if act_s == "hydrate" {
                st.outer_fx.trigger_event_burst(540.0, 26.0, "#38bdf8", 16);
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
            update_pill_widgets(&st, &island);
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
                "提醒效果预览 · 当前为手动关闭，点击右侧 × 关闭".to_string()
            } else {
                format!("提醒效果预览 · {} 秒后自动消失，悬停暂停倒计时", secs)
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
                            sync_settings_to_window(&st);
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
                            sync_settings_to_window(&st);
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
                            sync_settings_to_window(&st);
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
                            "已关闭剪贴板自动监听"
                        } else {
                            "已开启剪贴板自动监听"
                        };
                        notify_settings(&mut st, msg);
                    }
                    _ => {}
                },
                Err(e) => {
                    notify_settings(&mut st, e);
                    sync_settings_to_window(&st);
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
                sync_settings_to_window(&st);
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

/* ================= ISLAND CALLBACKS ================= */

fn wire_island_callbacks(island: &IslandWindow, core: &Rc<RefCell<AppCore>>) {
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
        island.on_start_drag(move |grab_x| {
            let st = c.borrow();
            if st.island_hwnd == 0
                || st.is_dragging.swap(true, Ordering::SeqCst)
            {
                return;
            }
            let hwnd = st.island_hwnd;
            let vis_w = st.hitbox.lock().map(|h| h.2).unwrap_or(320.0);
            let flag = st.is_dragging.clone();
            let tx = st.tx.clone();
            std::thread::spawn(move || {
                let res = ledge_win32::window::run_horizontal_drag(
                    hwnd,
                    vis_w,
                    Some(grab_x as f64),
                );
                flag.store(false, Ordering::SeqCst);
                if let Some(pct) = res {
                    let _ = tx.send(AppMsg::DragFinished(pct));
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
            st.drawer = None;
            st.drawer_hovered = false;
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
                isl.set_drawer_visible(false);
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
                    st.outer_fx.trigger_event_burst(540.0, 26.0, "#10b981", 14);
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
                _ => {}
            }
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_drawer_secondary_action(move || {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let kind_and_sec = st
                .drawer
                .as_ref()
                .map(|d| (d.kind.clone(), d.secondary_value.clone()));
            let Some((kind, sec_val)) = kind_and_sec else {
                return;
            };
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
            } else if kind == "smart-ts" {
                st.drawer = None;
                st.drawer_hovered = false;
                isl.set_drawer_visible(false);
                isl.set_drawer_detail_open(false);
                if !sec_val.is_empty() {
                    let _ = ledge_win32::clipboard::write_text_clipboard(&sec_val);
                    if !st.target_expanded {
                        st.require_hover_exit = true;
                        st.hover_in_since = None;
                        show_chibi_bubble(&mut st, &isl, "已复制 ISO 时间", 1600);
                    } else {
                        notify_island(&mut st, &isl, "已复制 ISO 时间");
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

    // Clipboard tab callbacks
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_search_changed(move |_| {
            if let Some(isl) = w.upgrade() {
                let mut st = c.borrow_mut();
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
                select_clip_detail(&mut c.borrow_mut(), &isl, id.as_str());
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
                    select_clip_detail(&mut st, &isl, id.as_str());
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
            if st.clips.is_empty() {
                return;
            }
            let cur_idx = st
                .clips
                .iter()
                .position(|x| x.id == st.selected_clip_id)
                .map(|i| i as i32)
                .unwrap_or(if delta > 0 { -1 } else { st.clips.len() as i32 });
            let len = st.clips.len() as i32;
            let next_idx = (cur_idx + delta).rem_euclid(len) as usize;
            let next_id = st.clips[next_idx].id.clone();
            let now = Instant::now();
            st.last_input_activity = now;
            st.keyboard_nav_until = Some(now + Duration::from_millis(280));
            select_clip_detail(&mut st, &isl, &next_id);

            let row_h = 40.0_f32;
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
        island.on_clip_paste_selected(move |_shift_plain| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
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
            let clip_id = id.to_string();
            notify_island(&mut st, &isl, "拖出面板即可贴到桌面");
            let _ = std::thread::Builder::new()
                .name("ledge-clip-tearoff".into())
                .spawn(move || {
                    let cursor = ledge_win32::window::track_drag_tearoff(hwnd, rx, ry, rw, rh);
                    let _ = tx.send(AppMsg::TearOffDragResult { clip_id, cursor });
                });
        });
    }
    {
        let c = core.clone();
        let w = iw.clone();
        island.on_clip_paste(move |id, copy_only| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            paste_clip_and_maybe_collapse(&mut st, &isl, id.as_str(), copy_only);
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
                    update_pill_widgets(&st, &isl);
                    notify_island(&mut st, &isl, format!("已暂存 {} 个文件", strs.len()));
                }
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
                Ok(n) => notify_island(&mut st, &isl, format!("已复制 {} 个文件到剪贴板", n)),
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
            update_pill_widgets(&st, &isl);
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
            update_pill_widgets(&st, &isl);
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
        island.on_copy_plain(move |txt| {
            let Some(isl) = w.upgrade() else { return };
            let mut st = c.borrow_mut();
            let _ = ledge_win32::clipboard::write_text_clipboard(txt.as_str());
            notify_island(&mut st, &isl, "已复制到剪贴板");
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
                    spawn_json_parse(&mut st, &isl, raw, "系统剪贴板".into(), None);
                }
                Ok(_) => isl.set_json_error("剪贴板为空".into()),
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
            update_pill_widgets(&st, &isl);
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
                update_pill_widgets(&st, &isl);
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
                update_pill_widgets(&st, &isl);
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
                    .unwrap_or_else(|_| "片段已复制到剪贴板".into())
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
        });
    }
}

fn open_capture_in_json_tool(st: &mut AppCore, island: &IslandWindow, capture_id: &str) {
    let found = st
        .capture_store
        .lock()
        .ok()
        .and_then(|s| s.get_raw(capture_id));
    island.set_active_tab(2);
    island.set_active_tool(0);
    set_island_expanded(st, island, true, false);
    if let Some((meta, raw)) = found {
        let host = capture_host_display(&meta);
        let hms = format_capture_hms(meta.captured_at);
        let lbl = if host.is_empty() {
            format!("{} {} · HTTP {} · {}", meta.method, meta.short_path, meta.status, hms)
        } else {
            format!(
                "{} {}{} · HTTP {} · {}",
                meta.method, host, meta.short_path, meta.status, hms
            )
        };
        spawn_json_parse(st, island, raw, lbl, Some(capture_id.to_string()));
    } else {
        island.set_json_error("该接口捕获记录已过期或不存在".into());
    }
}

fn open_clip_in_json_tool(st: &mut AppCore, island: &IslandWindow, clip_id: &str) {
    let full = st
        .db
        .lock()
        .ok()
        .and_then(|d| d.get_clip_full_text(clip_id).ok().flatten());
    island.set_active_tab(2);
    island.set_active_tool(0);
    set_island_expanded(st, island, true, false);
    if let Some(raw) = full {
        spawn_json_parse(st, island, raw, "剪贴板记录".into(), None);
    }
}

fn paste_clip_and_maybe_collapse(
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

fn paste_or_copy_clip(st: &AppCore, id: &str, copy_only: bool) -> String {
    paste_or_copy_clip_bg(&st.db, &st.paste_tracker, id, copy_only)
}

fn paste_or_copy_clip_bg(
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
        "已复制到剪贴板".into()
    } else {
        paste_tracker
            .paste_into_last_target()
            .unwrap_or_else(|_| "已复制到剪贴板".into())
    }
}

/* ================= FLOATING DESKTOP STICKY NOTES ================= */

fn stickies_file_path(data_dir: &PathBuf) -> PathBuf {
    data_dir.join("stickies.json")
}

fn save_stickies_to_disk(st: &AppCore) {
    let records: Vec<&DesktopStickyRecord> = st.stickies.iter().map(|s| &s.record).collect();
    if let Ok(json) = serde_json::to_string_pretty(&records) {
        let path = stickies_file_path(&st.data_dir);
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn load_stickies_from_disk(data_dir: &PathBuf) -> Vec<DesktopStickyRecord> {
    let path = stickies_file_path(data_dir);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<DesktopStickyRecord>>(&s).ok())
        .unwrap_or_default()
}

fn opacity_for_level(level: u8) -> f32 {
    match level % 3 {
        1 => 0.82,
        2 => 0.62,
        _ => 1.0,
    }
}

fn pick_guardian_key_for_index(s: &AppSettings, idx: usize) -> String {
    match s.sticky_guardian_char.as_str() {
        "sylphy" | "roxy" | "rudeus" | "eris" => return s.sticky_guardian_char.clone(),
        _ => {}
    }
    let mut keys: Vec<&'static str> = Vec::with_capacity(4);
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
    if keys.is_empty() {
        keys = vec!["sylphy", "roxy", "rudeus", "eris"];
    }
    keys[idx % keys.len()].to_string()
}

fn guardian_display_name(s: &AppSettings, key: &str) -> String {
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
            _ => "白发精灵法师".to_string(),
        })
}

fn sync_guardian_names_to_settings(sw: &SettingsWindow, s: &AppSettings) {
    sw.set_guardian_name_sylphy(guardian_display_name(s, "sylphy").into());
    sw.set_guardian_name_roxy(guardian_display_name(s, "roxy").into());
    sw.set_guardian_name_rudeus(guardian_display_name(s, "rudeus").into());
    sw.set_guardian_name_eris(guardian_display_name(s, "eris").into());
}

fn apply_sticky_guardian_setting(st: &mut AppCore, enabled: bool, force_pose: Option<u8>) {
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

fn load_clip_thumb_for_sticky(st: &AppCore, clip_id: &str) -> Option<(Image, Pixmap, Vec<u8>, u32, u32)> {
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

fn spawn_load_sticky_full_image(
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

fn restore_persisted_stickies(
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
        let cw = rec.width.clamp(min_w, max_w);
        let ch = rec.height.clamp(min_h, max_h);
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

fn handle_tearoff_drag_result(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    clip_id: &str,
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
    pin_clip_to_desktop_at(core, island_weak, clip_id, cx, cy, still_pressed);
}

fn pin_clip_to_desktop_at(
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
fn compute_sticky_logical_size(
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

fn prewarm_spare_sticky(core: &Rc<RefCell<AppCore>>) {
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

fn spawn_desktop_sticky(
    core: &Rc<RefCell<AppCore>>,
    island_weak: &slint::Weak<IslandWindow>,
    mut record: DesktopStickyRecord,
    img_opt: Option<(Image, Pixmap, Vec<u8>, u32, u32)>,
    persist_now: bool,
    live_drag: bool,
) {
    let t_spawn = Instant::now();
    let sticky_id = record.id.clone();
    let (reused_win, dark) = {
        let mut st = core.borrow_mut();
        let w = if !st.spare_sticky_prewarming {
            st.spare_sticky.take()
        } else {
            None
        };
        if w.is_none() {
            st.creating_sticky_flag.store(true, Ordering::Release);
        }
        (w, resolved_is_dark(&st.settings, st.system_dark))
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
mod rhythm_and_sedentary_tests {
    use super::*;

    #[test]
    fn typing_rhythm_triggers_combo_milestones_and_decays_on_idle() {
        let mut st = TypingRhythmState::new((2026, 11, 30));
        let t0 = Instant::now();
        let mut hit30 = false;
        let mut hit60 = false;
        // 65 fast pulses spaced 150ms apart (~6.6 kps)
        for i in 0..65u64 {
            let now = t0 + Duration::from_millis(i * 150);
            if let Some(m) = st.update(1, now, 0.15, true, (2026, 11, 30)) {
                if m == 30 {
                    hit30 = true;
                }
                if m == 60 {
                    hit60 = true;
                }
            }
        }
        assert!(hit30);
        assert!(hit60);
        assert_eq!(st.today_keystrokes, 65);
        assert!(st.smooth_intensity > 0.5);

        // Pausing > 3.5s clears combo and decays intensity smoothly
        let t_idle = t0 + Duration::from_millis(65 * 150 + 4000);
        assert_eq!(st.update(0, t_idle, 1.0, true, (2026, 11, 30)), None);
        assert_eq!(st.combo_count, 0);
        assert_eq!(st.next_milestone, 30);
    }

    #[test]
    fn sedentary_timer_triggers_at_interval_and_resets_after_idle_break() {
        let mut s = SedentaryState::new();
        let t0 = Instant::now();
        // 15-minute interval: 899 active seconds -> not yet
        for sec in 0..899u64 {
            assert!(!s.tick_1s(t0 + Duration::from_secs(sec), 500, true, 15, 3, false));
        }
        // 900th active second -> triggers reminder
        assert!(s.tick_1s(t0 + Duration::from_secs(899), 500, true, 15, 3, false));
        assert!(s.reminder_active);
        // Does not re-trigger while reminder is active
        assert!(!s.tick_1s(t0 + Duration::from_secs(900), 500, true, 15, 3, false));

        // Leaving desk for >= 3 minutes resets active_work_secs and reminder state
        assert!(!s.tick_1s(t0 + Duration::from_secs(1100), 185_000, true, 15, 3, false));
        assert_eq!(s.active_work_secs, 0.0);
        assert!(!s.reminder_active);
    }

    #[test]
    fn host_tag_extractor_distinguishes_long_common_prefix_domains() {
        let hosts = vec![
            "api-tools.svc-demo.testing.example.com:8000".to_string(),
            "api-tools.svc-demo.production.example.com:8000".to_string(),
            "127.0.0.1:8080".to_string(),
        ];
        let map = compute_host_tag_map(&hosts);
        assert_eq!(map["api-tools.svc-demo.testing.example.com:8000"], ("testing".into(), 4));
        assert_eq!(map["api-tools.svc-demo.production.example.com:8000"], ("production".into(), 1));
        assert_eq!(map["127.0.0.1:8080"], ("127.0.0.1:8080".into(), 2));

        // Same domain with different ports retains port to disambiguate
        let multi_port = vec![
            "api.testing.example.com:8000".to_string(),
            "api.testing.example.com:9000".to_string(),
        ];
        let map_p = compute_host_tag_map(&multi_port);
        assert_eq!(map_p["api.testing.example.com:8000"].0, "testing:8000");
        assert_eq!(map_p["api.testing.example.com:9000"].0, "testing:9000");

        // Disambiguates colliding env tags across two distinct services
        let colliding = vec![
            "svc-a.testing.example.com".to_string(),
            "svc-b.testing.example.com".to_string(),
        ];
        let map2 = compute_host_tag_map(&colliding);
        assert_eq!(map2["svc-a.testing.example.com"].0, "svc-a·testing");
        assert_eq!(map2["svc-b.testing.example.com"].0, "svc-b·testing");
    }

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
