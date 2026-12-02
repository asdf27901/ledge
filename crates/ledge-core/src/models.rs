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
pub enum DockEdge {
    Top,
    Right,
    Left,
}

impl Default for DockEdge {
    fn default() -> Self {
        Self::Top
    }
}

impl DockEdge {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Left => "left",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "right" => Self::Right,
            "left" => Self::Left,
            _ => Self::Top,
        }
    }

    pub fn is_side(&self) -> bool {
        !matches!(self, Self::Top)
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppRuleTrigger {
    /// Foreground window is maximized OR true fullscreen (best default for Chrome/Edge/IDE!)
    #[default]
    Maximized,
    /// Foreground window covers the entire monitor (e.g. F11 / video / game)
    Fullscreen,
    /// Anytime this application is the active foreground window
    Any,
}

impl AppRuleTrigger {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Maximized => "maximized",
            Self::Fullscreen => "fullscreen",
            Self::Any => "any",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "fullscreen" => Self::Fullscreen,
            "any" => Self::Any,
            _ => Self::Maximized,
        }
    }

    pub fn next_cycle(&self) -> Self {
        match self {
            Self::Maximized => Self::Fullscreen,
            Self::Fullscreen => Self::Any,
            Self::Any => Self::Maximized,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppRuleAction {
    Top,
    #[default]
    Right,
    Left,
    Hide,
}

impl AppRuleAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Left => "left",
            Self::Hide => "hide",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s {
            "top" => Self::Top,
            "left" => Self::Left,
            "hide" => Self::Hide,
            _ => Self::Right,
        }
    }

    pub fn next_cycle(&self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Top,
            Self::Top => Self::Hide,
            Self::Hide => Self::Right,
        }
    }

    pub fn to_dock_edge(&self) -> Option<DockEdge> {
        match self {
            Self::Top => Some(DockEdge::Top),
            Self::Right => Some(DockEdge::Right),
            Self::Left => Some(DockEdge::Left),
            Self::Hide => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDockRule {
    pub id: String,
    /// Process executable stem (e.g. `chrome`, `msedge`, `Code`) or comma-separated names / friendly aliases
    pub app_name: String,
    #[serde(default)]
    pub trigger: AppRuleTrigger,
    #[serde(default)]
    pub action: AppRuleAction,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn expand_friendly_app_aliases(token_lower: &str) -> &'static [&'static str] {
    match token_lower {
        "谷歌浏览器" | "谷歌" | "google chrome" | "googlechrome" => &["chrome"],
        "edge" | "微软浏览器" => &["msedge"],
        "火狐" | "火狐浏览器" => &["firefox"],
        "微信" | "wechat" | "weixin" => &["wechat", "weixin"],
        "飞书" | "feishu" | "lark" => &["feishu", "lark"],
        "钉钉" => &["dingtalk"],
        "vscode" | "vs code" | "code" => &["code", "code - insiders"],
        "idea" | "idea64" | "intellij" => &["idea64", "idea"],
        "网易云" | "网易云音乐" => &["cloudmusic"],
        "b站" | "哔哩哔哩" | "bilibili" => &["bilibili"],
        "postman" => &["postman"],
        "apifox" => &["apifox"],
        _ => &[],
    }
}

/// Normalizes user-entered app rule names (trims whitespace, strips `.exe`, maps friendly Chinese aliases).
pub fn normalize_app_rule_name(raw: &str) -> String {
    let parts: Vec<String> = raw
        .split(|c| c == ',' || c == '，' || c == ';' || c == '；')
        .filter_map(|part| {
            let mut t = part.trim().to_string();
            if t.is_empty() {
                return None;
            }
            if t.to_ascii_lowercase().ends_with(".exe") && t.len() > 4 {
                t.truncate(t.len() - 4);
            }
            let lower = t.to_ascii_lowercase();
            let aliases = expand_friendly_app_aliases(&lower);
            if !aliases.is_empty() {
                Some(aliases[0].to_string())
            } else {
                Some(t)
            }
        })
        .collect();
    parts.join(", ")
}

impl AppDockRule {
    pub fn matches(&self, process_stem: &str, is_maximized: bool, is_fullscreen: bool) -> bool {
        if !self.enabled {
            return false;
        }
        let cond_ok = match self.trigger {
            AppRuleTrigger::Any => true,
            AppRuleTrigger::Maximized => is_maximized || is_fullscreen,
            AppRuleTrigger::Fullscreen => is_fullscreen,
        };
        if !cond_ok {
            return false;
        }
        let proc_norm = process_stem
            .trim()
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .to_ascii_lowercase();
        if proc_norm.is_empty() {
            return false;
        }
        for raw_tok in self
            .app_name
            .split(|c| c == ',' || c == '，' || c == ';' || c == '；')
        {
            let tok = raw_tok
                .trim()
                .trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_ascii_lowercase();
            if tok.is_empty() {
                continue;
            }
            if proc_norm == tok {
                return true;
            }
            for &alias in expand_friendly_app_aliases(&tok) {
                if proc_norm == alias {
                    return true;
                }
            }
        }
        false
    }
}

/// Evaluates ordered per-app dock rules against the active foreground application state.
/// First enabled matching rule wins.
pub fn resolve_app_dock_action(
    rules: &[AppDockRule],
    process_stem: &str,
    is_maximized: bool,
    is_fullscreen: bool,
) -> Option<(String, AppRuleAction)> {
    for rule in rules {
        if rule.matches(process_stem, is_maximized, is_fullscreen) {
            return Some((rule.app_name.clone(), rule.action));
        }
    }
    None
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
    #[serde(default = "default_true")]
    pub messages: bool,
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
            messages: true,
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
    #[serde(default = "default_true")]
    pub frieren: bool,
    #[serde(default = "default_true")]
    pub lanyangyang: bool,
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
            frieren: true,
            lanyangyang: true,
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

fn default_side_offset_pct() -> f32 {
    50.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme_mode: ThemeMode,
    pub aura_palette: AuraPalette,
    /// Which screen edge the island docks to: Top (horizontal), Right or Left (vertical wind tunnel)
    #[serde(default)]
    pub dock_edge: DockEdge,
    /// Horizontal position percentage along screen top edge (3.0 .. 97.0)
    pub top_offset_pct: f32,
    /// Vertical position percentage along screen side edge (8.0 .. 92.0) when docked Left/Right
    #[serde(default = "default_side_offset_pct")]
    pub side_offset_pct: f32,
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
    #[serde(default)]
    pub messaging: crate::messaging::MessageSettings,
    #[serde(default)]
    pub app_dock_rules: Vec<AppDockRule>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Light,
            aura_palette: AuraPalette::Tri,
            dock_edge: DockEdge::Top,
            top_offset_pct: 50.0,
            side_offset_pct: default_side_offset_pct(),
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
            messaging: crate::messaging::MessageSettings::default(),
            app_dock_rules: Vec::new(),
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
    /// Optional IM dialogue sticky metadata (empty for clipboard stickies): "feishu" | "wechat" | "qq" | "dingtalk" | "custom:..."
    #[serde(default)]
    pub msg_app_kind: String,
    #[serde(default)]
    pub msg_time: String,
    #[serde(default)]
    pub msg_is_vip: bool,
    #[serde(default)]
    pub msg_accent_hex: String,
    /// Optional File Sticky metadata (non-empty for pinned desktop file cards!)
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub file_size_label: String,
}

#[cfg(test)]
mod app_dock_rule_tests {
    use super::*;

    #[test]
    fn normalize_friendly_names_and_exe_suffixes() {
        assert_eq!(normalize_app_rule_name("谷歌浏览器"), "chrome");
        assert_eq!(normalize_app_rule_name("  Chrome.EXE  "), "Chrome");
        assert_eq!(
            normalize_app_rule_name("谷歌浏览器，msedge.exe; 飞书"),
            "chrome, msedge, feishu"
        );
    }

    #[test]
    fn rule_matching_handles_triggers_aliases_and_priority() {
        let rules = vec![
            AppDockRule {
                id: "r1".into(),
                app_name: "谷歌浏览器".into(),
                trigger: AppRuleTrigger::Maximized,
                action: AppRuleAction::Right,
                enabled: true,
            },
            AppDockRule {
                id: "r2".into(),
                app_name: "chrome".into(),
                trigger: AppRuleTrigger::Any,
                action: AppRuleAction::Left,
                enabled: true,
            },
            AppDockRule {
                id: "r3".into(),
                app_name: "微信".into(),
                trigger: AppRuleTrigger::Fullscreen,
                action: AppRuleAction::Hide,
                enabled: true,
            },
            AppDockRule {
                id: "r4".into(),
                app_name: "notepad".into(),
                trigger: AppRuleTrigger::Any,
                action: AppRuleAction::Hide,
                enabled: false,
            },
        ];

        // Chrome maximized -> first rule wins (Right)
        assert_eq!(
            resolve_app_dock_action(&rules, "chrome", true, false),
            Some(("谷歌浏览器".into(), AppRuleAction::Right))
        );
        // Chrome F11 fullscreen -> Maximized trigger also matches fullscreen
        assert_eq!(
            resolve_app_dock_action(&rules, "chrome.exe", false, true),
            Some(("谷歌浏览器".into(), AppRuleAction::Right))
        );
        // Chrome windowed -> falls through to r2 (Any -> Left)
        assert_eq!(
            resolve_app_dock_action(&rules, "chrome", false, false),
            Some(("chrome".into(), AppRuleAction::Left))
        );
        // WeChat 4.0 (Weixin.exe) fullscreen matches 微信 rule; maximized alone does not
        assert_eq!(resolve_app_dock_action(&rules, "Weixin", true, false), None);
        assert_eq!(
            resolve_app_dock_action(&rules, "Weixin", false, true),
            Some(("微信".into(), AppRuleAction::Hide))
        );
        // Disabled rule is skipped
        assert_eq!(resolve_app_dock_action(&rules, "notepad", true, true), None);
    }

    #[test]
    fn settings_serde_roundtrip_and_backward_compat() {
        let mut s = AppSettings::default();
        s.app_dock_rules.push(AppDockRule {
            id: "rule-1".into(),
            app_name: "chrome".into(),
            trigger: AppRuleTrigger::Maximized,
            action: AppRuleAction::Right,
            enabled: true,
        });
        let json = serde_json::to_string(&s).unwrap();
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.app_dock_rules, s.app_dock_rules);

        // Old settings JSON without appDockRules deserializes cleanly to empty Vec
        let mut old_val = serde_json::to_value(AppSettings::default()).unwrap();
        old_val.as_object_mut().unwrap().remove("appDockRules");
        let old: AppSettings = serde_json::from_value(old_val).unwrap();
        assert!(old.app_dock_rules.is_empty());
        assert_eq!(old.dock_edge, DockEdge::Top);
    }
}
