use crate::annotator::{AnnotTool, Annotation};
use crate::chibi_engine::{BuiltinKey, ChibiEngine};
use crate::hotkey::HotkeyController;
use crate::outer_fx::OuterFxEngine;
use crate::tray::TrayController;
use crate::{SettingsWindow, StickyNoteWindow};

use directories::ProjectDirs;
use ledge_core::proxy::{CaptureStore, HttpCaptureProxy};
use ledge_core::{
    AppSettings, ClipItem, ClipKind, CustomCharacterPack, DesktopStickyRecord, DockEdge,
    IncomingMessage, JsonCaptureMeta, JsonChildrenPage, JsonSearchResult, JsonSession, JsonSummary,
    NoteItem, QuickCommand, SettingsStore, StashFile, ThemeMode, WatchedAppSource,
};
use ledge_storage::LedgeDb;
use ledge_win32::clipboard::ClipboardListenerHandle;
use ledge_win32::input_rhythm::TypingPulseMonitor;
use ledge_win32::monitor::SysStats;
use ledge_win32::paste::PasteTracker;
use ledge_win32::window::ForegroundAppState;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::WinitWindowAccessor;
use slint::Image;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

pub(crate) const CUSTOM_CHARACTER_DOCS: &str = include_str!("../../../docs/custom-characters.md");

#[derive(Clone)]
pub(crate) struct DrawerNotice {
    pub(crate) id: String,
    pub(crate) kind: String, // "http-json" | "clip-json" | "clip" | "stash" | "smart-ts" | "smart-jwt" | "smart-url" | "smart-b64" | "pomo"
    pub(crate) primary_value: String,
    pub(crate) secondary_value: String,
    pub(crate) detail_open: bool,
    pub(crate) duration_ms: f32,
    pub(crate) remain_ms: f32,
}

#[derive(Clone)]
pub(crate) struct QueueEntry {
    pub(crate) clip_id: String,
    pub(crate) title: String,
    pub(crate) is_image: bool,
}

