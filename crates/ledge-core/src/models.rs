use serde::{Deserialize, Serialize};

pub const MAX_TEXT_LENGTH: usize = 20_000_000;
pub const MAX_IMAGE_BYTES: usize = 24 * 1024 * 1024;
pub const MAX_IMAGE_PIXELS: u64 = 24_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipKind {
    Text,
    Json,
    Url,
    Command,
    Code,
    Image,
}

impl ClipKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
            Self::Url => "url",
            Self::Command => "command",
            Self::Code => "code",
            Self::Image => "image",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "json" => Self::Json,
            "url" => Self::Url,
            "command" => Self::Command,
            "code" => Self::Code,
            "image" => Self::Image,
            _ => Self::Text,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipItem {
    pub id: String,
    pub kind: ClipKind,
    pub title: String,
    pub text: Option<String>,
    #[serde(default)]
    pub text_len: usize,
    pub preview: String,
    pub hash: String,
    pub source_app: String,
    pub copied_at: i64,
    pub pinned_at: Option<i64>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_data_url: Option<String>,
}

impl ClipItem {
    pub fn is_pinned(&self) -> bool {
        self.pinned_at.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StashFile {
    pub id: String,
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub added_at: i64,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteItem {
    pub id: String,
    pub title: String,
    pub content: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickCommand {
    pub id: String,
    pub name: String,
    pub description: String,
    pub command: String,
    /// "open" | "shell" | "snippet"
    pub kind: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuraPalette {
    Tri,
    Roxy,
    Sylphy,
    Eris,
    Silver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    Treadmill,
    Patrol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShowcaseMode {
    /// Characters autonomously mix running, sprinting, hopping, casting, waving, spinning, and resting.
    Random,
    /// Classic continuous synchronized running squad.
    Run,
    /// Gentle breathing / swaying showcase idle poses.
    Idle,
}

impl Default for ShowcaseMode {
    fn default() -> Self {
        Self::Random
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpriteStateSlice {
    pub row: u32,
    pub frames: u32,
    #[serde(default)]
    pub fps: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCharacterPack {
    pub id: String,
    pub name: String,
    /// "puppet" | "spritesheet" | "animated"
    pub kind: String,
    /// "mage" | "sword" | "general"
    #[serde(default = "default_archetype")]
    pub archetype: String,
    /// Optional character move-set style: "sylphy" | "roxy" | "rudeus" | "eris" | ""
    #[serde(default)]
    pub style: String,
    #[serde(default = "default_aura_hex")]
    pub aura_color: String,
    /// "wind" | "water" | "mana" | "slash" | "sparkle" | "none"
    #[serde(default = "default_sig_fx")]
    pub signature_fx: String,
    // Puppet fields
    pub upper_data_url: Option<String>,
    pub full_data_url: Option<String>,
    #[serde(default = "default_hip_x")]
    pub hip_x: f64,
    #[serde(default = "default_hip_y")]
    pub hip_y: f64,
    #[serde(default = "default_leg_color")]
    pub leg_color: String,
    #[serde(default = "default_far_leg_color")]
    pub far_leg_color: String,
    #[serde(default = "default_boot_color")]
    pub boot_color: String,
    #[serde(default = "default_far_boot_color")]
    pub far_boot_color: String,
    // Spritesheet fields
    pub sheet_data_url: Option<String>,
    #[serde(default)]
    pub frame_width: u32,
    #[serde(default)]
    pub frame_height: u32,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default)]
    pub sprite_states: std::collections::HashMap<String, SpriteStateSlice>,
    // Animated GIF/WebP per-state data URLs ("default" | "run" | "idle" | "jump" | "cast")
    #[serde(default)]
    pub state_data_urls: std::collections::HashMap<String, String>,
    pub folder_path: String,
}

fn default_archetype() -> String {
    "general".to_string()
}
fn default_aura_hex() -> String {
    "#38bdf8".to_string()
}
fn default_sig_fx() -> String {
    "sparkle".to_string()
}
fn default_hip_x() -> f64 {
    0.54
}
fn default_hip_y() -> f64 {
    0.72
}
fn default_leg_color() -> String {
    "#fde2cc".to_string()
}
fn default_far_leg_color() -> String {
    "#e2bc9f".to_string()
}
fn default_boot_color() -> String {
    "#6b4228".to_string()
}
fn default_far_boot_color() -> String {
    "#4d2e1b".to_string()
}
fn default_fps() -> u32 {
    10
}
fn default_auto_collapse_delay_ms() -> u32 {
    400
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunwayWidthMode {
    Auto,
    Custom,
}

impl Default for RunwayWidthMode {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PillWidgets {
    #[serde(default = "default_true")]
    pub clock: bool,
    #[serde(default)]
    pub date: bool,
    #[serde(default)]
    pub seconds: bool,
    #[serde(default)]
    pub cpu: bool,
    #[serde(default)]
    pub ram: bool,
    #[serde(default)]
    pub net: bool,
    #[serde(default = "default_true")]
    pub captures: bool,
    #[serde(default = "default_true")]
    pub files: bool,
    #[serde(default)]
    pub latest_clip: bool,
    #[serde(default)]
    pub note_line: bool,
    #[serde(default)]
    pub custom_note_text: String,
}

impl Default for PillWidgets {
    fn default() -> Self {
        Self {
            clock: true,
            date: false,
            seconds: false,
            cpu: false,
            ram: false,
            net: false,
            captures: true,
            files: true,
            latest_clip: false,
            note_line: false,
            custom_note_text: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifySettings {
    #[serde(default = "default_true")]
    pub notify_json_capture: bool,
    #[serde(default = "default_true")]
    pub notify_clip_capture: bool,
    #[serde(default = "default_true")]
    pub notify_stash_drop: bool,
    /// Only show Scheme B drop-drawer for HTTP JSON >= this threshold (KB). 0 = all JSON.
    #[serde(default)]
    pub json_notify_min_kb: u32,
    /// Auto-dismiss seconds (0 = stay until manually dismissed)
    #[serde(default = "default_notify_secs")]
    pub duration_secs: u8,
}

fn default_notify_secs() -> u8 {
    8
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            notify_json_capture: true,
            notify_clip_capture: true,
            notify_stash_drop: true,
            json_notify_min_kb: 0,
            duration_secs: 8,
        }
    }
}

fn default_runway_custom_width() -> u16 {
    260
}

fn default_char_scale() -> u8 {
    31
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterSwitches {
    pub sylphy: bool,
    pub roxy: bool,
    pub rudeus: bool,
    pub eris: bool,
    #[serde(default)]
    pub custom_media_path: Option<String>,
}

impl Default for CharacterSwitches {
    fn default() -> Self {
        Self {
            sylphy: true,
            roxy: true,
            rudeus: true,
            eris: true,
            custom_media_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FxSwitches {
    pub run_anim: bool,
    pub rim_glow: bool,
    pub particles: bool,
    pub magic_circle: bool,
    pub audio_wave: bool,
}

impl Default for FxSwitches {
    fn default() -> Self {
        Self {
            run_anim: true,
            rim_glow: true,
            particles: true,
            magic_circle: true,
            audio_wave: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleSwitches {
    pub clipboard: bool,
    pub stash: bool,
    pub tools: bool,
    pub json_tool: bool,
    pub timestamp_tool: bool,
    pub quick_commands: bool,
}

impl Default for ModuleSwitches {
    fn default() -> Self {
        Self {
            clipboard: true,
            stash: true,
            tools: true,
            json_tool: true,
            timestamp_tool: true,
            quick_commands: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonCaptureMeta {
    pub id: String,
    pub method: String,
    #[serde(default)]
    pub host: String,
    pub url: String,
    pub short_path: String,
    pub status: u16,
    pub size_bytes: usize,
    pub captured_at: i64,
}

fn default_true() -> bool {
    true
}

fn default_proxy_port() -> u16 {
    27182
}

fn default_queue_copy_hotkey() -> String {
    "Alt+C".to_string()
}

fn default_queue_hotkey() -> String {
    "Alt+V".to_string()
}

fn default_guardian_char() -> String {
    "auto".to_string()
}

fn default_max_history() -> usize {
    500
}

fn default_hydrate_interval_mins() -> u16 {
    45
}

fn default_hydrate_idle_reset_mins() -> u8 {
    3
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme_mode: ThemeMode,
    pub aura_palette: AuraPalette,
    /// Horizontal position percentage along screen top edge (3.0 .. 97.0)
    pub top_offset_pct: f32,
    pub hotkey: String,
    pub launch_at_startup: bool,
    pub hide_on_fullscreen: bool,
    pub keep_open_after_paste: bool,
    pub capture_paused: bool,
    #[serde(default = "default_max_history")]
    pub max_history: usize,
    pub run_mode: RunMode,
    #[serde(default)]
    pub showcase_mode: ShowcaseMode,
    pub run_speed: u8,
    #[serde(default)]
    pub runway_width_mode: RunwayWidthMode,
    #[serde(default = "default_runway_custom_width")]
    pub runway_custom_width: u16,
    #[serde(default = "default_char_scale")]
    pub character_scale: u8,
    #[serde(default)]
    pub enabled_custom_packs: Vec<String>,
    #[serde(default = "default_true")]
    pub show_builtin_characters: bool,
    #[serde(default)]
    pub character_aliases: std::collections::HashMap<String, String>,
    #[serde(default = "default_true")]
    pub sticky_guardian: bool,
    #[serde(default = "default_guardian_char")]
    pub sticky_guardian_char: String,
    #[serde(default)]
    pub sticky_guardian_pose: u8,
    pub cpu_reactive_speed: bool,
    #[serde(default = "default_true")]
    pub typing_rhythm_enabled: bool,
    #[serde(default = "default_true")]
    pub typing_combo_bubble: bool,
    #[serde(default = "default_true")]
    pub hydrate_reminder_enabled: bool,
    #[serde(default = "default_hydrate_interval_mins")]
    pub hydrate_interval_mins: u16,
    #[serde(default = "default_hydrate_idle_reset_mins")]
    pub hydrate_idle_reset_mins: u8,
    #[serde(default = "default_true")]
    pub http_proxy_enabled: bool,
    #[serde(default = "default_proxy_port")]
    pub http_proxy_port: u16,
    #[serde(default = "default_true")]
    pub hover_expand: bool,
    #[serde(default = "default_true")]
    pub auto_collapse: bool,
    #[serde(default = "default_auto_collapse_delay_ms")]
    pub auto_collapse_delay_ms: u32,
    #[serde(default = "default_true")]
    pub single_click_paste: bool,
    #[serde(default = "default_true")]
    pub queue_mode: bool,
    #[serde(default = "default_queue_copy_hotkey")]
    pub queue_copy_hotkey: String,
    #[serde(default = "default_queue_hotkey")]
    pub queue_hotkey: String,
    pub ignored_apps: Vec<String>,
    pub characters: CharacterSwitches,
    pub fx: FxSwitches,
    pub modules: ModuleSwitches,
    #[serde(default)]
    pub pill_widgets: PillWidgets,
    #[serde(default)]
    pub notify: NotifySettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Light,
            aura_palette: AuraPalette::Tri,
            top_offset_pct: 50.0,
            hotkey: "Alt+Space".to_string(),
            launch_at_startup: false,
            hide_on_fullscreen: true,
            keep_open_after_paste: false,
            capture_paused: false,
            max_history: default_max_history(),
            run_mode: RunMode::Treadmill,
            showcase_mode: ShowcaseMode::Random,
            run_speed: 4,
            runway_width_mode: RunwayWidthMode::Auto,
            runway_custom_width: 260,
            character_scale: 31,
            enabled_custom_packs: Vec::new(),
            show_builtin_characters: true,
            character_aliases: std::collections::HashMap::new(),
            sticky_guardian: true,
            sticky_guardian_char: default_guardian_char(),
            sticky_guardian_pose: 0,
            cpu_reactive_speed: true,
            typing_rhythm_enabled: true,
            typing_combo_bubble: true,
            hydrate_reminder_enabled: true,
            hydrate_interval_mins: default_hydrate_interval_mins(),
            hydrate_idle_reset_mins: default_hydrate_idle_reset_mins(),
            http_proxy_enabled: true,
            http_proxy_port: 27182,
            hover_expand: true,
            auto_collapse: true,
            auto_collapse_delay_ms: 400,
            single_click_paste: true,
            queue_mode: true,
            queue_copy_hotkey: default_queue_copy_hotkey(),
            queue_hotkey: default_queue_hotkey(),
            ignored_apps: vec![
                "KeePass".to_string(),
                "KeePassXC".to_string(),
                "1Password".to_string(),
                "Bitwarden".to_string(),
                "Enpass".to_string(),
            ],
            characters: CharacterSwitches::default(),
            fx: FxSwitches::default(),
            modules: ModuleSwitches::default(),
            pill_widgets: PillWidgets::default(),
            notify: NotifySettings::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopStickyRecord {
    pub id: String,
    pub clip_id: String,
    pub title: String,
    pub kind_label: String,
    pub is_image: bool,
    pub text: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default = "default_true")]
    pub always_on_top: bool,
    #[serde(default)]
    pub folded: bool,
    /// 0 = 100%, 1 = 82%, 2 = 62%
    #[serde(default)]
    pub opacity_level: u8,
    /// Optional perched chibi guardian: "sylphy" | "roxy" | "rudeus" | "eris"
    #[serde(default)]
    pub guardian_key: Option<String>,
    /// Ambient guardian pose: 0=sit/rest, 1=wave, 2=signature lore pose, 3=jog
    #[serde(default)]
    pub guardian_pose: u8,
}