pub(crate) struct PomodoroState {
    pub(crate) active: bool,
    pub(crate) running: bool,
    pub(crate) is_break: bool,
    pub(crate) preset_mins: i32,
    pub(crate) total_secs: f32,
    pub(crate) remain_secs: f32,
    pub(crate) rounds_done: i32,
    pub(crate) last_displayed_sec: i32,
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

pub(crate) struct StickyRuntime {
    pub(crate) record: DesktopStickyRecord,
    pub(crate) win: StickyNoteWindow,
    pub(crate) hwnd: isize,
    pub(crate) expanded_h: i32,
    pub(crate) toast_until: Option<Instant>,
    pub(crate) guardian_happy_until: Option<Instant>,
    pub(crate) guardian_buddy_until: Option<Instant>,
    pub(crate) guardian_buddy_flip: Option<bool>,
    pub(crate) guardian_last_flip: bool,
    pub(crate) bounds_applied: bool,
    pub(crate) pending_live_drag: bool,
    pub(crate) base_rgba: Option<(Vec<u8>, u32, u32)>,
    pub(crate) preview_base: Option<Pixmap>,
    pub(crate) preview_work: Option<Pixmap>,
    pub(crate) annotations: Vec<Annotation>,
    pub(crate) annot_draft: Option<Annotation>,
    pub(crate) annot_mode: bool,
    pub(crate) annot_tool: AnnotTool,
    pub(crate) annot_color: u8,
    pub(crate) annot_next_step: u32,
    pub(crate) annot_last_render: Instant,
}

#[derive(Debug, Clone)]
pub(crate) enum TearOffPayload {
    Clip(String),
    Message(String),
    Note(String),
}

pub(crate) enum AppMsg {
    ClipCaptured(ClipItem),
    JsonCaptured(JsonCaptureMeta),
    SysStats(SysStats),
    DragFinished(DockEdge, f32),
    StickyBoundsUpdated {
        id: String,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
    TearOffDragResult {
        payload: TearOffPayload,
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
    ForegroundObserved {
        app: Option<ForegroundAppState>,
        fs_busy: bool,
    },
    MessageReceived(IncomingMessage),
}

pub(crate) struct TypingRhythmState {
    pub(crate) recent_pulses: VecDeque<Instant>,
    pub(crate) combo_count: u32,
    pub(crate) next_milestone: u32,
    pub(crate) last_pulse_at: Option<Instant>,
    pub(crate) decay_frozen_until: Option<Instant>,
    pub(crate) smooth_intensity: f32,
    pub(crate) today_keystrokes: u64,
    pub(crate) today_ymd: (i32, u32, u32),
}

impl TypingRhythmState {
    pub(crate) fn new(now_ymd: (i32, u32, u32)) -> Self {
        Self {
            recent_pulses: VecDeque::with_capacity(64),
            combo_count: 0,
            next_milestone: 30,
            last_pulse_at: None,
            decay_frozen_until: None,
            smooth_intensity: 0.0,
            today_keystrokes: 0,
            today_ymd: now_ymd,
        }
    }

    pub(crate) fn freeze_decay(&mut self, now: Instant, dur: Duration) {
        if self.combo_count > 0 {
            self.decay_frozen_until = Some(now + dur);
            self.last_pulse_at = Some(now);
        }
    }

    pub(crate) fn update(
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
        let decay_frozen = self
            .decay_frozen_until
            .map(|u| now < u)
            .unwrap_or(false);
        if !decay_frozen {
            self.decay_frozen_until = None;
            if let Some(prev) = self.last_pulse_at {
                if now.duration_since(prev) > Duration::from_millis(2400) {
                    self.combo_count = 0;
                    self.next_milestone = 30;
                }
            }
        } else {
            self.last_pulse_at = Some(now);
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

    pub(crate) fn current_kps(&self) -> f32 {
        self.recent_pulses.len() as f32 / 3.0
    }

    /// Remaining normalized decay progress (0.0..=1.0) inside the 2.4s combo keepalive window.
    pub(crate) fn decay_progress(&self, now: Instant) -> f32 {
        if self.combo_count < 5 {
            return 0.0;
        }
        match self.last_pulse_at {
            Some(prev) => {
                let elapsed = now.duration_since(prev).as_secs_f32();
                (1.0 - elapsed / 2.4).clamp(0.0, 1.0)
            }
            None => 0.0,
        }
    }
}

pub(crate) struct SedentaryState {
    pub(crate) active_work_secs: f32,
    pub(crate) snooze_until: Option<Instant>,
    pub(crate) reminder_active: bool,
    pub(crate) msg_idx: usize,
}

impl SedentaryState {
    pub(crate) fn new() -> Self {
        Self {
            active_work_secs: 0.0,
            snooze_until: None,
            reminder_active: false,
            msg_idx: 0,
        }
    }

    pub(crate) fn tick_1s(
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DockTransitionStage {
    /// Cloaked & canvas hidden while Slint computes the new orientation's layout at the new HWND coords
    LayoutSettling,
    /// Cloaked & canvas visible while DX12 FlipSequential swapchain flushes 2 clean frames at final coords
    PresentingNewFrame,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DockTransitionState {
    pub(crate) stage: DockTransitionStage,
    pub(crate) marker_frame: usize,
    pub(crate) started_at: Instant,
}

pub(crate) struct AppCore {
    pub(crate) data_dir: PathBuf,
    pub(crate) settings_store: SettingsStore,
    pub(crate) settings: AppSettings,
    pub(crate) db: Arc<Mutex<LedgeDb>>,
    pub(crate) paste_tracker: Arc<PasteTracker>,
    pub(crate) capture_store: Arc<Mutex<CaptureStore>>,
    pub(crate) proxy_guard: Option<HttpCaptureProxy>,
    pub(crate) _clipboard_guard: Option<ClipboardListenerHandle>,
    pub(crate) typing_monitor: TypingPulseMonitor,
    pub(crate) hotkey: HotkeyController,
    pub(crate) tray: TrayController,

    // Shared with Win32 background thread
    pub(crate) island_hwnd: isize,
    pub(crate) win32_bg_started: bool,
    pub(crate) last_hittest: bool,
    pub(crate) hitbox: Arc<Mutex<(f64, f64, f64, f64)>>,
    pub(crate) is_dragging: Arc<AtomicBool>,
    pub(crate) is_sticky_dragging: Arc<AtomicBool>,
    pub(crate) shared_flags: Arc<Mutex<BgFlags>>,
    pub(crate) tx: Sender<AppMsg>,
    pub(crate) rx: Receiver<AppMsg>,

    // Runtime UI state
    pub(crate) chibi: ChibiEngine,
    pub(crate) outer_fx: OuterFxEngine,
    pub(crate) custom_packs: Vec<CustomCharacterPack>,
    pub(crate) clips: Vec<ClipItem>,
    pub(crate) selected_clip_id: String,
    pub(crate) palette_active: bool,
    pub(crate) palette_entries: Vec<crate::command_palette::PaletteEntry>,
    pub(crate) stash_files: Vec<StashFile>,
    pub(crate) note: NoteItem,
    pub(crate) note_dirty_since: Option<Instant>,
    pub(crate) pending_prune_at: Option<Instant>,
    pub(crate) quick_cmds: Vec<QuickCommand>,
    pub(crate) captures: Vec<JsonCaptureMeta>,
    pub(crate) capture_host_filter: String,
    pub(crate) active_capture_id: Option<String>,

    // Large-JSON explorer state
    pub(crate) json_session: Option<JsonSession>,
    pub(crate) json_parse_gen: u64,
    pub(crate) json_search_gen: u64,
    pub(crate) json_expanded: HashSet<String>,
    pub(crate) json_children_cache: HashMap<String, JsonChildrenPage>,
    pub(crate) json_selected_path: String,

    // Live visuals & notifications
    pub(crate) sys_stats: SysStats,
    pub(crate) system_dark: bool,
    pub(crate) last_theme_check: Instant,
    pub(crate) last_clock_tick: Instant,
    pub(crate) last_proxy_poll: Instant,
    pub(crate) last_frame_ts: Instant,
    pub(crate) rim_angle_deg: f32,
    pub(crate) wave_phase: f32,
    pub(crate) drawer: Option<DrawerNotice>,
    pub(crate) drawer_hovered: bool,
    pub(crate) toast_until: Option<Instant>,
    pub(crate) settings_toast_until: Option<Instant>,
    pub(crate) chibi_bubble_until: Option<Instant>,
    pub(crate) combo_bump: f32,
    pub(crate) combo_test_started_at: Option<Instant>,
    pub(crate) combo_test_until: Option<Instant>,
    pub(crate) side_notice_morph: f32,

    // Per-app dynamic dock edge & unified visibility state (never overwrites user's default settings.dock_edge!)
    pub(crate) effective_dock_edge: DockEdge,
    pub(crate) matched_rule_label: String,
    pub(crate) island_hidden: bool,
    pub(crate) last_fg_app: Option<ForegroundAppState>,
    pub(crate) last_fs_busy: bool,
    pub(crate) pending_dock_switch: Option<(DockEdge, bool, String, Instant)>,
    pub(crate) dock_transition: Option<DockTransitionState>,

    // Messaging notifications, Flow-Shield park queue, spam burst folding & anti-peep state
    pub(crate) recent_messages: Vec<IncomingMessage>,
    pub(crate) unread_by_app: HashMap<String, usize>,
    pub(crate) active_msg_notice: Option<IncomingMessage>,
    pub(crate) parked_messages: VecDeque<IncomingMessage>,
    pub(crate) msg_burst_tracker: HashMap<String, (u32, Instant)>,
    pub(crate) msg_hover_since: Option<Instant>,
    pub(crate) msg_privacy_peeking: bool,
    pub(crate) msg_demo_seq: usize,

    // FIFO Paste Queue, Pomodoro, Typing Rhythm, Sedentary Care, Chibi Reactions & Head-Pat
    pub(crate) paste_queue: VecDeque<QueueEntry>,
    pub(crate) suppress_clip_drawer_until: Option<Instant>,
    pub(crate) pomo: PomodoroState,
    pub(crate) typing_rhythm: TypingRhythmState,
    pub(crate) sedentary: SedentaryState,
    pub(crate) preview_action_target: String,
    pub(crate) preview_action_id: String,
    pub(crate) high_cpu_cooldown: Option<Instant>,
    pub(crate) last_late_night_hour: Option<u32>,
    pub(crate) pat_raw_last_x: Option<i32>,
    pub(crate) pat_anchor_x: Option<i32>,
    pub(crate) pat_last_move_at: Instant,
    pub(crate) pat_last_dir: i8,
    pub(crate) pat_reversals: u8,
    pub(crate) pat_window_start: Instant,
    pub(crate) pat_cooldown_until: Option<Instant>,
    pub(crate) pat_msg_idx: usize,
    pub(crate) guardian_clock: f32,
    pub(crate) next_buddy_chat_at: Instant,
    pub(crate) buddy_chat_seed: usize,

    // Fluid Dynamic Island morph + hover expand / auto-collapse state machine
    pub(crate) target_expanded: bool,
    pub(crate) morph: f32,
    pub(crate) morph_from: f32,
    pub(crate) morph_elapsed: f32,
    pub(crate) panel_pinned: bool,
    pub(crate) hover_in_since: Option<Instant>,
    pub(crate) hover_out_since: Option<Instant>,
    pub(crate) require_hover_exit: bool,
    pub(crate) hover_cooldown_until: Option<Instant>,
    pub(crate) last_input_activity: Instant,
    pub(crate) expanded_at: Instant,
    pub(crate) expanded_seen_cursor_inside: bool,
    pub(crate) expanded_had_foreground: bool,
    pub(crate) keyboard_nav_until: Option<Instant>,
    pub(crate) prev_lbutton_down: bool,
    pub(crate) modal_dialog_open: bool,

    // Secondary Settings window & pre-warmed spare sticky pool (zero-flash offscreen shared-DX12 pre-warm!)
    pub(crate) island_rendered_frames: Arc<AtomicUsize>,
    pub(crate) settings_win: Option<SettingsWindow>,
    pub(crate) settings_visible: bool,
    pub(crate) settings_prewarming: bool,
    pub(crate) settings_prewarm_started_at: Option<Instant>,
    pub(crate) settings_rendered_frames: Arc<AtomicUsize>,
    pub(crate) settings_pending_center: bool,
    pub(crate) settings_ever_shown: bool,
    pub(crate) prewarming_flag: Arc<AtomicBool>,
    pub(crate) creating_sticky_flag: Arc<AtomicBool>,
    pub(crate) spare_sticky: Option<StickyNoteWindow>,
    pub(crate) spare_sticky_prewarming: bool,
    pub(crate) spare_sticky_prewarm_stage: u8, // 0=idle, 1=text frame, 2=image frame
    pub(crate) spare_sticky_prewarm_started_at: Option<Instant>,
    pub(crate) spare_sticky_rendered_frames: Arc<AtomicUsize>,
    pub(crate) next_prewarm_at: Option<Instant>,
    pub(crate) stickies_restored: bool,
    pub(crate) refill_spare_sticky_at: Option<Instant>,
    pub(crate) stickies: Vec<StickyRuntime>,
    pub(crate) builtin_previews: HashMap<BuiltinKey, Image>,
}

#[derive(Clone)]
pub(crate) struct BgFlags {
    pub(crate) hide_on_fullscreen: bool,
    pub(crate) need_cpu: bool,
    pub(crate) need_ram: bool,
    pub(crate) need_net: bool,
    pub(crate) capture_paused: bool,
    pub(crate) max_history: usize,
    pub(crate) ignored_apps: Vec<String>,
    pub(crate) msg_enabled: bool,
    pub(crate) msg_other: bool,
    pub(crate) msg_sources: Vec<WatchedAppSource>,
}

pub(crate) fn resolve_data_dir() -> PathBuf {
    if let Some(proj) = ProjectDirs::from("dev", "Ledge", "Ledge") {
        return proj.data_local_dir().to_path_buf();
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Ledge")
}

pub(crate) fn format_compact_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub(crate) fn format_net_speed(bps: u64) -> String {
    if bps == 0 {
        "0K".into()
    } else if bps < 1024 {
        format!("{}B", bps)
    } else if bps < 10 * 1024 {
        format!("{:.1}K", bps as f64 / 1024.0)
    } else if bps < 1024 * 1024 {
        format!("{}K", (bps as f64 / 1024.0).round() as u64)
    } else {
        format!("{:.1}M", bps as f64 / (1024.0 * 1024.0))
    }
}

pub(crate) fn format_age(ms: i64) -> String {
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

pub(crate) fn kind_label(kind: ClipKind) -> &'static str {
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

pub(crate) fn bench_log(msg: &str) {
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


pub(crate) fn make_tiny_dummy_image() -> Image {
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(2, 2);
    for px in buf.make_mut_slice() {
        *px = slint::Rgba8Pixel::new(16, 185, 129, 4);
    }
    Image::from_rgba8_premultiplied(buf)
}


pub(crate) fn extract_hwnd(window: &slint::Window) -> Option<isize> {
    window
        .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        })
        .flatten()
}

pub(crate) fn make_bg_flags(s: &AppSettings) -> BgFlags {
    BgFlags {
        hide_on_fullscreen: s.hide_on_fullscreen,
        need_cpu: (s.cpu_reactive_speed && s.fx.run_anim) || s.pill_widgets.cpu,
        need_ram: s.pill_widgets.ram,
        need_net: s.pill_widgets.net,
        capture_paused: s.capture_paused,
        max_history: s.max_history,
        ignored_apps: s.ignored_apps.clone(),
        msg_enabled: s.messaging.enabled,
        msg_other: s.messaging.watch_other_apps,
        msg_sources: s.messaging.resolved_sources(),
    }
}

pub(crate) fn resolved_is_dark(s: &AppSettings, sys_dark: bool) -> bool {
    match s.theme_mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => sys_dark,
    }
}


pub(crate) fn format_pomo_time(secs: f32) -> String {
    let total = secs.ceil().max(0.0) as i32;
    let m = total / 60;
    let s = total % 60;
    format!("{:02}:{:02}", m, s)
}


#[cfg(test)]
mod tests {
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
    fn typing_rhythm_freeze_decay_preserves_combo_during_message_animation() {
        let mut st = TypingRhythmState::new((2026, 12, 1));
        let t0 = Instant::now();
        for i in 0..20u64 {
            st.update(1, t0 + Duration::from_millis(i * 120), 0.12, true, (2026, 12, 1));
        }
        assert_eq!(st.combo_count, 20);

        // Freeze decay for 3.2s when a message arrives
        let t_msg = t0 + Duration::from_millis(20 * 120);
        st.freeze_decay(t_msg, Duration::from_millis(3200));

        // 2.6s idle during freeze -> combo is still preserved at 20 and decay bar stays full!
        let t_mid = t_msg + Duration::from_millis(2600);
        st.update(0, t_mid, 0.1, true, (2026, 12, 1));
        assert_eq!(st.combo_count, 20);
        assert!(st.decay_progress(t_mid) > 0.9);

        // Well after freeze ends + 3.8s idle -> combo clears normally
        let t_after = t_msg + Duration::from_millis(3200 + 3800);
        st.update(0, t_after, 0.1, true, (2026, 12, 1));
        assert_eq!(st.combo_count, 0);
    }

}
