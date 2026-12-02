use base64::Engine;
use image::codecs::gif::GifDecoder;
use image::AnimationDecoder;
use ledge_core::{AppSettings, CustomCharacterPack, MsgAppKind, RunMode, RunwayWidthMode, ShowcaseMode};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::collections::HashMap;
use std::io::Cursor;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Paint,
    PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

const UP_SYLPHY: &[u8] = include_bytes!("../assets/chibi/rig_up_sylphy.png");
const FULL_SYLPHY: &[u8] = include_bytes!("../assets/chibi/rig_full_sylphy.png");
const UP_ROXY: &[u8] = include_bytes!("../assets/chibi/rig_up_roxy.png");
const FULL_ROXY: &[u8] = include_bytes!("../assets/chibi/rig_full_roxy.png");
const UP_RUDEUS: &[u8] = include_bytes!("../assets/chibi/rig_up_rudeus.png");
const FULL_RUDEUS: &[u8] = include_bytes!("../assets/chibi/rig_full_rudeus.png");
const UP_ERIS: &[u8] = include_bytes!("../assets/chibi/rig_up_eris.png");
const FULL_ERIS: &[u8] = include_bytes!("../assets/chibi/rig_full_eris.png");
const ACT_ERIS_SLASH: &[u8] = include_bytes!("../assets/chibi/act_eris_slash.png");
const UP_FRIEREN: &[u8] = include_bytes!("../assets/chibi/rig_up_frieren.png");
const FULL_FRIEREN: &[u8] = include_bytes!("../assets/chibi/rig_full_frieren.png");
const UP_LANYANGYANG: &[u8] = include_bytes!("../assets/chibi/rig_up_lanyangyang.png");
const FULL_LANYANGYANG: &[u8] = include_bytes!("../assets/chibi/rig_full_lanyangyang.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChibiEvent {
    BigJson,
    StickyPinned,
    PomodoroDone,
    HeadPat,
    HighCpu,
    LateNight,
    TypingBurst,
    DrinkWater,
    MailFeishu,
    MailWeChat,
    MailVip,
    MailSpam,
    MailReplySent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinKey {
    Sylphy,
    Roxy,
    Rudeus,
    Eris,
    Frieren,
    LanYangyang,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoreStyle {
    Sylphy,
    Roxy,
    Rudeus,
    Eris,
    Frieren,
    LanYangyang,
    GenericSword,
    GenericMage,
    GenericGeneral,
}

pub struct BuiltinPresetInfo {
    pub key: BuiltinKey,
    pub id: &'static str,
    pub default_name: &'static str,
    pub role_badge: &'static str,
    pub is_sword: bool,
    pub aura_hex: &'static str,
}

pub const BUILTIN_PRESETS: [BuiltinPresetInfo; 6] = [
    BuiltinPresetInfo {
        key: BuiltinKey::Sylphy,
        id: "builtin:sylphy",
        default_name: "白发精灵法师",
        role_badge: "无咏唱 · 风与治愈",
        is_sword: false,
        aura_hex: "#10b981",
    },
    BuiltinPresetInfo {
        key: BuiltinKey::Roxy,
        id: "builtin:roxy",
        default_name: "水系魔法师",
        role_badge: "水圣级 · 雷光冰柱",
        is_sword: false,
        aura_hex: "#3b82f6",
    },
    BuiltinPresetInfo {
        key: BuiltinKey::Rudeus,
        id: "builtin:rudeus",
        default_name: "冒险者法师",
        role_badge: "无咏唱 · 岩炮弹/泥沼",
        is_sword: false,
        aura_hex: "#f59e0b",
    },
    BuiltinPresetInfo {
        key: BuiltinKey::Eris,
        id: "builtin:eris",
        default_name: "绯红剑士",
        role_badge: "剑神流 · 光之太刀",
        is_sword: true,
        aura_hex: "#ef4444",
    },
    BuiltinPresetInfo {
        key: BuiltinKey::Frieren,
        id: "builtin:frieren",
        default_name: "芙莉莲",
        role_badge: "大魔法使 · 佐尔特拉克/花田",
        is_sword: false,
        aura_hex: "#93c5fd",
    },
    BuiltinPresetInfo {
        key: BuiltinKey::LanYangyang,
        id: "builtin:lanyangyang",
        default_name: "懒羊羊",
        role_badge: "羊村干饭王 · 零食与午睡",
        is_sword: false,
        aura_hex: "#fbbf24",
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActorAction {
    // 8 Universal actions
    Run,
    Sprint,
    Hop,
    Wave,
    PeekLook,
    DashSlide,
    SitRest,
    DrinkWater,
    // Full-squad message comedy actions (distinct from Combo wind!)
    MailCarryFeishu,
    MailCarryWeChat,
    MailVipShock,
    MailSpamDodge,
    MailThrowReply,
    // Sylphiette (Fitz) exclusive — whisper-quiet wind, healing & silent barrier
    SylphyWindGlide,
    SylphyHealBloom,
    SylphySilentBarrier,
    SylphyWindBlade,
    // Roxy Migurdia exclusive — Cumulonimbus lightning, icicle barrage, textbook circle, kuudere hat blink
    RoxyCumulonimbus,
    RoxyIcicleBarrage,
    RoxyChantCircle,
    RoxyHatBlink,
    // Rudeus Greyrat exclusive — voiceless Stone Cannon, Quagmire mire, Foresight Demon Eye dodge, Earth Pillar
    RudeusStoneCannon,
    RudeusQuagmire,
    RudeusForesightEye,
    RudeusEarthPillar,
    // Eris Boreas Greyrat exclusive — ZERO magic! Sword of Light, Mad Dog 3-hit combo, Crimson Touki burst, fierce tsundere stomp
    ErisSwordOfLight,
    ErisMadDogCombo,
    ErisToukiBurst,
    ErisFierceTsundere,
    // Frieren exclusive — Zoltraak beam, Flower Field magic, Mimic chest panic, Sleepy oversleep
    FrierenZoltraak,
    FrierenFlowerField,
    FrierenMimic,
    FrierenSleepy,
    // Lan Yangyang exclusive — Cloud Nap + snot bubble, Snack Feast, Grey Wolf panic run, Ice-cream happy bounce
    LanNapCloud,
    LanSnackFeast,
    LanPanicRun,
    LanHappyBounce,
}

#[derive(Clone)]
struct DecodedSprite {
    pixmap: Pixmap,
}

#[derive(Clone)]
struct AnimatedFrame {
    pixmap: Pixmap,
    delay_sec: f32,
}

#[derive(Clone)]
enum ActorVisual {
    Puppet {
        upper: Option<DecodedSprite>,
        full: Option<DecodedSprite>,
        action_pose: Option<DecodedSprite>,
    },
    SpriteSheet {
        sheet: DecodedSprite,
        frame_w: u32,
        frame_h: u32,
        fps: f32,
        row_run: (u32, u32),
        row_idle: (u32, u32),
        row_jump: (u32, u32),
        row_cast: (u32, u32),
    },
    Animated {
        frames: Vec<AnimatedFrame>,
    },
}

#[derive(Clone)]
struct ActorSpec {
    id: String,
    style: LoreStyle,
    hip_x: f32,
    hip_y: f32,
    /// Counter-rotation in radians (negative tilts upper torso back upright) to cancel baked-in running lean on base sprites.
    upright_lean: f32,
    leg_color: Color,
    far_leg: Color,
    boot: Color,
    far_boot: Color,
    glow: Color,
    visual: ActorVisual,
}

#[derive(Clone)]
struct ActorRuntime {
    action: ActorAction,
    timer: f32,
    duration: f32,
    phase: f32,
    patrol_x: f32,
    patrol_dir: f32,
    shots_fired: u8,
    anim_frame_idx: usize,
    anim_accum: f32,
    event_locked: bool,
    // Dynamic bidirectional vertical wind-tunnel kinematics (free-roaming overtaking!)
    wt_y: f32,
    wt_vy: f32,
    wt_target_y: f32,
    wt_x: f32,
    wt_target_x: f32,
    wt_timer: f32,
    wt_spin: f32,
    wt_flip: bool,
    wt_event_fx: Option<(ChibiEvent, f32)>,
    // Horizontal headwind tunnel kinematics during typing combo (struggling walk + random blow-away!)
    hw_offset_x: f32,
    hw_vx: f32,
    hw_air_y: f32,
    hw_vy: f32,
    hw_spin: f32,
    hw_blown: bool,
    hw_gust_cd: f32,
}

#[derive(Clone)]
struct WindStreak {
    u: f32,
    v: f32,
    spd: f32,
    len: f32,
    is_dot: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum PreviewSpec {
    AllAction(ActorAction, f32),
    AllSignature,
    ActorExclusive(String, ActorAction, f32),
}

#[derive(Clone, Copy)]
enum ProjKind {
    WindBlade,
    Icicle,
    StoneCannon,
    ZoltraakBeam,
}

struct Projectile {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
    life: f32,
    age: f32,
    color: Color,
    kind: ProjKind,
}

struct Spark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
    life: f32,
    color: Color,
}

/// Fast deterministic xorshift32 RNG (zero extra crates)
struct Rng(u32);
impl Rng {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x.max(1);
        self.0
    }
    fn f32(&mut self) -> f32 {
        (self.next_u32() & 0x00FF_FFFF) as f32 / 16_777_216.0
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
}

pub struct ChibiEngine {
    builtins: HashMap<BuiltinKey, ActorSpec>,
    custom_actors: HashMap<String, ActorSpec>,
    custom_single_media: Option<(String, Vec<AnimatedFrame>)>,
    runtimes: HashMap<String, ActorRuntime>,
    projectiles: Vec<Projectile>,
    sparks: Vec<Spark>,
    rng: Rng,
    global_clock: f32,
    squad_patrol_x: f32,
    squad_patrol_dir: f32,
    single_frame_idx: usize,
    single_frame_accum: f32,
    scratch_pixmap: Option<Pixmap>,
    guardian_pixmap: Option<Pixmap>,
    wind_tunnel_pixmap: Option<Pixmap>,
    /// Dynamic vertical wind-tunnel airflow state (+1.0 updraft, 0.0 zero-G, -1.0 downdraft)
    wind_dir: f32,
    wind_cycle_t: f32,
    wind_streaks: Vec<WindStreak>,
    /// Live typing combo tier (0..=3) for Style 2 speed streaks & turbo airflow tinting
    combo_tier_hint: u8,
    /// Smooth horizontal headwind tunnel strength (0.0..=1.0) during typing combo
    hw_wind_strength: f32,
    /// Optional live cursor gaze target inside the collapsed runway: (local_x, local_y, attentive_drag)
    gaze_target: Option<(f32, f32, bool)>,
    /// Smooth typing intensity in 0.0..=1.0 driven by non-blocking key-pulse rate
    typing_intensity: f32,
    /// Active action preview lock driven from Settings live stage preview
    preview_spec: Option<PreviewSpec>,
    /// Active message drawer hold event: keeps the whole squad locked in unified formation & sync until drawer closes
    mail_hold_event: Option<ChibiEvent>,
    /// Which IM app icon (Feishu / WeChat / QQ / DingTalk / custom) the squad is currently holding/dodging/tossing
    mail_app_kind: MsgAppKind,
    mail_app_id: String,
    mail_accent_hex: String,
    /// Shared squad clock for 100% frame-accurate synchronization during Mail* choreography
    mail_sync_timer: f32,
    /// Genuine extracted (or crisp vector fallback) 64x64 premultiplied Feishu & WeChat icons
    feishu_icon: Pixmap,
    wechat_icon: Pixmap,
    /// Lazily extracted 64x64 premultiplied icons for any other watched desktop app (`qq`, `dingtalk`, `wecom`, `custom:*`)
    /// Value is `(pixmap, is_real_extracted_icon)`.
    dynamic_app_icons: HashMap<String, (Pixmap, bool)>,
}

impl ChibiEngine {
    pub fn new() -> Self {
        let mut builtins = HashMap::new();
        builtins.insert(
            BuiltinKey::Sylphy,
            ActorSpec {
                id: "builtin:sylphy".into(),
                style: LoreStyle::Sylphy,
                hip_x: 0.50,
                hip_y: 0.72,
                upright_lean: -0.22,
                leg_color: hex_color("#fde2cc"),
                far_leg: hex_color("#e2bc9f"),
                boot: hex_color("#6e452a"),
                far_boot: hex_color("#52321d"),
                glow: hex_color("#10b981"),
                visual: ActorVisual::Puppet {
                    upper: decode_png_sprite(UP_SYLPHY),
                    full: decode_png_sprite(FULL_SYLPHY),
                    action_pose: None,
                },
            },
        );
        builtins.insert(
            BuiltinKey::Roxy,
            ActorSpec {
                id: "builtin:roxy".into(),
                style: LoreStyle::Roxy,
                hip_x: 0.54,
                hip_y: 0.77,
                upright_lean: -0.17,
                leg_color: hex_color("#fee7d5"),
                far_leg: hex_color("#e2c1a9"),
                boot: hex_color("#6b4228"),
                far_boot: hex_color("#4d2e1b"),
                glow: hex_color("#3b82f6"),
                visual: ActorVisual::Puppet {
                    upper: decode_png_sprite(UP_ROXY),
                    full: decode_png_sprite(FULL_ROXY),
                    action_pose: None,
                },
            },
        );
        builtins.insert(
            BuiltinKey::Rudeus,
            ActorSpec {
                id: "builtin:rudeus".into(),
                style: LoreStyle::Rudeus,
                hip_x: 0.49,
                hip_y: 0.72,
                upright_lean: -0.25,
                leg_color: hex_color("#e5dccb"),
                far_leg: hex_color("#c9beaa"),
                boot: hex_color("#6c4125"),
                far_boot: hex_color("#4f2f1a"),
                glow: hex_color("#f59e0b"),
                visual: ActorVisual::Puppet {
                    upper: decode_png_sprite(UP_RUDEUS),
                    full: decode_png_sprite(FULL_RUDEUS),
                    action_pose: None,
                },
            },
        );
        builtins.insert(
            BuiltinKey::Eris,
            ActorSpec {
                id: "builtin:eris".into(),
                style: LoreStyle::Eris,
                hip_x: 0.55,
                hip_y: 0.69,
                upright_lean: -0.27,
                leg_color: hex_color("#fde2cc"),
                far_leg: hex_color("#e0ba9e"),
                boot: hex_color("#5d3a24"),
                far_boot: hex_color("#432919"),
                glow: hex_color("#ef4444"),
                visual: ActorVisual::Puppet {
                    upper: decode_png_sprite(UP_ERIS),
                    full: decode_png_sprite(FULL_ERIS),
                    action_pose: decode_png_sprite(ACT_ERIS_SLASH),
                },
            },
        );
        builtins.insert(
            BuiltinKey::Frieren,
            ActorSpec {
                id: "builtin:frieren".into(),
                style: LoreStyle::Frieren,
                hip_x: 0.51,
                hip_y: 0.74,
                upright_lean: -0.22,
                leg_color: hex_color("#3b3e47"),
                far_leg: hex_color("#292c34"),
                boot: hex_color("#7c5236"),
                far_boot: hex_color("#5a3a25"),
                glow: hex_color("#93c5fd"),
                visual: ActorVisual::Puppet {
                    upper: decode_png_sprite(UP_FRIEREN),
                    full: decode_png_sprite(FULL_FRIEREN),
                    action_pose: None,
                },
            },
        );
        builtins.insert(
            BuiltinKey::LanYangyang,
            ActorSpec {
                id: "builtin:lanyangyang".into(),
                style: LoreStyle::LanYangyang,
                hip_x: 0.495,
                hip_y: 0.815,
                upright_lean: -0.04,
                leg_color: hex_color("#fdcaa5"),
                far_leg: hex_color("#e5ae87"),
                boot: hex_color("#fdcaa5"),
                far_boot: hex_color("#e5ae87"),
                glow: hex_color("#fbbf24"),
                visual: ActorVisual::Puppet {
                    upper: decode_png_sprite(UP_LANYANGYANG),
                    full: decode_png_sprite(FULL_LANYANGYANG),
                    action_pose: None,
                },
            },
        );

        let mut rng = Rng(0xA53C_19F7);
        let mut wind_streaks = Vec::with_capacity(24);
        for i in 0..24 {
            wind_streaks.push(WindStreak {
                u: rng.range(0.10, 0.90),
                v: rng.f32(),
                spd: rng.range(0.42, 0.98),
                len: rng.range(9.0, 19.0),
                is_dot: i % 3 == 0,
            });
        }

        Self {
            builtins,
            custom_actors: HashMap::new(),
            custom_single_media: None,
            runtimes: HashMap::new(),
            projectiles: Vec::new(),
            sparks: Vec::new(),
            rng,
            global_clock: 0.0,
            squad_patrol_x: 28.0,
            squad_patrol_dir: 1.0,
            single_frame_idx: 0,
            single_frame_accum: 0.0,
            scratch_pixmap: None,
            guardian_pixmap: None,
            wind_tunnel_pixmap: None,
            wind_dir: 1.0,
            wind_cycle_t: 0.0,
            wind_streaks,
            combo_tier_hint: 0,
            hw_wind_strength: 0.0,
            gaze_target: None,
            typing_intensity: 0.0,
            preview_spec: None,
            mail_hold_event: None,
            mail_app_kind: MsgAppKind::Feishu,
            mail_app_id: "feishu".into(),
            mail_accent_hex: "#38bdf8".into(),
            mail_sync_timer: 0.0,
            feishu_icon: load_or_render_app_icon(MsgAppKind::Feishu),
            wechat_icon: load_or_render_app_icon(MsgAppKind::WeChat),
            dynamic_app_icons: HashMap::new(),
        }
    }

    pub fn app_icon_slint_image(&self, app: MsgAppKind) -> Image {
        match app {
            MsgAppKind::WeChat => pixmap_to_slint_image(&self.wechat_icon),
            _ => pixmap_to_slint_image(&self.feishu_icon),
        }
    }

    /// Ensures an icon is cached for any watched source `app_id` and returns `(slint::Image, is_real_icon)`.
    pub fn source_icon_slint_image(
        &mut self,
        app_id: &str,
        process_hints: &[String],
        accent_hex: &str,
    ) -> (Image, bool) {
        if app_id == "feishu" {
            return (pixmap_to_slint_image(&self.feishu_icon), true);
        }
        if app_id == "wechat" {
            return (pixmap_to_slint_image(&self.wechat_icon), true);
        }
        if let Some((pm, is_real)) = self.dynamic_app_icons.get(app_id) {
            return if *is_real {
                (pixmap_to_slint_image(pm), true)
            } else {
                (Image::default(), false)
            };
        }
        let entry = load_or_render_source_icon(app_id, process_hints, accent_hex);
        let is_real = entry.1;
        let img = if is_real {
            pixmap_to_slint_image(&entry.0)
        } else {
            Image::default()
        };
        self.dynamic_app_icons.insert(app_id.to_string(), entry);
        (img, is_real)
    }

    fn active_override_icon(&self) -> Option<&Pixmap> {
        if self.mail_app_id == "feishu" || self.mail_app_id == "wechat" {
            return None;
        }
        self.dynamic_app_icons
            .get(&self.mail_app_id)
            .map(|(pm, _)| pm)
    }

    pub fn set_gaze_target(&mut self, target: Option<(f32, f32, bool)>) {
        self.gaze_target = target;
    }

    pub fn set_typing_intensity(&mut self, intensity: f32) {
        self.typing_intensity = intensity.clamp(0.0, 1.0);
    }

    pub fn set_combo_tier(&mut self, tier: u8) {
        self.combo_tier_hint = tier.min(3);
    }

    /// Returns `(tier, sample_combo, decay)` cycling across all 3 Style 2 combo tiers for Settings preview.
    pub fn demo_combo_tier(&self) -> (u8, u32, f32) {
        let cyc = (self.global_clock * 0.14).fract();
        let sub = (cyc * 3.0).fract();
        let decay = (1.0 - sub * 0.55).clamp(0.25, 1.0);
        if cyc < 0.33 {
            (1, 24, decay)
        } else if cyc < 0.67 {
            (2, 64, decay)
        } else {
            (3, 148, decay)
        }
    }

    pub fn clear_action_preview(&mut self) {
        if self.preview_spec.take().is_some() {
            for rt in self.runtimes.values_mut() {
                rt.event_locked = false;
                rt.timer = rt.duration;
            }
        }
    }

    /// Triggers or locks a character action preview directly on the live showcase stage.
    pub fn set_action_preview(&mut self, target: &str, action_id: &str) {
        if action_id == "auto" {
            self.clear_action_preview();
            return;
        }
        let target_id = match target {
            "sylphy" => Some("builtin:sylphy".to_string()),
            "roxy" => Some("builtin:roxy".to_string()),
            "rudeus" => Some("builtin:rudeus".to_string()),
            "eris" => Some("builtin:eris".to_string()),
            "frieren" => Some("builtin:frieren".to_string()),
            "lanyangyang" => Some("builtin:lanyangyang".to_string()),
            _ => None,
        };
        let make_universal = |act: ActorAction, dur: f32| match &target_id {
            Some(tid) => PreviewSpec::ActorExclusive(tid.clone(), act, dur),
            None => PreviewSpec::AllAction(act, dur),
        };
        let spec = match action_id {
            "run" => make_universal(ActorAction::Run, 2.8),
            "sprint" => make_universal(ActorAction::Sprint, 2.6),
            "hop" => make_universal(ActorAction::Hop, 2.0),
            "wave" => make_universal(ActorAction::Wave, 2.4),
            "dash" => make_universal(ActorAction::DashSlide, 2.2),
            "peek" => make_universal(ActorAction::PeekLook, 2.6),
            "sit" => make_universal(ActorAction::SitRest, 3.2),
            "signature" => PreviewSpec::AllSignature,
            "typing_burst" => make_universal(ActorAction::Sprint, 2.2),
            "hydrate" => make_universal(ActorAction::DrinkWater, 3.0),
            "mail_feishu" => {
                self.mail_app_kind = MsgAppKind::Feishu;
                self.mail_app_id = "feishu".into();
                self.mail_accent_hex = "#38bdf8".into();
                make_universal(ActorAction::MailCarryFeishu, 3.2)
            }
            "mail_wechat" => {
                self.mail_app_kind = MsgAppKind::WeChat;
                self.mail_app_id = "wechat".into();
                self.mail_accent_hex = "#10b981".into();
                make_universal(ActorAction::MailCarryWeChat, 3.2)
            }
            "mail_vip" => {
                self.mail_app_kind = MsgAppKind::Feishu;
                self.mail_app_id = "feishu".into();
                self.mail_accent_hex = "#f43f5e".into();
                make_universal(ActorAction::MailVipShock, 2.8)
            }
            "mail_spam" => {
                self.mail_app_kind = MsgAppKind::Feishu;
                self.mail_app_id = "feishu".into();
                self.mail_accent_hex = "#f59e0b".into();
                make_universal(ActorAction::MailSpamDodge, 3.4)
            }
            "mail_reply" => {
                self.mail_app_kind = MsgAppKind::Feishu;
                self.mail_app_id = "feishu".into();
                self.mail_accent_hex = "#38bdf8".into();
                make_universal(ActorAction::MailThrowReply, 2.2)
            }
            "sylphy_glide" => {
                PreviewSpec::ActorExclusive("builtin:sylphy".into(), ActorAction::SylphyWindGlide, 2.8)
            }
            "sylphy_heal" => {
                PreviewSpec::ActorExclusive("builtin:sylphy".into(), ActorAction::SylphyHealBloom, 3.0)
            }
            "sylphy_barrier" => {
                PreviewSpec::ActorExclusive("builtin:sylphy".into(), ActorAction::SylphySilentBarrier, 2.8)
            }
            "sylphy_blade" => {
                PreviewSpec::ActorExclusive("builtin:sylphy".into(), ActorAction::SylphyWindBlade, 2.6)
            }
            "roxy_lightning" => {
                PreviewSpec::ActorExclusive("builtin:roxy".into(), ActorAction::RoxyCumulonimbus, 3.0)
            }
            "roxy_icicle" => {
                PreviewSpec::ActorExclusive("builtin:roxy".into(), ActorAction::RoxyIcicleBarrage, 2.8)
            }
            "roxy_circle" => {
                PreviewSpec::ActorExclusive("builtin:roxy".into(), ActorAction::RoxyChantCircle, 3.0)
            }
            "roxy_blink" => {
                PreviewSpec::ActorExclusive("builtin:roxy".into(), ActorAction::RoxyHatBlink, 2.6)
            }
            "rudeus_cannon" => {
                PreviewSpec::ActorExclusive("builtin:rudeus".into(), ActorAction::RudeusStoneCannon, 2.8)
            }
            "rudeus_quagmire" => {
                PreviewSpec::ActorExclusive("builtin:rudeus".into(), ActorAction::RudeusQuagmire, 3.0)
            }
            "rudeus_eye" => {
                PreviewSpec::ActorExclusive("builtin:rudeus".into(), ActorAction::RudeusForesightEye, 2.6)
            }
            "rudeus_pillar" => {
                PreviewSpec::ActorExclusive("builtin:rudeus".into(), ActorAction::RudeusEarthPillar, 2.8)
            }
            "eris_sword" => {
                PreviewSpec::ActorExclusive("builtin:eris".into(), ActorAction::ErisSwordOfLight, 2.6)
            }
            "eris_maddog" => {
                PreviewSpec::ActorExclusive("builtin:eris".into(), ActorAction::ErisMadDogCombo, 2.6)
            }
            "eris_touki" => {
                PreviewSpec::ActorExclusive("builtin:eris".into(), ActorAction::ErisToukiBurst, 2.8)
            }
            "eris_tsundere" => {
                PreviewSpec::ActorExclusive("builtin:eris".into(), ActorAction::ErisFierceTsundere, 2.6)
            }
            "frieren_zoltraak" => {
                PreviewSpec::ActorExclusive("builtin:frieren".into(), ActorAction::FrierenZoltraak, 2.8)
            }
            "frieren_flower" => {
                PreviewSpec::ActorExclusive("builtin:frieren".into(), ActorAction::FrierenFlowerField, 3.2)
            }
            "frieren_mimic" => {
                PreviewSpec::ActorExclusive("builtin:frieren".into(), ActorAction::FrierenMimic, 3.0)
            }
            "frieren_sleepy" => {
                PreviewSpec::ActorExclusive("builtin:frieren".into(), ActorAction::FrierenSleepy, 3.2)
            }
            "lan_nap" => {
                PreviewSpec::ActorExclusive("builtin:lanyangyang".into(), ActorAction::LanNapCloud, 3.2)
            }
            "lan_snack" => {
                PreviewSpec::ActorExclusive("builtin:lanyangyang".into(), ActorAction::LanSnackFeast, 2.8)
            }
            "lan_panic" => {
                PreviewSpec::ActorExclusive("builtin:lanyangyang".into(), ActorAction::LanPanicRun, 2.6)
            }
            "lan_bounce" => {
                PreviewSpec::ActorExclusive("builtin:lanyangyang".into(), ActorAction::LanHappyBounce, 2.6)
            }
            _ => {
                self.clear_action_preview();
                return;
            }
        };

        self.preview_spec = Some(spec.clone());
        let keys: Vec<String> = self.runtimes.keys().cloned().collect();
        for id in keys {
            let Some(rt) = self.runtimes.get_mut(&id) else {
                continue;
            };
            if let Some((act, dur)) = preview_action_for(&spec, &id) {
                rt.action = act;
                rt.timer = 0.0;
                rt.duration = dur;
                rt.shots_fired = 0;
                rt.event_locked = false;
                if act == ActorAction::DrinkWater {
                    for _ in 0..4 {
                        self.sparks.push(Spark {
                            x: rt.patrol_x + self.rng.range(-10.0, 10.0),
                            y: self.rng.range(6.0, 22.0),
                            vx: self.rng.range(-16.0, 16.0),
                            vy: self.rng.range(-24.0, -9.0),
                            r: self.rng.range(1.3, 2.2),
                            life: 1.0,
                            color: hex_color("#38bdf8"),
                        });
                    }
                }
            }
        }
    }

    pub fn trigger_event(&mut self, ev: ChibiEvent) {
        if mail_event_action(ev).is_some() {
            self.mail_sync_timer = 0.0;
            self.projectiles.clear();
        }
        let keys: Vec<String> = self.runtimes.keys().cloned().collect();
        for id in keys {
            let Some(rt) = self.runtimes.get_mut(&id) else {
                continue;
            };
            let (act, dur) = match ev {
                ChibiEvent::BigJson => match id.as_str() {
                    "builtin:roxy" => (ActorAction::RoxyChantCircle, 3.0),
                    "builtin:rudeus" => (ActorAction::RudeusStoneCannon, 2.8),
                    "builtin:sylphy" => (ActorAction::SylphySilentBarrier, 2.8),
                    "builtin:eris" => (ActorAction::PeekLook, 2.4),
                    "builtin:frieren" => (ActorAction::FrierenZoltraak, 2.8),
                    "builtin:lanyangyang" => (ActorAction::LanPanicRun, 2.6),
                    _ => (ActorAction::Wave, 2.4),
                },
                ChibiEvent::StickyPinned => match id.as_str() {
                    "builtin:eris" => (ActorAction::ErisSwordOfLight, 2.2),
                    "builtin:sylphy" => (ActorAction::SylphyWindBlade, 2.2),
                    "builtin:frieren" => (ActorAction::FrierenFlowerField, 2.6),
                    "builtin:lanyangyang" => (ActorAction::LanSnackFeast, 2.4),
                    _ => (ActorAction::Hop, 1.8),
                },
                ChibiEvent::PomodoroDone => match id.as_str() {
                    "builtin:sylphy" => (ActorAction::SylphyHealBloom, 3.6),
                    "builtin:eris" => (ActorAction::ErisToukiBurst, 3.0),
                    "builtin:frieren" => (ActorAction::FrierenFlowerField, 3.4),
                    "builtin:lanyangyang" => (ActorAction::LanHappyBounce, 3.0),
                    _ => (ActorAction::Hop, 2.8),
                },
                ChibiEvent::HeadPat => (ActorAction::Hop, 1.8),
                ChibiEvent::HighCpu => (ActorAction::Sprint, 2.6),
                ChibiEvent::LateNight => match id.as_str() {
                    "builtin:sylphy" => (ActorAction::SylphyHealBloom, 3.8),
                    "builtin:frieren" => (ActorAction::FrierenSleepy, 3.8),
                    "builtin:lanyangyang" => (ActorAction::LanNapCloud, 3.8),
                    _ => (ActorAction::SitRest, 3.8),
                },
                ChibiEvent::TypingBurst => match id.as_str() {
                    "builtin:sylphy" => (ActorAction::SylphyWindBlade, 2.4),
                    "builtin:roxy" => (ActorAction::RoxyIcicleBarrage, 2.4),
                    "builtin:rudeus" => (ActorAction::RudeusStoneCannon, 2.4),
                    "builtin:eris" => (ActorAction::ErisMadDogCombo, 2.4),
                    "builtin:frieren" => (ActorAction::FrierenZoltraak, 2.4),
                    "builtin:lanyangyang" => (ActorAction::LanPanicRun, 2.4),
                    _ => (ActorAction::Sprint, 2.4),
                },
                ChibiEvent::DrinkWater => (ActorAction::DrinkWater, 3.6),
                ChibiEvent::MailFeishu => (ActorAction::MailCarryFeishu, 3.2),
                ChibiEvent::MailWeChat => (ActorAction::MailCarryWeChat, 3.2),
                ChibiEvent::MailVip => (ActorAction::MailVipShock, 2.9),
                ChibiEvent::MailSpam => (ActorAction::MailSpamDodge, 3.6),
                ChibiEvent::MailReplySent => (ActorAction::MailThrowReply, 2.2),
            };
            rt.action = act;
            rt.timer = 0.0;
            rt.duration = dur;
            rt.shots_fired = 0;
            rt.event_locked = true;
            if is_mail_action(act) {
                rt.phase = 0.0;
                rt.patrol_dir = 1.0;
                rt.wt_flip = false;
            }
            // Also trigger exciting free-roaming wind-tunnel reaction!
            match ev {
                ChibiEvent::HeadPat => {
                    rt.wt_vy = -0.75;
                    rt.wt_spin = if self.rng.f32() < 0.5 { 1.0 } else { -1.0 } * std::f32::consts::TAU;
                    rt.wt_event_fx = Some((ChibiEvent::HeadPat, 1.8));
                }
                ChibiEvent::TypingBurst => {
                    rt.wt_target_y = self.rng.range(0.12, 0.88);
                    rt.wt_target_x = self.rng.range(0.22, 0.78);
                    rt.wt_timer = self.rng.range(0.7, 1.3);
                    rt.wt_event_fx = Some((ChibiEvent::TypingBurst, 2.2));
                }
                ChibiEvent::DrinkWater => {
                    rt.wt_event_fx = Some((ChibiEvent::DrinkWater, 3.2));
                }
                ChibiEvent::MailFeishu | ChibiEvent::MailWeChat => {
                    rt.wt_vy = -0.58;
                    rt.wt_event_fx = Some((ev, 3.2));
                }
                ChibiEvent::MailVip => {
                    rt.wt_vy = -1.15;
                    rt.wt_event_fx = Some((ChibiEvent::MailVip, 2.9));
                }
                ChibiEvent::MailSpam => {
                    rt.wt_vy = -0.55;
                    rt.wt_spin = std::f32::consts::TAU * 2.0;
                    rt.wt_event_fx = Some((ChibiEvent::MailSpam, 3.6));
                }
                ChibiEvent::MailReplySent => {
                    rt.wt_vy = -0.70;
                    rt.wt_spin = std::f32::consts::TAU;
                    rt.wt_event_fx = Some((ChibiEvent::MailReplySent, 2.2));
                }
                _ => {
                    rt.wt_target_y = self.rng.range(0.14, 0.86);
                    rt.wt_timer = self.rng.range(1.0, 1.8);
                    rt.wt_event_fx = Some((ev, 2.2));
                }
            }

            if matches!(
                ev,
                ChibiEvent::HeadPat
                    | ChibiEvent::PomodoroDone
                    | ChibiEvent::TypingBurst
                    | ChibiEvent::DrinkWater
            ) {
                let col = match ev {
                    ChibiEvent::HeadPat => hex_color("#fb7185"),
                    ChibiEvent::TypingBurst => hex_color("#f59e0b"),
                    ChibiEvent::DrinkWater => hex_color("#38bdf8"),
                    _ => hex_color("#34d399"),
                };
                for _ in 0..4 {
                    self.sparks.push(Spark {
                        x: rt.patrol_x + self.rng.range(-10.0, 10.0),
                        y: self.rng.range(6.0, 22.0),
                        vx: self.rng.range(-18.0, 18.0),
                        vy: self.rng.range(-26.0, -10.0),
                        r: self.rng.range(1.2, 2.1),
                        life: 1.0,
                        color: col,
                    });
                }
            }
        }
    }

    /// Locks or releases the unified full-squad message choreography while a message drawer is open.
    pub fn set_mail_hold(&mut self, ev: Option<ChibiEvent>, app: MsgAppKind) {
        let id = app.as_str().to_string();
        self.set_mail_hold_source(ev, app, &id, &app.default_process_hints(), "#0ea5e9");
    }

    /// Locks or releases unified full-squad choreography using the real icon of any watched `app_id`.
    pub fn set_mail_hold_source(
        &mut self,
        ev: Option<ChibiEvent>,
        app: MsgAppKind,
        app_id: &str,
        process_hints: &[String],
        accent_hex: &str,
    ) {
        self.mail_hold_event = ev;
        if let Some(e) = ev {
            self.mail_app_kind = app;
            self.mail_app_id = app_id.to_string();
            self.mail_accent_hex = if accent_hex.trim().is_empty() {
                if app == MsgAppKind::WeChat {
                    "#10b981".into()
                } else {
                    "#38bdf8".into()
                }
            } else {
                accent_hex.to_string()
            };
            if app_id != "feishu"
                && app_id != "wechat"
                && self
                    .dynamic_app_icons
                    .get(app_id)
                    .map(|(_, is_real)| !*is_real)
                    .unwrap_or(false)
            {
                self.dynamic_app_icons.remove(app_id);
            }
            let _ = self.source_icon_slint_image(app_id, process_hints, accent_hex);
            self.mail_sync_timer = 0.0;
            self.projectiles.clear();
            self.trigger_event(e);
        } else {
            for rt in self.runtimes.values_mut() {
                if matches!(
                    rt.action,
                    ActorAction::MailCarryFeishu
                        | ActorAction::MailCarryWeChat
                        | ActorAction::MailVipShock
                        | ActorAction::MailSpamDodge
                ) {
                    rt.event_locked = false;
                    rt.timer = rt.duration;
                }
                if matches!(
                    rt.wt_event_fx.map(|(e, _)| e),
                    Some(
                        ChibiEvent::MailFeishu
                            | ChibiEvent::MailWeChat
                            | ChibiEvent::MailVip
                            | ChibiEvent::MailSpam
                    )
                ) {
                    rt.wt_event_fx = None;
                }
            }
        }
    }

    /// Triggers the synchronized full-squad reply toss using the real icon of `app`.
    #[allow(dead_code)]
    pub fn trigger_mail_reply(&mut self, app: MsgAppKind) {
        self.set_mail_hold(None, app);
        self.mail_app_kind = app;
        self.trigger_event(ChibiEvent::MailReplySent);
    }

    /// Renders a single perched chibi guardian sprite (48×48 logical px, 2× supersampled)
    /// for floating desktop stickies, supporting ambient poses, gaze facing, head-pat hops,
    /// and cross-sticky buddy waves with floating mini hearts.
    #[allow(clippy::too_many_arguments)]
    pub fn render_guardian(
        &mut self,
        key_str: &str,
        clock_sec: f32,
        pose: u8,
        happy: bool,
        wave_buddy: bool,
        flip: bool,
        is_dark: bool,
    ) -> Image {
        let key = match key_str {
            "roxy" => BuiltinKey::Roxy,
            "rudeus" => BuiltinKey::Rudeus,
            "eris" => BuiltinKey::Eris,
            "frieren" => BuiltinKey::Frieren,
            "lanyangyang" => BuiltinKey::LanYangyang,
            _ => BuiltinKey::Sylphy,
        };
        let Some(spec) = self.builtins.get(&key).cloned() else {
            return Image::default();
        };

        let ss: f32 = 2.0;
        let css_w: f32 = 48.0;
        let css_h: f32 = 48.0;
        let pw = (css_w * ss) as u32;
        let ph = (css_h * ss) as u32;
        let mut pixmap = match self.guardian_pixmap.take() {
            Some(mut pm) if pm.width() == pw && pm.height() == ph => {
                pm.fill(Color::TRANSPARENT);
                pm
            }
            _ => match Pixmap::new(pw, ph) {
                Some(pm) => pm,
                None => return Image::default(),
            },
        };

        let action = if happy {
            ActorAction::Hop
        } else if wave_buddy {
            ActorAction::Wave
        } else {
            match pose % 4 {
                1 => ActorAction::Wave,
                2 => match key {
                    BuiltinKey::Sylphy => ActorAction::SylphyHealBloom,
                    BuiltinKey::Roxy => ActorAction::RoxyChantCircle,
                    BuiltinKey::Rudeus => ActorAction::RudeusForesightEye,
                    BuiltinKey::Eris => ActorAction::ErisToukiBurst,
                    BuiltinKey::Frieren => ActorAction::FrierenFlowerField,
                    BuiltinKey::LanYangyang => ActorAction::LanNapCloud,
                },
                3 => ActorAction::Run,
                _ => ActorAction::SitRest,
            }
        };

        let rt = ActorRuntime {
            action,
            timer: clock_sec % 3.0,
            duration: 3.0,
            phase: clock_sec * 4.5,
            patrol_x: css_w * 0.5,
            patrol_dir: 1.0,
            shots_fired: 0,
            anim_frame_idx: 0,
            anim_accum: 0.0,
            event_locked: false,
            wt_y: 0.5,
            wt_vy: 0.0,
            wt_target_y: 0.5,
            wt_x: 0.5,
            wt_target_x: 0.5,
            wt_timer: 2.0,
            wt_spin: 0.0,
            wt_flip: flip,
            wt_event_fx: None,
            hw_offset_x: 0.0,
            hw_vx: 0.0,
            hw_air_y: 0.0,
            hw_vy: 0.0,
            hw_spin: 0.0,
            hw_blown: false,
            hw_gust_cd: 2.0,
        };

        let icons = AppIconSet {
            feishu: &self.feishu_icon,
            wechat: &self.wechat_icon,
            active_override: self.active_override_icon(),
            active_app: self.mail_app_kind,
            accent: hex_color(&self.mail_accent_hex),
        };
        draw_actor(
            &mut pixmap,
            ss,
            &spec,
            &rt,
            css_w * 0.5,
            css_h - 2.0,
            30.0,
            flip,
            true,
            is_dark,
            false,
            icons,
        );

        if happy {
            let pink = hex_color("#fb7185");
            let bob = (clock_sec * 8.0).sin() * 2.0;
            draw_mini_heart(&mut pixmap, ss, css_w * 0.5 - 12.0, 13.0 + bob, 3.0, pink);
            draw_circle_fill(&mut pixmap, ss, css_w * 0.5 + 12.0, 12.0 - bob, 1.5, hex_color("#fbbf24"));
        } else if wave_buddy {
            let pink = hex_color("#fb7185");
            let side = if flip { -11.0 } else { 11.0 };
            let bob = (clock_sec * 6.0).sin() * 2.2;
            draw_mini_heart(&mut pixmap, ss, css_w * 0.5 + side, 12.0 + bob, 3.3, pink);
            draw_circle_fill(
                &mut pixmap,
                ss,
                css_w * 0.5 + side * 0.65,
                8.5 - bob * 0.6,
                1.2,
                hex_color("#fda4af"),
            );
        }

        let img = pixmap_to_slint_image(&pixmap);
        self.guardian_pixmap = Some(pixmap);
        img
    }

    pub fn builtin_preview_from_cache(&self, key: BuiltinKey) -> Image {
        if let Some(spec) = self.builtins.get(&key) {
            if let ActorVisual::Puppet {
                full: Some(sp), ..
            } = &spec.visual
            {
                return pixmap_to_slint_image(&sp.pixmap);
            }
        }
        Self::builtin_preview_image(key)
    }

    pub fn builtin_preview_image(key: BuiltinKey) -> Image {
        let bytes = match key {
            BuiltinKey::Sylphy => FULL_SYLPHY,
            BuiltinKey::Roxy => FULL_ROXY,
            BuiltinKey::Rudeus => FULL_RUDEUS,
            BuiltinKey::Eris => FULL_ERIS,
            BuiltinKey::Frieren => FULL_FRIEREN,
            BuiltinKey::LanYangyang => FULL_LANYANGYANG,
        };
        if let Some(sp) = decode_png_sprite(bytes) {
            pixmap_to_slint_image(&sp.pixmap)
        } else {
            Image::default()
        }
    }

    pub fn sync_custom_packs(&mut self, packs: &[CustomCharacterPack]) {
        self.custom_actors.clear();
        for p in packs {
            if let Some(spec) = build_custom_actor(p) {
                self.custom_actors.insert(p.id.clone(), spec);
            }
        }
    }

    pub fn sync_custom_single_media(&mut self, path: Option<&str>) {
        match path {
            None => {
                self.custom_single_media = None;
            }
            Some(p) => {
                if self
                    .custom_single_media
                    .as_ref()
                    .map(|(old, _)| old == p)
                    .unwrap_or(false)
                {
                    return;
                }
                if let Ok(bytes) = std::fs::read(p) {
                    let frames = decode_media_frames(&bytes);
                    if !frames.is_empty() {
                        self.custom_single_media = Some((p.to_string(), frames));
                        self.single_frame_idx = 0;
                        self.single_frame_accum = 0.0;
                    }
                }
            }
        }
    }

    pub fn active_count(&self, settings: &AppSettings) -> usize {
        if self.custom_single_media.is_some() {
            return 1;
        }
        let mut n = 0usize;
        if settings.show_builtin_characters {
            if settings.characters.sylphy {
                n += 1;
            }
            if settings.characters.roxy {
                n += 1;
            }
            if settings.characters.rudeus {
                n += 1;
            }
            if settings.characters.eris {
                n += 1;
            }
            if settings.characters.frieren {
                n += 1;
            }
            if settings.characters.lanyangyang {
                n += 1;
            }
        }
        for id in &settings.enabled_custom_packs {
            if self.custom_actors.contains_key(id) {
                n += 1;
            }
        }
        n
    }

    pub fn compute_logical_size(&self, settings: &AppSettings, compact: bool) -> (f32, f32) {
        let count = self.active_count(settings);
        if count == 0 {
            return (0.0, 0.0);
        }
        if self.custom_single_media.is_some() {
            return if compact { (64.0, 24.0) } else { (110.0, 38.0) };
        }
        let target_h: f32 = if compact {
            21.0
        } else {
            (settings.character_scale as f32).clamp(28.0, 46.0)
        };
        let css_h = if compact {
            24.0
        } else if target_h > 40.0 {
            58.0
        } else if target_h > 32.0 {
            50.0
        } else {
            44.0
        };
        let step_unit = if target_h > 40.0 {
            48.0
        } else if target_h > 32.0 {
            42.0
        } else {
            36.0
        };
        let css_w = if compact {
            (count as f32 * 25.0 + 6.0).max(28.0)
        } else if settings.runway_width_mode == RunwayWidthMode::Custom {
            (settings.runway_custom_width as f32).clamp(140.0, 520.0)
        } else if settings.run_mode == RunMode::Patrol {
            (count as f32 * (step_unit + 4.0) + 28.0).max(160.0)
        } else {
            (count as f32 * step_unit + 12.0).max(44.0)
        };
        (css_w, css_h)
    }

    fn collect_actors(&self, settings: &AppSettings) -> Vec<ActorSpec> {
        let mut out = Vec::new();
        if settings.show_builtin_characters {
            for (enabled, key) in [
                (settings.characters.sylphy, BuiltinKey::Sylphy),
                (settings.characters.roxy, BuiltinKey::Roxy),
                (settings.characters.rudeus, BuiltinKey::Rudeus),
                (settings.characters.eris, BuiltinKey::Eris),
                (settings.characters.frieren, BuiltinKey::Frieren),
                (settings.characters.lanyangyang, BuiltinKey::LanYangyang),
            ] {
                if enabled {
                    if let Some(s) = self.builtins.get(&key) {
                        out.push(s.clone());
                    }
                }
            }
        }
        for id in &settings.enabled_custom_packs {
            if let Some(s) = self.custom_actors.get(id) {
                out.push(s.clone());
            }
        }
        out
    }

    /// Advances simulation by `dt` seconds and renders a 2× supersampled crisp `slint::Image`.
    pub fn step_and_render(
        &mut self,
        dt: f32,
        settings: &AppSettings,
        cpu_pct: f32,
        is_dark: bool,
        compact: bool,
    ) -> (Image, f32, f32) {
        let dt = dt.clamp(0.0, 0.05);
        let (css_w, css_h) = self.compute_logical_size(settings, compact);
        if css_w <= 1.0 || css_h <= 1.0 {
            return (Image::default(), 0.0, 0.0);
        }

        // Single custom GIF/WebP override
        if let Some((_, ref frames)) = self.custom_single_media {
            if frames.len() > 1 && settings.fx.run_anim {
                self.single_frame_accum += dt;
                let cur_delay = frames[self.single_frame_idx].delay_sec.max(0.02);
                if self.single_frame_accum >= cur_delay {
                    self.single_frame_accum -= cur_delay;
                    self.single_frame_idx = (self.single_frame_idx + 1) % frames.len();
                }
            }
            let frame = &frames[self.single_frame_idx % frames.len()];
            return (pixmap_to_slint_image(&frame.pixmap), css_w, css_h);
        }

        let actors = self.collect_actors(settings);
        if actors.is_empty() {
            return (Image::default(), 0.0, 0.0);
        }

        // 2× supersampling with reusable Pixmap (zero per-frame heap churn!)
        let ss: f32 = 2.0;
        let pw = (css_w * ss).round().max(2.0) as u32;
        let ph = (css_h * ss).round().max(2.0) as u32;
        let mut pixmap = match self.scratch_pixmap.take() {
            Some(mut pm) if pm.width() == pw && pm.height() == ph => {
                pm.fill(Color::TRANSPARENT);
                pm
            }
            _ => match Pixmap::new(pw, ph) {
                Some(pm) => pm,
                None => return (Image::default(), css_w, css_h),
            },
        };

        let cpu_boost = if settings.cpu_reactive_speed {
            (cpu_pct / 100.0) * 4.2
        } else {
            0.0
        };
        let typing_boost = if settings.typing_rhythm_enabled {
            self.typing_intensity * 4.8
        } else {
            0.0
        };
        let eff_speed = (settings.run_speed as f32 + cpu_boost + typing_boost).min(12.0);
        if settings.fx.run_anim {
            self.global_clock += dt * (2.6 + eff_speed * 0.72);
        }

        let target_char_h: f32 = if compact {
            21.0
        } else {
            (settings.character_scale as f32).clamp(28.0, 46.0)
        };
        let step_unit = if target_char_h > 40.0 {
            48.0
        } else if target_char_h > 32.0 {
            42.0
        } else {
            36.0
        };
        let spacing = if compact { 25.0 } else { step_unit };
        let squad_span = (actors.len().saturating_sub(1) as f32) * spacing;
        let max_patrol_x = (css_w - 22.0 - squad_span).max(20.0);

        if settings.fx.run_anim
            && !compact
            && settings.run_mode == RunMode::Patrol
            && settings.showcase_mode == ShowcaseMode::Run
        {
            self.squad_patrol_x += self.squad_patrol_dir * (20.0 + eff_speed * 8.0) * dt;
            if self.squad_patrol_x >= max_patrol_x {
                self.squad_patrol_x = max_patrol_x;
                self.squad_patrol_dir = -1.0;
            } else if self.squad_patrol_x <= 20.0 {
                self.squad_patrol_x = 20.0;
                self.squad_patrol_dir = 1.0;
            }
        }

        let bottom_y = css_h - if compact { 1.5 } else { 3.0 };

        // Smooth horizontal headwind tunnel strength during typing combo (yields cleanly while
        // full-squad message comedy actions play so the two never visually clash!)
        let msg_anim_playing = self.mail_hold_event.is_some()
            || self.runtimes.values().any(|rt| rt.event_locked && is_mail_action(rt.action));
        if msg_anim_playing {
            self.mail_sync_timer += dt;
        }
        let target_hw = if !compact && settings.fx.run_anim && !msg_anim_playing {
            if self.combo_tier_hint > 0 {
                (0.50 + self.combo_tier_hint as f32 * 0.17).clamp(0.0, 1.0)
            } else if settings.typing_rhythm_enabled && self.typing_intensity >= 0.32 {
                self.typing_intensity
            } else {
                0.0
            }
        } else {
            0.0
        };
        let hw_rate = if target_hw > self.hw_wind_strength { 5.5 } else { 2.6 };
        self.hw_wind_strength += (target_hw - self.hw_wind_strength) * (dt * hw_rate).clamp(0.0, 1.0);
        if self.hw_wind_strength < 0.01 && target_hw == 0.0 {
            self.hw_wind_strength = 0.0;
        }
        let hw_strength = self.hw_wind_strength;
        let hw_active = !compact && settings.fx.run_anim && hw_strength > 0.06;

        // Subtle runway track line (kept clean so character skills & Eris's Crimson Touki never clash!)
        if !compact {
            let line_col = if is_dark {
                Color::from_rgba8(255, 255, 255, 28)
            } else {
                Color::from_rgba8(0, 0, 0, 22)
            };
            draw_line(&mut pixmap, ss, 12.0, bottom_y + 0.6, css_w, bottom_y + 0.6, 0.9, line_col);

            // Horizontal headwind tunnel mist + rushing right-to-left gale streaks during typing combo!
            if hw_active {
                let streak_col = match self.combo_tier_hint {
                    3 => hex_color("#38bdf8"),
                    2 => hex_color("#f97316"),
                    1 => hex_color("#10b981"),
                    _ => if is_dark { hex_color("#38bdf8") } else { hex_color("#0ea5e9") },
                };
                let vent_w = (54.0 + hw_strength * 24.0).min(css_w * 0.45);
                fill_linear_gradient_rect(
                    &mut pixmap,
                    ss,
                    css_w - vent_w,
                    0.0,
                    vent_w,
                    css_h,
                    css_w,
                    css_h * 0.5,
                    css_w - vent_w,
                    css_h * 0.5,
                    with_alpha(streak_col, hw_strength * if is_dark { 0.24 } else { 0.16 }),
                    Color::TRANSPARENT,
                );
                let count = if self.combo_tier_hint >= 3 {
                    18
                } else if self.combo_tier_hint >= 2 {
                    14
                } else {
                    10
                };
                for k in 0..count {
                    let seed = k as f32;
                    let spd = 0.72 + (k % 4) as f32 * 0.32 + hw_strength * 1.1;
                    let u = 1.0 - (self.global_clock * 0.24 * spd + seed * 0.37).fract();
                    let sx = u * (css_w + 40.0) - 20.0;
                    let sy = 4.0 + ((seed * 0.618_034).fract()) * (bottom_y - 7.0).max(8.0);
                    let len = (14.0 + (k % 3) as f32 * 10.0) * (0.7 + hw_strength * 0.65);
                    let alpha = (u * (1.0 - u) * 4.0).clamp(0.0, 1.0)
                        * hw_strength
                        * if is_dark { 0.72 } else { 0.52 };
                    if k % 5 == 0 {
                        draw_circle_fill(&mut pixmap, ss, sx, sy, 1.25, with_alpha(streak_col, alpha));
                    } else {
                        draw_tapered_lance(
                            &mut pixmap,
                            ss,
                            sx + len,
                            sy,
                            sx,
                            sy,
                            if k % 3 == 0 { 1.2 } else { 0.8 },
                            with_alpha(if k % 4 == 0 { Color::WHITE } else { streak_col }, alpha),
                        );
                    }
                }
            }
        }

        let total = actors.len();
        let active_mode = if compact {
            ShowcaseMode::Run
        } else {
            settings.showcase_mode
        };

        let mut blown_count: usize = actors
            .iter()
            .filter(|sp| self.runtimes.get(&sp.id).map(|r| r.hw_blown).unwrap_or(false))
            .count();

        for (idx, spec) in actors.iter().enumerate() {
            // Ensure runtime exists
            if !self.runtimes.contains_key(&spec.id) {
                let start_act = initial_action_for(spec.style);
                let px = 22.0 + ((css_w - 44.0).max(10.0) * (idx as f32 + 0.5)) / total.max(1) as f32;
                let init_y = (0.13 + 0.74 * (idx as f32 + 0.5) / total.max(1) as f32).clamp(0.10, 0.90);
                let init_x = if idx % 2 == 0 { 0.30 } else { 0.70 };
                self.runtimes.insert(
                    spec.id.clone(),
                    ActorRuntime {
                        action: start_act,
                        timer: self.rng.range(0.0, 0.6),
                        duration: self.rng.range(2.4, 3.8),
                        phase: idx as f32 * 1.15,
                        patrol_x: px,
                        patrol_dir: if idx % 2 == 0 { 1.0 } else { -1.0 },
                        shots_fired: 0,
                        anim_frame_idx: 0,
                        anim_accum: 0.0,
                        event_locked: false,
                        wt_y: init_y,
                        wt_vy: self.rng.range(-0.20, 0.20),
                        wt_target_y: init_y,
                        wt_x: init_x,
                        wt_target_x: 1.0 - init_x,
                        wt_timer: self.rng.range(1.0, 2.5),
                        wt_spin: 0.0,
                        wt_flip: idx % 2 == 1,
                        wt_event_fx: None,
                        hw_offset_x: 0.0,
                        hw_vx: 0.0,
                        hw_air_y: 0.0,
                        hw_vy: 0.0,
                        hw_spin: 0.0,
                        hw_blown: false,
                        hw_gust_cd: self.rng.range(0.8, 2.8),
                    },
                );
            }

            let preview_override = if !compact {
                self.preview_spec
                    .as_ref()
                    .and_then(|p| preview_action_for(p, &spec.id))
            } else {
                None
            };
            let is_hydrate_preview = !compact
                && preview_override
                    .map(|(a, _)| a == ActorAction::DrinkWater)
                    .unwrap_or(false);
            let rt = self.runtimes.get_mut(&spec.id).unwrap();

            // Advance runtime state machine
            if settings.fx.run_anim {
                rt.timer += dt;
                if let Some((p_act, p_dur)) = preview_override {
                    if rt.action != p_act {
                        rt.action = p_act;
                        rt.timer = 0.0;
                        rt.duration = p_dur;
                        rt.shots_fired = 0;
                    } else if rt.timer >= rt.duration {
                        rt.timer = 0.0;
                        rt.duration = p_dur;
                        rt.shots_fired = 0;
                        if is_hydrate_preview {
                            for _ in 0..3 {
                                self.sparks.push(Spark {
                                    x: rt.patrol_x + self.rng.range(-10.0, 10.0),
                                    y: self.rng.range(6.0, 22.0),
                                    vx: self.rng.range(-14.0, 14.0),
                                    vy: self.rng.range(-22.0, -8.0),
                                    r: self.rng.range(1.2, 2.0),
                                    life: 1.0,
                                    color: hex_color("#38bdf8"),
                                });
                            }
                        }
                    }
                } else if let Some((hold_act, hold_dur)) =
                    self.mail_hold_event.and_then(mail_event_action)
                {
                    // Keep the ENTIRE squad in 100% frame-accurate lockstep while the message drawer is open!
                    rt.action = hold_act;
                    rt.duration = hold_dur;
                    rt.timer = self.mail_sync_timer % hold_dur;
                    rt.phase = 0.0;
                    rt.event_locked = true;
                } else if rt.event_locked {
                    if is_mail_action(rt.action) {
                        rt.timer = self.mail_sync_timer;
                    }
                    if rt.timer >= rt.duration {
                        rt.event_locked = false;
                    }
                } else if !compact
                    && settings.typing_rhythm_enabled
                    && self.typing_intensity >= 0.42
                    && matches!(
                        rt.action,
                        ActorAction::Run
                            | ActorAction::Wave
                            | ActorAction::SitRest
                            | ActorAction::PeekLook
                    )
                {
                    rt.action = ActorAction::Sprint;
                    rt.timer = 0.0;
                    rt.duration = 1.6;
                    rt.shots_fired = 0;
                } else if active_mode == ShowcaseMode::Random {
                    if rt.timer >= rt.duration {
                        let (next_act, next_dur) = pick_next_action(spec.style, rt.action, &mut self.rng);
                        rt.action = next_act;
                        rt.timer = 0.0;
                        rt.duration = next_dur;
                        rt.shots_fired = 0;
                    }
                } else if active_mode == ShowcaseMode::Idle {
                    rt.action = ActorAction::Wave;
                } else {
                    rt.action = ActorAction::Run;
                }

                if !compact
                    && settings.fx.particles
                    && settings.typing_rhythm_enabled
                    && self.typing_intensity >= 0.35
                    && matches!(rt.action, ActorAction::Sprint | ActorAction::Run)
                    && self.rng.f32() < dt * 7.5 * self.typing_intensity
                {
                    self.sparks.push(Spark {
                        x: rt.patrol_x - rt.patrol_dir * 6.0 + self.rng.range(-3.0, 3.0),
                        y: bottom_y - self.rng.range(2.0, 8.0),
                        vx: -rt.patrol_dir * self.rng.range(10.0, 24.0),
                        vy: self.rng.range(-14.0, -4.0),
                        r: self.rng.range(1.0, 1.7),
                        life: 0.75,
                        color: spec.glow,
                    });
                }

                let phase_mult = match rt.action {
                    ActorAction::LanPanicRun => 1.9,
                    ActorAction::Sprint => 1.65,
                    ActorAction::FrierenMimic => 1.6,
                    ActorAction::ErisMadDogCombo => 1.5,
                    ActorAction::Hop | ActorAction::RudeusEarthPillar | ActorAction::LanHappyBounce => 1.25,
                    ActorAction::Run => 1.0,
                    _ => 0.45,
                };
                rt.phase += dt * (4.6 + eff_speed * 0.92) * phase_mult;

                // Animated GIF/WebP frame advancement
                if let ActorVisual::Animated { frames } = &spec.visual {
                    if frames.len() > 1 {
                        rt.anim_accum += dt;
                        let delay = frames[rt.anim_frame_idx % frames.len()].delay_sec.max(0.02);
                        if rt.anim_accum >= delay {
                            rt.anim_accum -= delay;
                            rt.anim_frame_idx = (rt.anim_frame_idx + 1) % frames.len();
                        }
                    }
                }

                // Unified squad formation glide during any Mail* event (zero overlap, even spacing, unified right facing!)
                if !compact && is_mail_action(rt.action) {
                    let slot = (css_w - 28.0).max(16.0) / total.max(1) as f32;
                    let form_x = 14.0 + slot * (idx as f32 + 0.5);
                    rt.patrol_x += (form_x - rt.patrol_x) * (dt * 14.0).min(1.0);
                    rt.patrol_dir = 1.0;
                }

                // Free patrol movement (pause walking when attentively watching a dragged file/clip!)
                let attentive_drag = !compact && self.gaze_target.map(|(_, _, att)| att).unwrap_or(false);
                if !attentive_drag
                    && !compact
                    && !is_mail_action(rt.action)
                    && settings.run_mode == RunMode::Patrol
                    && active_mode == ShowcaseMode::Random
                {
                    let progress = (rt.timer / rt.duration.max(0.1)).clamp(0.0, 1.0);
                    let move_spd = match rt.action {
                        ActorAction::Run => 24.0 + eff_speed * 6.0,
                        ActorAction::Sprint => 44.0 + eff_speed * 9.5,
                        ActorAction::LanPanicRun => 56.0 + eff_speed * 10.5,
                        ActorAction::SylphyWindGlide => 30.0 + eff_speed * 5.0,
                        ActorAction::Hop | ActorAction::LanHappyBounce => 16.0 + eff_speed * 3.2,
                        ActorAction::DashSlide => {
                            if progress < 0.45 {
                                46.0 + eff_speed * 7.5
                            } else {
                                (1.0 - (progress - 0.45) / 0.55) * 18.0
                            }
                        }
                        ActorAction::ErisSwordOfLight => {
                            if (0.44..=0.58).contains(&progress) {
                                165.0 // Supersonic Sword of Light dash!
                            } else {
                                0.0
                            }
                        }
                        ActorAction::ErisMadDogCombo => {
                            if (0.72..=0.86).contains(&progress) {
                                68.0
                            } else if (0.08..=0.22).contains(&progress) || (0.40..=0.54).contains(&progress) {
                                28.0
                            } else {
                                0.0
                            }
                        }
                        _ => 0.0,
                    };
                    if move_spd > 0.0 {
                        rt.patrol_x += rt.patrol_dir * move_spd * dt;
                        let min_x = 18.0;
                        let max_x = (css_w - 18.0).max(22.0);
                        if rt.patrol_x >= max_x {
                            rt.patrol_x = max_x;
                            rt.patrol_dir = -1.0;
                        } else if rt.patrol_x <= min_x {
                            rt.patrol_x = min_x;
                            rt.patrol_dir = 1.0;
                        }
                    }
                }
            }

            // Compute horizontal position & facing (with live cursor gaze tracking & unified squad Mail* formation!)
            let mail_unified = !compact && is_mail_action(rt.action);
            let (cx, mut flip) = if mail_unified {
                (rt.patrol_x.clamp(14.0, (css_w - 14.0).max(18.0)), false)
            } else if compact || settings.run_mode == RunMode::Treadmill {
                let slot = (css_w - 16.0) / total.max(1) as f32;
                let x = 8.0 + slot * (idx as f32 + 0.5);
                (x, false)
            } else if active_mode == ShowcaseMode::Random {
                (rt.patrol_x.clamp(18.0, (css_w - 18.0).max(20.0)), rt.patrol_dir < 0.0)
            } else {
                let x = self.squad_patrol_x + idx as f32 * spacing;
                (x, self.squad_patrol_dir < 0.0)
            };

            if !compact
                && !mail_unified
                && (preview_override.is_some()
                    || matches!(
                        rt.action,
                        ActorAction::ErisMadDogCombo | ActorAction::ErisSwordOfLight
                    ))
            {
                if cx > css_w * 0.62 {
                    flip = true;
                } else if cx < css_w * 0.38 {
                    flip = false;
                }
            }

            let mut draw_rt_override: Option<ActorRuntime> = None;
            if !compact && !mail_unified && preview_override.is_none() {
                if let Some((gx, gy, attentive)) = self.gaze_target {
                    let dx = gx - cx;
                    let deadband = if attentive { 5.0 } else { 10.0 };
                    let can_override_facing = attentive
                        || (gy < 175.0
                            && !matches!(
                                rt.action,
                                ActorAction::ErisSwordOfLight | ActorAction::ErisMadDogCombo
                            ));
                    if can_override_facing && dx.abs() > deadband {
                        flip = dx < 0.0;
                    }
                    if attentive {
                        let mut watch_rt = rt.clone();
                        watch_rt.action = ActorAction::Wave;
                        watch_rt.timer = (self.global_clock * 0.65) % 2.4;
                        watch_rt.duration = 2.4;
                        draw_rt_override = Some(watch_rt);
                    }
                }
            }

            let progress = (rt.timer / rt.duration.max(0.1)).clamp(0.0, 1.0);
            let dir_sign = if flip { -1.0 } else { 1.0 };

            // Spawn canonical projectiles!
            if !compact && settings.fx.run_anim {
                match rt.action {
                    ActorAction::SylphyWindBlade => {
                        let wants = if progress > 0.68 {
                            3
                        } else if progress > 0.44 {
                            2
                        } else if progress > 0.20 {
                            1
                        } else {
                            0
                        };
                        if rt.shots_fired < wants {
                            rt.shots_fired = wants;
                            let y_off = (wants as f32 - 2.0) * 3.0;
                            self.projectiles.push(Projectile {
                                x: cx + dir_sign * 14.0,
                                y: bottom_y - target_char_h * 0.52 + y_off,
                                vx: dir_sign * 120.0,
                                vy: 0.0,
                                r: 5.8,
                                life: 1.0,
                                age: 0.0,
                                color: hex_color("#34d399"),
                                kind: ProjKind::WindBlade,
                            });
                        }
                    }
                    ActorAction::RoxyIcicleBarrage => {
                        let wants = if progress > 0.74 {
                            5
                        } else if progress > 0.60 {
                            4
                        } else if progress > 0.46 {
                            3
                        } else if progress > 0.32 {
                            2
                        } else if progress > 0.18 {
                            1
                        } else {
                            0
                        };
                        if rt.shots_fired < wants {
                            rt.shots_fired = wants;
                            let y_off = ((wants as f32 - 3.0) * 2.8).clamp(-6.5, 6.5);
                            self.projectiles.push(Projectile {
                                x: cx + dir_sign * 14.0,
                                y: bottom_y - target_char_h * 0.56 + y_off,
                                vx: dir_sign * 136.0,
                                vy: (wants as f32 - 3.0) * 2.5,
                                r: 5.0,
                                life: 1.0,
                                age: 0.0,
                                color: hex_color("#38bdf8"),
                                kind: ProjKind::Icicle,
                            });
                        }
                    }
                    ActorAction::RudeusStoneCannon => {
                        if progress > 0.42 && rt.shots_fired == 0 {
                            rt.shots_fired = 1;
                            self.projectiles.push(Projectile {
                                x: cx + dir_sign * 15.0,
                                y: bottom_y - target_char_h * 0.50,
                                vx: dir_sign * 165.0, // Rifled sniper stone drill!
                                vy: 0.0,
                                r: 5.4,
                                life: 1.0,
                                age: 0.0,
                                color: hex_color("#b47b44"),
                                kind: ProjKind::StoneCannon,
                            });
                            for _ in 0..6 {
                                self.sparks.push(Spark {
                                    x: cx + dir_sign * 14.0,
                                    y: bottom_y - target_char_h * 0.50 + self.rng.range(-4.0, 4.0),
                                    vx: dir_sign * self.rng.range(24.0, 62.0),
                                    vy: self.rng.range(-26.0, 14.0),
                                    r: self.rng.range(1.1, 2.0),
                                    life: 0.85,
                                    color: hex_color("#f59e0b"),
                                });
                            }
                        }
                    }
                    ActorAction::ErisMadDogCombo => {
                        let wants = if progress > 0.72 {
                            3
                        } else if progress > 0.40 {
                            2
                        } else if progress > 0.09 {
                            1
                        } else {
                            0
                        };
                        if rt.shots_fired < wants {
                            rt.shots_fired = wants;
                            let burst_n = if wants == 3 { 8 } else { 5 };
                            for k in 0..burst_n {
                                let col = if k % 3 == 0 {
                                    hex_color("#fef08a")
                                } else if k % 2 == 0 {
                                    hex_color("#ef4444")
                                } else {
                                    hex_color("#fb923c")
                                };
                                self.sparks.push(Spark {
                                    x: cx + dir_sign * (10.0 + wants as f32 * 2.5),
                                    y: bottom_y - target_char_h * 0.48 + self.rng.range(-6.0, 6.0),
                                    vx: dir_sign * self.rng.range(24.0, 74.0),
                                    vy: self.rng.range(-34.0, 18.0),
                                    r: self.rng.range(1.0, 2.0),
                                    life: 0.78,
                                    color: col,
                                });
                            }
                        }
                    }
                    ActorAction::FrierenZoltraak => {
                        if progress > 0.36 && rt.shots_fired == 0 {
                            rt.shots_fired = 1;
                            self.projectiles.push(Projectile {
                                x: cx + dir_sign * 16.0,
                                y: bottom_y - target_char_h * 0.56,
                                vx: dir_sign * 185.0,
                                vy: 0.0,
                                r: 5.2,
                                life: 1.0,
                                age: 0.0,
                                color: hex_color("#93c5fd"),
                                kind: ProjKind::ZoltraakBeam,
                            });
                            for k in 0..7 {
                                self.sparks.push(Spark {
                                    x: cx + dir_sign * 15.0,
                                    y: bottom_y - target_char_h * 0.56 + self.rng.range(-5.0, 5.0),
                                    vx: dir_sign * self.rng.range(30.0, 78.0),
                                    vy: self.rng.range(-24.0, 24.0),
                                    r: self.rng.range(1.1, 2.0),
                                    life: 0.85,
                                    color: if k % 2 == 0 { Color::WHITE } else { hex_color("#93c5fd") },
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }

            // Render this character (Horizontal Headwind Struggle/Blow-Away OR Normal Showcase!)
            if hw_active || rt.hw_blown || rt.hw_offset_x.abs() > 0.4 || rt.hw_air_y > 0.2 {
                // Step headwind struggle & random gust blow-away physics!
                let max_air = (css_h - target_char_h * 0.65).clamp(8.0, 22.0);
                let min_off = 16.0 - cx;
                if hw_active {
                    rt.hw_gust_cd = (rt.hw_gust_cd - dt).max(0.0);
                    if !rt.hw_blown {
                        // Chance of sudden random gust blowing this character backward through the air!
                        let gust_rate = match self.combo_tier_hint {
                            3 => 0.58,
                            2 => 0.40,
                            1 => 0.24,
                            _ => 0.22,
                        };
                        if rt.hw_gust_cd <= 0.0
                            && blown_count < 2
                            && cx + rt.hw_offset_x > 34.0
                            && self.rng.f32() < dt * gust_rate * (0.6 + hw_strength * 0.7)
                        {
                            rt.hw_blown = true;
                            blown_count += 1;
                            rt.hw_vx = -self.rng.range(92.0, 152.0) * (0.72 + hw_strength * 0.45);
                            rt.hw_vy = self.rng.range(48.0, 72.0);
                            rt.hw_spin = -0.35;
                            rt.hw_gust_cd = self.rng.range(2.8, 5.2);
                            if settings.fx.particles && self.sparks.len() < 32 {
                                for _ in 0..4 {
                                    self.sparks.push(Spark {
                                        x: (cx + rt.hw_offset_x).clamp(14.0, css_w - 14.0),
                                        y: bottom_y - self.rng.range(4.0, 16.0),
                                        vx: -self.rng.range(36.0, 82.0),
                                        vy: self.rng.range(-26.0, -4.0),
                                        r: self.rng.range(1.1, 1.8),
                                        life: 0.75,
                                        color: spec.glow,
                                    });
                                }
                            }
                        } else {
                            // Trudge hard rightward into the headwind, fighting periodic mini gusts!
                            let gust_push = (self.global_clock * 2.1 + idx as f32 * 1.9).sin().max(0.0)
                                * hw_strength
                                * 24.0;
                            let trudge = if rt.hw_offset_x < -2.0 {
                                28.0 + eff_speed * 2.4
                            } else {
                                10.0
                            };
                            rt.hw_offset_x = (rt.hw_offset_x + (trudge - gust_push) * dt)
                                .clamp(min_off, 6.0);
                            rt.hw_spin *= 0.05_f32.powf(dt);
                            if settings.fx.particles
                                && self.sparks.len() < 30
                                && self.rng.f32() < dt * 4.0 * hw_strength
                            {
                                self.sparks.push(Spark {
                                    x: (cx + rt.hw_offset_x - 4.0).clamp(10.0, css_w - 10.0),
                                    y: bottom_y - self.rng.range(1.5, 5.0),
                                    vx: -self.rng.range(28.0, 62.0),
                                    vy: self.rng.range(-12.0, -2.0),
                                    r: 1.1,
                                    life: 0.55,
                                    color: if is_dark {
                                        Color::from_rgba8(226, 232, 240, 190)
                                    } else {
                                        Color::from_rgba8(100, 116, 139, 170)
                                    },
                                });
                            }
                        }
                    } else {
                        // Airborne & tumbling backward!
                        rt.hw_vy -= 178.0 * dt;
                        rt.hw_air_y += rt.hw_vy * dt;
                        if rt.hw_air_y > max_air {
                            rt.hw_air_y = max_air;
                            rt.hw_vy = rt.hw_vy.min(0.0);
                        }
                        rt.hw_offset_x += rt.hw_vx * dt;
                        rt.hw_vx *= 0.42_f32.powf(dt);
                        if rt.hw_offset_x < min_off {
                            rt.hw_offset_x = min_off;
                            rt.hw_vx = rt.hw_vx.abs() * 0.28;
                        }
                        rt.hw_spin -= dt * 11.2;
                        if rt.hw_air_y <= 0.0 {
                            rt.hw_air_y = 0.0;
                            rt.hw_vy = 0.0;
                            rt.hw_vx = 0.0;
                            rt.hw_spin = 0.0;
                            rt.hw_blown = false;
                            blown_count = blown_count.saturating_sub(1);
                            if settings.fx.particles && self.sparks.len() < 32 {
                                for _ in 0..3 {
                                    self.sparks.push(Spark {
                                        x: (cx + rt.hw_offset_x).clamp(12.0, css_w - 12.0),
                                        y: bottom_y - 2.0,
                                        vx: -self.rng.range(18.0, 42.0),
                                        vy: self.rng.range(-18.0, -6.0),
                                        r: 1.3,
                                        life: 0.65,
                                        color: Color::from_rgba8(203, 213, 225, 200),
                                    });
                                }
                            }
                        }
                    }
                } else {
                    // Calm recovery back to normal runway position once combo ends
                    rt.hw_blown = false;
                    rt.hw_air_y = (rt.hw_air_y - 90.0 * dt).max(0.0);
                    rt.hw_offset_x *= 0.06_f32.powf(dt);
                    rt.hw_spin *= 0.04_f32.powf(dt);
                    if rt.hw_offset_x.abs() < 0.3 {
                        rt.hw_offset_x = 0.0;
                    }
                }

                let draw_cx = (cx + rt.hw_offset_x).clamp(14.0, (css_w - 14.0).max(16.0));
                draw_headwind_actor(
                    &mut pixmap,
                    ss,
                    spec,
                    rt,
                    draw_cx,
                    bottom_y,
                    target_char_h,
                    hw_strength,
                    is_dark,
                );
            } else {
                let active_rt = draw_rt_override.as_ref().unwrap_or(rt);
                let active_override =
                    if self.mail_app_id == "feishu" || self.mail_app_id == "wechat" {
                        None
                    } else {
                        self.dynamic_app_icons
                            .get(&self.mail_app_id)
                            .map(|(pm, _)| pm)
                    };
                let icons = AppIconSet {
                    feishu: &self.feishu_icon,
                    wechat: &self.wechat_icon,
                    active_override,
                    active_app: self.mail_app_kind,
                    accent: hex_color(&self.mail_accent_hex),
                };
                draw_actor(
                    &mut pixmap,
                    ss,
                    spec,
                    active_rt,
                    cx,
                    bottom_y,
                    target_char_h,
                    flip,
                    settings.fx.run_anim,
                    is_dark,
                    compact,
                    icons,
                );
                if draw_rt_override.is_some() {
                    let bob = (self.global_clock * 2.4 + idx as f32).sin() * 1.4;
                    draw_circle_fill(
                        &mut pixmap,
                        ss,
                        cx + dir_sign * 9.0,
                        (bottom_y - target_char_h + 4.0 + bob).max(3.0),
                        1.6,
                        hex_color("#fbbf24"),
                    );
                }
            }

            // Spawn subtle footstep / battle / aura sparks
            if !compact && settings.fx.run_anim && settings.fx.particles && self.sparks.len() < 28 {
                let (should_spark, spark_col, sx, sy, vx, vy) = match rt.action {
                    ActorAction::Run | ActorAction::Sprint
                        if rt.phase.cos().abs() > 0.94 && self.rng.f32() < 0.24 =>
                    {
                        (true, spec.glow, cx - dir_sign * 6.0, bottom_y - 2.0, -dir_sign * 18.0, -10.0)
                    }
                    ActorAction::DashSlide if progress > 0.42 && self.rng.f32() < 0.38 => {
                        let dust = if is_dark { hex_color("#cbd5e1") } else { hex_color("#94a3b8") };
                        (true, dust, cx + dir_sign * 5.0, bottom_y - 1.5, dir_sign * 12.0, -14.0)
                    }
                    ActorAction::ErisMadDogCombo | ActorAction::ErisSwordOfLight
                        if self.rng.f32() < 0.35 =>
                    {
                        (
                            true,
                            hex_color("#fb7185"),
                            cx + dir_sign * self.rng.range(4.0, 14.0),
                            bottom_y - target_char_h * self.rng.range(0.25, 0.78),
                            dir_sign * self.rng.range(10.0, 35.0),
                            self.rng.range(-22.0, 8.0),
                        )
                    }
                    ActorAction::SylphyHealBloom if self.rng.f32() < 0.32 => (
                        true,
                        hex_color("#6ee7b7"),
                        cx + self.rng.range(-10.0, 10.0),
                        bottom_y - self.rng.range(2.0, target_char_h * 0.4),
                        self.rng.range(-4.0, 4.0),
                        -18.0,
                    ),
                    ActorAction::FrierenFlowerField if self.rng.f32() < 0.34 => {
                        let pick = (self.rng.next_u32() % 3) as u8;
                        let petal_col = match pick {
                            0 => hex_color("#f9a8d4"),
                            1 => hex_color("#fde68a"),
                            _ => hex_color("#93c5fd"),
                        };
                        (
                            true,
                            petal_col,
                            cx + self.rng.range(-12.0, 12.0),
                            bottom_y - self.rng.range(2.0, target_char_h * 0.45),
                            self.rng.range(-8.0, 8.0),
                            -14.0,
                        )
                    }
                    ActorAction::LanSnackFeast | ActorAction::LanHappyBounce
                        if self.rng.f32() < 0.30 =>
                    {
                        (
                            true,
                            hex_color("#fde047"),
                            cx + self.rng.range(-9.0, 9.0),
                            bottom_y - target_char_h * self.rng.range(0.45, 0.92),
                            self.rng.range(-10.0, 10.0),
                            -16.0,
                        )
                    }
                    ActorAction::LanPanicRun if self.rng.f32() < 0.42 => {
                        let dust = if is_dark { hex_color("#e2e8f0") } else { hex_color("#94a3b8") };
                        (
                            true,
                            dust,
                            cx - dir_sign * 7.0,
                            bottom_y - 2.0,
                            -dir_sign * self.rng.range(18.0, 36.0),
                            -self.rng.range(8.0, 18.0),
                        )
                    }
                    _ => (false, spec.glow, 0.0, 0.0, 0.0, 0.0),
                };
                if should_spark {
                    self.sparks.push(Spark {
                        x: sx,
                        y: sy,
                        vx,
                        vy,
                        r: self.rng.range(1.0, 1.7),
                        life: 1.0,
                        color: spark_col,
                    });
                }
            }
        }

        // Update & draw canonical projectiles (Wind Blades, Icicles, Stone Cannon + Mach rings)
        let mut i = self.projectiles.len();
        while i > 0 {
            i -= 1;
            let pr = &mut self.projectiles[i];
            pr.x += pr.vx * dt;
            pr.y += pr.vy * dt;
            pr.age += dt;
            pr.life -= dt * 1.15;
            if pr.life <= 0.0 || pr.x < 4.0 || pr.x > css_w - 4.0 {
                self.projectiles.remove(i);
                continue;
            }
            let alpha = (pr.life * 1.35).min(1.0);
            let dir = if pr.vx >= 0.0 { 1.0 } else { -1.0 };
            match pr.kind {
                ProjKind::WindBlade => {
                    // Crisp razor-tapered emerald-white crescent wind blade + slipstream wake
                    draw_tapered_lance(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 12.0,
                        pr.y,
                        pr.x + dir * 2.0,
                        pr.y,
                        1.4,
                        with_alpha(hex_color("#6ee7b7"), alpha * 0.55),
                    );
                    draw_tapered_crescent(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 4.2,
                        pr.y - pr.r * 1.25,
                        pr.x + dir * 6.5,
                        pr.y,
                        pr.x + dir * 2.2,
                        pr.y,
                        pr.x - dir * 4.2,
                        pr.y + pr.r * 1.25,
                        with_alpha(pr.color, alpha * 0.94),
                    );
                    draw_tapered_crescent(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 2.5,
                        pr.y - pr.r * 0.92,
                        pr.x + dir * 6.0,
                        pr.y,
                        pr.x + dir * 3.8,
                        pr.y,
                        pr.x - dir * 2.5,
                        pr.y + pr.r * 0.92,
                        with_alpha(Color::WHITE, alpha * 0.95),
                    );
                }
                ProjKind::Icicle => {
                    // Faceted crystalline ice lance + frosty slipstream wake
                    draw_tapered_lance(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 13.0,
                        pr.y,
                        pr.x - dir * 2.0,
                        pr.y,
                        1.3,
                        with_alpha(hex_color("#bae6fd"), alpha * 0.65),
                    );
                    let mut pb = PathBuilder::new();
                    pb.move_to(pr.x + dir * 8.2, pr.y);
                    pb.line_to(pr.x - dir * 0.8, pr.y - 2.9);
                    pb.line_to(pr.x - dir * 6.5, pr.y);
                    pb.line_to(pr.x - dir * 0.8, pr.y + 2.9);
                    pb.close();
                    fill_path(&mut pixmap, ss, &pb, with_alpha(pr.color, alpha * 0.94));
                    stroke_path(&mut pixmap, ss, &pb, 0.95, with_alpha(Color::WHITE, alpha * 0.95));
                    draw_line(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 3.8,
                        pr.y,
                        pr.x + dir * 6.2,
                        pr.y,
                        0.9,
                        with_alpha(Color::WHITE, alpha * 0.95),
                    );
                }
                ProjKind::StoneCannon => {
                    // Rifled high-velocity conical Stone Cannon + double white-gold Mach cones!
                    draw_tapered_lance(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 19.0,
                        pr.y,
                        pr.x,
                        pr.y,
                        2.5,
                        with_alpha(hex_color("#fbbf24"), alpha * 0.55),
                    );
                    for (off, rad_m, op) in [(4.5, 1.25, 0.85), (9.5, 1.65, 0.52)] {
                        draw_ellipse_stroke(
                            &mut pixmap,
                            ss,
                            pr.x - dir * off,
                            pr.y,
                            1.8,
                            pr.r * rad_m,
                            1.15,
                            with_alpha(Color::WHITE, alpha * op),
                        );
                    }
                    let mut pb = PathBuilder::new();
                    pb.move_to(pr.x + dir * (pr.r * 1.65), pr.y);
                    pb.line_to(pr.x - dir * (pr.r * 0.55), pr.y - pr.r * 0.85);
                    pb.line_to(pr.x - dir * (pr.r * 1.15), pr.y);
                    pb.line_to(pr.x - dir * (pr.r * 0.55), pr.y + pr.r * 0.85);
                    pb.close();
                    fill_path(&mut pixmap, ss, &pb, with_alpha(hex_color("#785233"), alpha));
                    stroke_path(&mut pixmap, ss, &pb, 1.1, with_alpha(hex_color("#f59e0b"), alpha * 0.95));
                    draw_line(
                        &mut pixmap,
                        ss,
                        pr.x - dir * (pr.r * 0.4),
                        pr.y - pr.r * 0.28,
                        pr.x + dir * (pr.r * 1.1),
                        pr.y,
                        1.0,
                        with_alpha(hex_color("#fde68a"), alpha * 0.9),
                    );
                }
                ProjKind::ZoltraakBeam => {
                    // Iconic Frieren Zoltraak: blazing luminous white-sky piercing lance + trailing mana rings!
                    draw_tapered_lance(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 28.0,
                        pr.y,
                        pr.x + dir * 10.0,
                        pr.y,
                        3.8,
                        with_alpha(hex_color("#60a5fa"), alpha * 0.52),
                    );
                    draw_tapered_lance(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 22.0,
                        pr.y,
                        pr.x + dir * 11.5,
                        pr.y,
                        2.1,
                        with_alpha(hex_color("#bae6fd"), alpha * 0.92),
                    );
                    draw_tapered_lance(
                        &mut pixmap,
                        ss,
                        pr.x - dir * 14.0,
                        pr.y,
                        pr.x + dir * 12.0,
                        pr.y,
                        1.1,
                        with_alpha(Color::WHITE, alpha),
                    );
                    for (off, rad_m, op) in [(6.0, 1.05, 0.85), (14.0, 1.45, 0.55)] {
                        draw_ellipse_stroke(
                            &mut pixmap,
                            ss,
                            pr.x - dir * off,
                            pr.y,
                            1.9,
                            pr.r * rad_m,
                            1.1,
                            with_alpha(hex_color("#e0f2fe"), alpha * op),
                        );
                    }
                    draw_4pt_star(
                        &mut pixmap,
                        ss,
                        pr.x + dir * 9.5,
                        pr.y,
                        4.2,
                        with_alpha(Color::WHITE, alpha),
                    );
                }
            }
        }

        // Update & draw sparks
        let mut j = self.sparks.len();
        while j > 0 {
            j -= 1;
            let sp = &mut self.sparks[j];
            sp.x += sp.vx * dt;
            sp.y += sp.vy * dt;
            sp.life -= dt * 2.2;
            if sp.life <= 0.0 {
                self.sparks.remove(j);
                continue;
            }
            draw_circle_fill(&mut pixmap, ss, sp.x, sp.y, sp.r, with_alpha(sp.color, sp.life * 0.8));
        }

        let img = pixmap_to_slint_image(&pixmap);
        self.scratch_pixmap = Some(pixmap);
        (img, css_w, css_h)
    }

    /// Logical size of the vertical side-edge wind-tunnel canvas (flush 70px width matching side-tube-w).
    pub fn compute_wind_tunnel_size(&self, settings: &AppSettings) -> (f32, f32) {
        let count = self.active_count(settings);
        if count == 0 {
            return (0.0, 0.0);
        }
        if self.custom_single_media.is_some() {
            return (70.0, 74.0);
        }
        let scale_extra = if settings.character_scale > 38 { 14.0 } else { 0.0 };
        let h = match count {
            1 => 104.0,
            2 => 136.0,
            3 => 160.0,
            4 => 184.0,
            _ => 204.0,
        } + scale_extra;
        (70.0, h)
    }

    /// Advances the dynamic bidirectional vertical wind-tunnel physics (cycling updraft / zero-G / downdraft
    /// with free-roaming independent crossing trajectories so vertical order continuously swaps) and renders
    /// a crisp 2× supersampled `slint::Image`.
    pub fn step_and_render_wind_tunnel(
        &mut self,
        dt: f32,
        settings: &AppSettings,
        cpu_pct: f32,
        is_dark: bool,
        is_left: bool,
    ) -> (Image, f32, f32) {
        let dt = dt.clamp(0.0, 0.05);
        let (css_w, css_h) = self.compute_wind_tunnel_size(settings);
        if css_w <= 1.0 || css_h <= 1.0 {
            return (Image::default(), 0.0, 0.0);
        }

        if let Some((_, ref frames)) = self.custom_single_media {
            if frames.len() > 1 && settings.fx.run_anim {
                self.single_frame_accum += dt;
                let cur_delay = frames[self.single_frame_idx].delay_sec.max(0.02);
                if self.single_frame_accum >= cur_delay {
                    self.single_frame_accum -= cur_delay;
                    self.single_frame_idx = (self.single_frame_idx + 1) % frames.len();
                }
            }
            let frame = &frames[self.single_frame_idx % frames.len()];
            return (pixmap_to_slint_image(&frame.pixmap), css_w, css_h);
        }

        let actors = self.collect_actors(settings);
        if actors.is_empty() {
            return (Image::default(), 0.0, 0.0);
        }

        let ss: f32 = 2.0;
        let pw = (css_w * ss).round().max(2.0) as u32;
        let ph = (css_h * ss).round().max(2.0) as u32;
        let mut pixmap = match self.wind_tunnel_pixmap.take() {
            Some(mut pm) if pm.width() == pw && pm.height() == ph => {
                pm.fill(Color::TRANSPARENT);
                pm
            }
            _ => match Pixmap::new(pw, ph) {
                Some(pm) => pm,
                None => return (Image::default(), css_w, css_h),
            },
        };

        let cpu_boost = if settings.cpu_reactive_speed {
            (cpu_pct / 100.0) * 0.45
        } else {
            0.0
        };
        let turbo = if settings.typing_rhythm_enabled {
            self.typing_intensity
                .max(if self.combo_tier_hint > 0 {
                    0.35 + self.combo_tier_hint as f32 * 0.22
                } else {
                    0.0
                })
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let speed_factor = (0.55 + settings.run_speed as f32 * 0.12 + cpu_boost + turbo * 0.95).clamp(0.5, 2.6);

        if settings.fx.run_anim {
            self.global_clock += dt * (2.6 + settings.run_speed as f32 * 0.65 + turbo * 3.2);
            self.wind_cycle_t = (self.wind_cycle_t + dt * (1.0 + turbo * 0.45)) % 11.2;
            let wind_target = if self.wind_cycle_t < 4.5 {
                1.0 // Strong updraft ↑
            } else if self.wind_cycle_t < 7.8 {
                0.06 // Zero-G serene free float ✦
            } else {
                -0.88 // Downdraft dive ↓
            };
            self.wind_dir += (wind_target - self.wind_dir) * (dt * 2.4).min(1.0);
        }

        let wind_accent = match self.combo_tier_hint {
            3 => hex_color("#38bdf8"),
            2 => hex_color("#f97316"),
            1 => hex_color("#10b981"),
            _ => {
                if self.wind_dir < -0.18 {
                    hex_color("#818cf8")
                } else {
                    hex_color("#38bdf8")
                }
            }
        };

        // 1. Silky smooth dual-end LinearGradient vent mist (zero banded stripes, zero double rails!)
        let vent_h = 54.0_f32.min(css_h * 0.36);
        if self.wind_dir > 0.14 {
            let alpha = (self.wind_dir * (0.20 + turbo * 0.18)).min(0.38) * if is_dark { 1.0 } else { 0.65 };
            fill_linear_gradient_rect(
                &mut pixmap,
                ss,
                0.0,
                css_h - vent_h,
                css_w,
                vent_h,
                css_w * 0.5,
                css_h,
                css_w * 0.5,
                css_h - vent_h,
                with_alpha(wind_accent, alpha),
                Color::TRANSPARENT,
            );
        } else if self.wind_dir < -0.14 {
            let alpha = (self.wind_dir.abs() * (0.20 + turbo * 0.18)).min(0.38) * if is_dark { 1.0 } else { 0.65 };
            fill_linear_gradient_rect(
                &mut pixmap,
                ss,
                0.0,
                0.0,
                css_w,
                vent_h,
                css_w * 0.5,
                0.0,
                css_w * 0.5,
                vent_h,
                with_alpha(wind_accent, alpha),
                Color::TRANSPARENT,
            );
        }

        // 2. Bidirectional vertical airflow streaks & zero-G air motes
        let wind_speed = self.wind_dir * (0.95 + turbo * 2.1 + cpu_boost);
        for s in &mut self.wind_streaks {
            if settings.fx.run_anim {
                let step = if wind_speed.abs() < 0.14 {
                    -0.14 * s.spd
                } else {
                    -wind_speed * s.spd
                };
                s.v += dt * step;
                if s.v < -0.10 {
                    s.v = 1.08;
                    s.u = self.rng.range(0.12, 0.88);
                } else if s.v > 1.10 {
                    s.v = -0.08;
                    s.u = self.rng.range(0.12, 0.88);
                }
            }
            let sx = s.u * css_w;
            let sy = s.v * css_h;
            let env = (s.v.clamp(0.0, 1.0) * std::f32::consts::PI).sin();
            let alpha = env * (0.20 + (wind_speed.abs() * 0.34).min(0.58)) * if is_dark { 1.0 } else { 0.72 };
            if s.is_dot || self.wind_dir.abs() < 0.20 {
                draw_circle_fill(&mut pixmap, ss, sx, sy, 1.35, with_alpha(wind_accent, alpha));
            } else {
                let sign = if self.wind_dir >= 0.0 { 1.0 } else { -1.0 };
                let seg = s.len * (0.65 + turbo * 0.65);
                draw_tapered_lance(
                    &mut pixmap,
                    ss,
                    sx,
                    sy + sign * seg,
                    sx,
                    sy,
                    0.85,
                    with_alpha(wind_accent, alpha),
                );
            }
        }

        // 3. Ensure runtimes exist & step free-roaming vertical crossing physics
        if self.mail_hold_event.is_some() {
            self.mail_sync_timer += dt;
        }
        let total = actors.len();
        let attentive_drag = self.gaze_target.map(|(_, _, att)| att).unwrap_or(false);
        for (idx, spec) in actors.iter().enumerate() {
            if !self.runtimes.contains_key(&spec.id) {
                let init_y = (0.16 + 0.68 * (idx as f32 + 0.5) / total.max(1) as f32).clamp(0.12, 0.88);
                let init_x = if idx % 2 == 0 { 0.34 } else { 0.66 };
                self.runtimes.insert(
                    spec.id.clone(),
                    ActorRuntime {
                        action: initial_action_for(spec.style),
                        timer: self.rng.range(0.0, 0.6),
                        duration: self.rng.range(2.4, 3.8),
                        phase: idx as f32 * 1.15,
                        patrol_x: 32.0,
                        patrol_dir: 1.0,
                        shots_fired: 0,
                        anim_frame_idx: 0,
                        anim_accum: 0.0,
                        event_locked: false,
                        wt_y: init_y,
                        wt_vy: self.rng.range(-0.22, 0.22),
                        wt_target_y: init_y,
                        wt_x: init_x,
                        wt_target_x: 1.0 - init_x,
                        wt_timer: self.rng.range(0.8, 2.2),
                        wt_spin: 0.0,
                        wt_flip: !is_left,
                        wt_event_fx: None,
                        hw_offset_x: 0.0,
                        hw_vx: 0.0,
                        hw_air_y: 0.0,
                        hw_vy: 0.0,
                        hw_spin: 0.0,
                        hw_blown: false,
                        hw_gust_cd: self.rng.range(0.8, 2.6),
                    },
                );
            }

            // Snapshot other actors' target altitudes BEFORE mutating this actor so new targets spread cleanly!
            let other_targets: Vec<f32> = actors
                .iter()
                .filter(|other| other.id != spec.id)
                .filter_map(|other| self.runtimes.get(&other.id).map(|r| r.wt_target_y))
                .collect();

            let rt = self.runtimes.get_mut(&spec.id).unwrap();
            if settings.fx.run_anim {
                rt.phase += dt * (4.4 + speed_factor * 2.6);
                rt.timer += dt;

                if let ActorVisual::Animated { frames } = &spec.visual {
                    if frames.len() > 1 {
                        rt.anim_accum += dt;
                        let delay = frames[rt.anim_frame_idx % frames.len()].delay_sec.max(0.02);
                        if rt.anim_accum >= delay {
                            rt.anim_accum -= delay;
                            rt.anim_frame_idx = (rt.anim_frame_idx + 1) % frames.len();
                        }
                    }
                }

                if let Some(hold_ev) = self.mail_hold_event {
                    rt.wt_event_fx = Some((hold_ev, 1.0));
                    rt.timer = self.mail_sync_timer;
                    let slot_y = (0.14 + 0.72 * (idx as f32 + 0.5) / total.max(1) as f32).clamp(0.10, 0.90);
                    rt.wt_target_y = slot_y;
                    rt.wt_target_x = 0.50;
                    rt.wt_flip = false;
                } else {
                    if let Some((ev, rem)) = rt.wt_event_fx {
                        let next_rem = rem - dt;
                        if next_rem <= 0.0 {
                            rt.wt_event_fx = None;
                        } else {
                            rt.wt_event_fx = Some((ev, next_rem));
                        }
                    }

                    if attentive_drag {
                        // Hover attentively in formation when user drags a file toward the side capsule
                        let slot_y = (0.14 + 0.72 * (idx as f32 + 0.5) / total.max(1) as f32).clamp(0.10, 0.90);
                        rt.wt_target_y = slot_y;
                        rt.wt_target_x = 0.50;
                    } else {
                    rt.wt_timer -= dt * (0.9 + turbo * 0.95);
                    if rt.wt_timer <= 0.0 {
                        rt.wt_timer = self.rng.range(1.6, 3.3);
                        // Pick the least-crowded altitude band far from current wt_y -> graceful spread + constant overtaking!
                        const BANDS: [f32; 4] = [0.12, 0.37, 0.63, 0.88];
                        let mut best_y = BANDS[idx % 4];
                        let mut best_score = -1.0_f32;
                        for &band in &BANDS {
                            let cand = (band + self.rng.range(-0.06, 0.06)).clamp(0.09, 0.91);
                            let move_dist = (cand - rt.wt_y).abs();
                            if move_dist < 0.18 {
                                continue;
                            }
                            let min_sep = other_targets
                                .iter()
                                .map(|&oy| (cand - oy).abs())
                                .fold(1.0_f32, f32::min);
                            let score = min_sep * 2.2 + move_dist * 0.45 + self.rng.range(0.0, 0.25);
                            if score > best_score {
                                best_score = score;
                                best_y = cand;
                            }
                        }
                        rt.wt_target_y = best_y;
                        let next_x = if rt.wt_x < 0.5 {
                            self.rng.range(0.56, 0.84)
                        } else {
                            self.rng.range(0.16, 0.44)
                        };
                        rt.wt_flip = next_x < rt.wt_x;
                        rt.wt_target_x = next_x;
                        if self.rng.f32() < (0.20 + turbo * 0.20) {
                            let dir = if self.rng.f32() < 0.5 { 1.0 } else { -1.0 };
                            rt.wt_spin = dir * std::f32::consts::TAU;
                        }
                    }
                }
                }

                let spring = 2.2 + speed_factor * 1.15 + idx as f32 * 0.14;
                let wind_bias = -self.wind_dir * 0.06;
                let desired_y = (rt.wt_target_y + wind_bias).clamp(0.08, 0.92);
                let ay = (desired_y - rt.wt_y) * spring;
                rt.wt_vy += ay * dt;
                rt.wt_vy *= 0.24_f32.powf(dt);
                rt.wt_y += rt.wt_vy * dt;
                if rt.wt_y < 0.08 {
                    rt.wt_y = 0.08;
                    rt.wt_vy = rt.wt_vy.abs() * 0.50;
                } else if rt.wt_y > 0.92 {
                    rt.wt_y = 0.92;
                    rt.wt_vy = -rt.wt_vy.abs() * 0.50;
                }
                rt.wt_x += (rt.wt_target_x - rt.wt_x) * (dt * 2.4).min(1.0);
                rt.wt_spin *= 0.07_f32.powf(dt);
                if rt.wt_spin.abs() < 0.015 {
                    rt.wt_spin = 0.0;
                }
            }
        }

        // Smooth 2D soft pairwise repulsion so the 4 characters fill the 66px tube gracefully & never clump!
        if settings.fx.run_anim && actors.len() > 1 {
            let ids: Vec<String> = actors.iter().map(|a| a.id.clone()).collect();
            let span_x = (css_w - 22.0).max(16.0);
            let span_y = (css_h - 32.0).max(40.0);
            for i in 0..ids.len() {
                for j in (i + 1)..ids.len() {
                    let (yi, xi) = self
                        .runtimes
                        .get(&ids[i])
                        .map(|r| (r.wt_y, r.wt_x))
                        .unwrap_or((0.5, 0.5));
                    let (yj, xj) = self
                        .runtimes
                        .get(&ids[j])
                        .map(|r| (r.wt_y, r.wt_x))
                        .unwrap_or((0.5, 0.5));
                    let dx_px = (xi - xj) * span_x;
                    let dy_px = (yi - yj) * span_y;
                    let dist = (dx_px * dx_px + dy_px * dy_px).sqrt();
                    let min_dist = 27.0_f32;
                    if dist < min_dist {
                        let overlap = (min_dist - dist) / min_dist;
                        let nx = if dist > 0.5 { dx_px / dist } else if i % 2 == 0 { -1.0 } else { 1.0 };
                        let ny = if dist > 0.5 { dy_px / dist } else { -1.0 };
                        let push_x = (nx * overlap * 1.15 * dt).clamp(-0.08, 0.08);
                        let push_y = (ny * overlap * 0.85 * dt).clamp(-0.05, 0.05);
                        if let Some(ri) = self.runtimes.get_mut(&ids[i]) {
                            ri.wt_x = (ri.wt_x + push_x).clamp(0.14, 0.86);
                            ri.wt_y = (ri.wt_y + push_y).clamp(0.08, 0.92);
                        }
                        if let Some(rj) = self.runtimes.get_mut(&ids[j]) {
                            rj.wt_x = (rj.wt_x - push_x).clamp(0.14, 0.86);
                            rj.wt_y = (rj.wt_y - push_y).clamp(0.08, 0.92);
                        }
                    }
                }
            }
        }

        // 4. Depth-sort by wt_x and draw all real sprites floating/flying in the wind tunnel!
        let draw_h = ((settings.character_scale as f32).clamp(28.0, 42.0) * 0.86).clamp(25.0, 34.0);
        let mut order: Vec<usize> = (0..actors.len()).collect();
        order.sort_by(|&a, &b| {
            let xa = self.runtimes.get(&actors[a].id).map(|r| r.wt_x).unwrap_or(0.5);
            let xb = self.runtimes.get(&actors[b].id).map(|r| r.wt_x).unwrap_or(0.5);
            xa.partial_cmp(&xb).unwrap_or(std::cmp::Ordering::Equal)
        });

        for idx in order {
            let spec = &actors[idx];
            let Some(rt) = self.runtimes.get(&spec.id) else {
                continue;
            };
            let cx = 14.0 + rt.wt_x * (css_w - 28.0).max(8.0);
            let cy = 18.0 + rt.wt_y * (css_h - 36.0).max(16.0);
            let mut flip = if self.mail_hold_event.is_some() {
                false
            } else {
                rt.wt_flip
            };
            if self.mail_hold_event.is_none() {
                if let Some((gx, _, _)) = self.gaze_target {
                    let dx = gx - cx;
                    if dx.abs() > 8.0 {
                        flip = dx < 0.0;
                    }
                }
            }
            let icons = AppIconSet {
                feishu: &self.feishu_icon,
                wechat: &self.wechat_icon,
                active_override: self.active_override_icon(),
                active_app: self.mail_app_kind,
                accent: hex_color(&self.mail_accent_hex),
            };
            draw_wind_tunnel_actor(
                &mut pixmap,
                ss,
                spec,
                rt,
                cx,
                cy,
                draw_h,
                flip,
                settings.fx.run_anim,
                settings.fx.particles,
                self.wind_dir,
                turbo,
                icons,
            );
        }

        let img = pixmap_to_slint_image(&pixmap);
        self.wind_tunnel_pixmap = Some(pixmap);
        (img, css_w, css_h)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_wind_tunnel_actor(
    pixmap: &mut Pixmap,
    ss: f32,
    spec: &ActorSpec,
    rt: &ActorRuntime,
    cx: f32,
    cy: f32,
    draw_h: f32,
    flip: bool,
    anim_on: bool,
    particles_on: bool,
    wind_dir: f32,
    turbo: f32,
    icons: AppIconSet<'_>,
) {
    let scale = draw_h / 31.0;

    // 1. Velocity-driven elemental slipstream trail behind soaring/diving character
    let vy_abs = rt.wt_vy.abs();
    if anim_on && (vy_abs > 0.04 || turbo > 0.25) {
        let trail_len = (vy_abs * 34.0 + turbo * 8.0).clamp(5.0, 26.0);
        let trail_dir = if vy_abs > 0.03 {
            -rt.wt_vy.signum()
        } else {
            wind_dir.signum()
        };
        let alpha = (vy_abs * 1.45 + turbo * 0.35).clamp(0.18, 0.72);
        draw_tapered_lance(
            pixmap,
            ss,
            cx,
            cy + trail_dir * trail_len,
            cx,
            cy,
            2.1 * scale,
            with_alpha(spec.glow, alpha * 0.78),
        );
        if particles_on && (vy_abs > 0.14 || turbo > 0.35) {
            draw_circle_fill(
                pixmap,
                ss,
                cx + (rt.phase * 1.7).sin() * 4.5,
                cy + trail_dir * (trail_len * 0.75),
                1.35,
                with_alpha(spec.glow, alpha * 0.85),
            );
        }
    }

    // Soft floating elemental aura halo when reacting to an event
    if let Some((ev, rem)) = rt.wt_event_fx {
        let env = (rem.min(1.0)).clamp(0.0, 1.0);
        match ev {
            ChibiEvent::DrinkWater => {
                let u = (rt.timer * 1.3).fract();
                draw_circle_stroke(
                    pixmap,
                    ss,
                    cx,
                    cy,
                    (10.0 + u * 8.0) * scale,
                    1.1,
                    with_alpha(hex_color("#38bdf8"), (1.0 - u) * env * 0.75),
                );
            }
            ChibiEvent::BigJson | ChibiEvent::PomodoroDone | ChibiEvent::StickyPinned => {
                draw_circle_stroke(
                    pixmap,
                    ss,
                    cx,
                    cy,
                    12.5 * scale,
                    1.2,
                    with_alpha(spec.glow, env * 0.65),
                );
            }
            _ => {}
        }
    }

    // 2. Real sprite body (articulated floating puppet legs + torso OR spritesheet OR animated GIF)
    let pitch = if anim_on {
        spec.upright_lean * 0.55 + (rt.wt_vy * 0.38).clamp(-0.34, 0.34) + rt.wt_spin
    } else {
        spec.upright_lean * 0.5
    };
    let flutter = if anim_on {
        (rt.phase * 0.85).sin() * (0.28 + turbo * 0.25)
    } else {
        0.0
    };
    let sx_signed = if flip { -1.0 } else { 1.0 };
    let base_y = cy + draw_h * 0.46;

    match &spec.visual {
        ActorVisual::Puppet { upper, full, .. } => {
            if anim_on && upper.is_some() {
                let up = upper.as_ref().unwrap();
                let aspect = up.pixmap.width() as f32 / up.pixmap.height().max(1) as f32;
                let draw_w = draw_h * aspect;
                let left_x = -draw_w * 0.5;
                let top_y = -draw_h + 1.0;
                let hip_x = left_x + draw_w * spec.hip_x;
                let hip_y = top_y + draw_h * spec.hip_y;

                // Weightless dangling & fluttering legs in mid-air!
                let kick_bias = (-rt.wt_vy * 0.55).clamp(-0.40, 0.45);
                let far_hip = -0.22 + flutter + kick_bias;
                let far_knee = 0.28 + (flutter.abs() * 0.45);
                let near_hip = 0.14 - flutter + kick_bias;
                let near_knee = 0.24 + (flutter.abs() * 0.40);

                draw_articulated_leg(
                    pixmap,
                    ss,
                    cx,
                    base_y,
                    sx_signed,
                    1.0,
                    hip_x - 1.1 * scale,
                    hip_y,
                    scale,
                    far_hip,
                    far_knee,
                    spec.far_leg,
                    spec.far_boot,
                    spec.style,
                );
                draw_articulated_leg(
                    pixmap,
                    ss,
                    cx,
                    base_y,
                    sx_signed,
                    1.0,
                    hip_x + 0.8 * scale,
                    hip_y,
                    scale,
                    near_hip,
                    near_knee,
                    spec.leg_color,
                    spec.boot,
                    spec.style,
                );

                let px_w = up.pixmap.width() as f32;
                let px_h = up.pixmap.height() as f32;
                let img_sx = draw_w / px_w;
                let img_sy = draw_h / px_h;
                let ts = Transform::from_translate(left_x - hip_x, top_y - hip_y)
                    .pre_scale(img_sx, img_sy)
                    .post_rotate(pitch.to_degrees())
                    .post_translate(hip_x, hip_y)
                    .post_scale(sx_signed, 1.0)
                    .post_translate(cx, base_y)
                    .post_scale(ss, ss);

                pixmap.draw_pixmap(
                    0,
                    0,
                    up.pixmap.as_ref(),
                    &PixmapPaint {
                        opacity: 1.0,
                        blend_mode: tiny_skia::BlendMode::SourceOver,
                        quality: FilterQuality::Bilinear,
                    },
                    ts,
                    None,
                );
            } else if let Some(sp) = full.as_ref().or(upper.as_ref()) {
                let aspect = sp.pixmap.width() as f32 / sp.pixmap.height().max(1) as f32;
                let draw_w = draw_h * aspect;
                draw_sprite_transformed(
                    pixmap,
                    ss,
                    &sp.pixmap,
                    cx,
                    cy,
                    draw_w,
                    draw_h,
                    sx_signed,
                    1.0,
                    pitch,
                );
            }
        }
        ActorVisual::SpriteSheet {
            sheet,
            frame_w,
            frame_h,
            fps,
            row_jump,
            ..
        } => {
            let (row, count) = *row_jump;
            let col = if anim_on && count > 1 {
                ((rt.timer * *fps) as u32) % count
            } else {
                0
            };
            let fw = (*frame_w).max(1);
            let fh = (*frame_h).max(1);
            if let Some(sub) = crop_pixmap(&sheet.pixmap, col * fw, row * fh, fw, fh) {
                let draw_w = draw_h * (fw as f32 / fh as f32);
                draw_sprite_transformed(pixmap, ss, &sub, cx, cy, draw_w, draw_h, sx_signed, 1.0, pitch);
            }
        }
        ActorVisual::Animated { frames } => {
            if !frames.is_empty() {
                let fr = &frames[rt.anim_frame_idx % frames.len()];
                let aspect = fr.pixmap.width() as f32 / fr.pixmap.height().max(1) as f32;
                let draw_w = draw_h * aspect;
                draw_sprite_transformed(
                    pixmap,
                    ss,
                    &fr.pixmap,
                    cx,
                    cy,
                    draw_w,
                    draw_h,
                    sx_signed,
                    1.0,
                    pitch * 0.4,
                );
            }
        }
    }

    // 3. Foreground Head-Pat heart / TypingBurst spark pops
    if let Some((ev, rem)) = rt.wt_event_fx {
        let env = (rem.min(1.0)).clamp(0.0, 1.0);
        if ev == ChibiEvent::HeadPat {
            draw_mini_heart(
                pixmap,
                ss,
                cx + 9.0 * scale,
                cy - draw_h * 0.42 - (1.8 - rem).max(0.0) * 3.5,
                2.8 * scale,
                with_alpha(hex_color("#fb7185"), env),
            );
        } else if ev == ChibiEvent::TypingBurst {
            draw_circle_fill(
                pixmap,
                ss,
                cx + (rt.phase * 2.1).cos() * 10.0,
                cy + (rt.phase * 2.1).sin() * 10.0,
                1.6,
                with_alpha(hex_color("#fbbf24"), env),
            );
        } else if ev == ChibiEvent::MailFeishu || ev == ChibiEvent::MailWeChat {
            let icon_pm = icons.for_app(if ev == ChibiEvent::MailWeChat {
                MsgAppKind::WeChat
            } else {
                icons.active_app
            });
            let bob = (rt.timer * 6.5).sin() * 2.2 * scale;
            draw_app_icon_prop(
                pixmap,
                ss,
                icon_pm,
                cx + 12.0 * scale,
                cy - draw_h * 0.25 + bob,
                11.5 * scale,
                (rt.timer * 4.0).sin() * 0.16,
                env,
            );
        } else if ev == ChibiEvent::MailVip {
            let pulse = 0.85 + 0.22 * (rt.timer * 14.0).sin().abs();
            draw_vip_exclaim_badge(
                pixmap,
                ss,
                cx,
                (cy - draw_h * 0.62).max(7.0),
                scale * pulse,
                env,
            );
            draw_app_icon_prop(
                pixmap,
                ss,
                icons.for_app(icons.active_app),
                cx + 12.0 * scale,
                cy - draw_h * 0.18,
                10.5 * scale,
                (rt.timer * 12.0).sin() * 0.18,
                env,
            );
        } else if ev == ChibiEvent::MailSpam {
            for k in 0..2 {
                let u = (rt.timer * 1.15 + k as f32 * 0.5).fract();
                let ex = cx + ((k as f32 * 2.7 + rt.timer * 3.5).sin()) * 11.0 * scale;
                let ey = cy - draw_h * 0.75 + u * draw_h * 1.45;
                draw_app_icon_prop(
                    pixmap,
                    ss,
                    icons.for_app(icons.active_app),
                    ex,
                    ey,
                    9.5 * scale,
                    rt.timer * 5.0 + k as f32,
                    (1.0 - (u - 0.5).abs() * 1.8).clamp(0.0, 1.0) * env,
                );
            }
            draw_4pt_star(
                pixmap,
                ss,
                cx + (rt.timer * 7.0).cos() * 8.0 * scale,
                (cy - draw_h * 0.54).max(5.0),
                2.4 * scale,
                with_alpha(hex_color("#fde047"), env),
            );
        } else if ev == ChibiEvent::MailReplySent {
            let u = ((2.2 - rem) / 2.2).clamp(0.0, 1.0);
            let ey = (cy - draw_h * 0.2 - u * 48.0).max(4.0);
            draw_app_icon_prop(
                pixmap,
                ss,
                icons.for_app(icons.active_app),
                cx + (u * 6.0).sin() * 5.0,
                ey,
                11.0 * scale,
                -0.25,
                (1.0 - u * 0.85).clamp(0.0, 1.0),
            );
        }
    }
}

fn preview_action_for(spec: &PreviewSpec, actor_id: &str) -> Option<(ActorAction, f32)> {
    match spec {
        PreviewSpec::AllAction(act, dur) => Some((*act, *dur)),
        PreviewSpec::AllSignature => Some(match actor_id {
            "builtin:sylphy" => (ActorAction::SylphyHealBloom, 3.0),
            "builtin:roxy" => (ActorAction::RoxyCumulonimbus, 3.0),
            "builtin:rudeus" => (ActorAction::RudeusStoneCannon, 2.8),
            "builtin:eris" => (ActorAction::ErisSwordOfLight, 2.6),
            "builtin:frieren" => (ActorAction::FrierenZoltraak, 2.8),
            "builtin:lanyangyang" => (ActorAction::LanNapCloud, 3.2),
            _ => (ActorAction::Sprint, 2.6),
        }),
        PreviewSpec::ActorExclusive(target_id, act, dur) => {
            if actor_id == target_id {
                Some((*act, *dur))
            } else {
                None
            }
        }
    }
}

fn initial_action_for(style: LoreStyle) -> ActorAction {
    match style {
        LoreStyle::Sylphy => ActorAction::SylphyWindGlide,
        LoreStyle::Roxy => ActorAction::RoxyCumulonimbus,
        LoreStyle::Rudeus => ActorAction::RudeusStoneCannon,
        LoreStyle::Eris => ActorAction::ErisSwordOfLight,
        LoreStyle::Frieren => ActorAction::FrierenFlowerField,
        LoreStyle::LanYangyang => ActorAction::LanHappyBounce,
        LoreStyle::GenericSword => ActorAction::ErisMadDogCombo,
        LoreStyle::GenericMage => ActorAction::RoxyChantCircle,
        LoreStyle::GenericGeneral => ActorAction::Run,
    }
}

fn pick_next_action(style: LoreStyle, prev: ActorAction, rng: &mut Rng) -> (ActorAction, f32) {
    let mut pool: Vec<(ActorAction, f32, f32, f32)> = vec![
        (ActorAction::Run, 16.0, 2.4, 3.8),
        (ActorAction::Sprint, 7.0, 1.6, 2.5),
        (ActorAction::Hop, 7.0, 1.6, 2.4),
        (ActorAction::Wave, 6.0, 2.0, 3.0),
        (ActorAction::PeekLook, 6.0, 2.0, 3.0),
        (ActorAction::DashSlide, 5.0, 1.5, 2.1),
        (ActorAction::SitRest, 4.0, 2.4, 3.6),
    ];

    match style {
        LoreStyle::Sylphy => {
            pool.extend_from_slice(&[
                (ActorAction::SylphyWindGlide, 16.0, 2.4, 3.5),
                (ActorAction::SylphyHealBloom, 14.0, 2.4, 3.4),
                (ActorAction::SylphySilentBarrier, 14.0, 2.4, 3.4),
                (ActorAction::SylphyWindBlade, 15.0, 2.0, 2.8),
            ]);
        }
        LoreStyle::Roxy => {
            pool.extend_from_slice(&[
                (ActorAction::RoxyCumulonimbus, 18.0, 2.8, 3.8),
                (ActorAction::RoxyIcicleBarrage, 16.0, 2.2, 3.0),
                (ActorAction::RoxyChantCircle, 14.0, 2.6, 3.6),
                (ActorAction::RoxyHatBlink, 12.0, 2.2, 3.2),
            ]);
        }
        LoreStyle::Rudeus => {
            pool.extend_from_slice(&[
                (ActorAction::RudeusStoneCannon, 18.0, 2.0, 2.8),
                (ActorAction::RudeusQuagmire, 15.0, 2.5, 3.5),
                (ActorAction::RudeusForesightEye, 15.0, 2.0, 2.8),
                (ActorAction::RudeusEarthPillar, 13.0, 2.0, 2.8),
            ]);
        }
        LoreStyle::Eris => {
            pool.extend_from_slice(&[
                (ActorAction::ErisSwordOfLight, 19.0, 1.9, 2.6),
                (ActorAction::ErisMadDogCombo, 17.0, 2.0, 2.8),
                (ActorAction::ErisToukiBurst, 14.0, 2.2, 3.0),
                (ActorAction::ErisFierceTsundere, 12.0, 1.8, 2.5),
            ]);
        }
        LoreStyle::Frieren => {
            pool.extend_from_slice(&[
                (ActorAction::FrierenZoltraak, 18.0, 2.2, 3.0),
                (ActorAction::FrierenFlowerField, 16.0, 2.6, 3.6),
                (ActorAction::FrierenMimic, 14.0, 2.4, 3.2),
                (ActorAction::FrierenSleepy, 14.0, 2.6, 3.6),
            ]);
        }
        LoreStyle::LanYangyang => {
            pool.extend_from_slice(&[
                (ActorAction::LanNapCloud, 17.0, 2.6, 3.6),
                (ActorAction::LanSnackFeast, 17.0, 2.4, 3.2),
                (ActorAction::LanPanicRun, 14.0, 2.0, 2.8),
                (ActorAction::LanHappyBounce, 15.0, 2.0, 2.8),
            ]);
        }
        LoreStyle::GenericSword => {
            pool.extend_from_slice(&[
                (ActorAction::ErisSwordOfLight, 16.0, 1.9, 2.6),
                (ActorAction::ErisMadDogCombo, 16.0, 2.0, 2.8),
                (ActorAction::ErisToukiBurst, 13.0, 2.2, 3.0),
            ]);
        }
        LoreStyle::GenericMage => {
            pool.extend_from_slice(&[
                (ActorAction::RoxyChantCircle, 16.0, 2.5, 3.5),
                (ActorAction::SylphyWindGlide, 14.0, 2.4, 3.4),
                (ActorAction::RoxyIcicleBarrage, 14.0, 2.2, 3.0),
            ]);
        }
        LoreStyle::GenericGeneral => {}
    }

    let total_w: f32 = pool
        .iter()
        .map(|(a, w, _, _)| if *a == prev { w * 0.2 } else { *w })
        .sum();
    let mut r = rng.f32() * total_w;
    for (act, w, min_d, max_d) in &pool {
        let ew = if *act == prev { w * 0.2 } else { *w };
        r -= ew;
        if r <= 0.0 {
            return (*act, rng.range(*min_d, *max_d));
        }
    }
    (ActorAction::Run, 3.0)
}

#[allow(clippy::too_many_arguments)]
fn draw_actor(
    pixmap: &mut Pixmap,
    ss: f32,
    spec: &ActorSpec,
    rt: &ActorRuntime,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    flip: bool,
    anim_on: bool,
    is_dark: bool,
    compact: bool,
    icons: AppIconSet<'_>,
) {
    let scale = draw_h / 31.0;
    let progress = (rt.timer / rt.duration.max(0.1)).clamp(0.0, 1.0);
    let action = rt.action;

    let mut jump_y: f32 = 0.0;
    let mut squat_drop: f32 = 0.0;
    let mut lunge_x: f32 = 0.0;
    let mut scale_x: f32 = 1.0;
    let mut scale_y: f32 = 1.0;
    let mut lean: f32 = 0.0;
    let mut far_hip: f32 = -0.10;
    let mut far_knee: f32 = 0.06;
    let mut near_hip: f32 = 0.12;
    let mut near_knee: f32 = 0.06;
    let mut look_flip_override: Option<bool> = None;
    let mut pillar_h: f32 = 0.0;

    if anim_on {
        match action {
            ActorAction::Run => {
                let s = rt.phase.sin();
                let s2 = (rt.phase + std::f32::consts::PI).sin();
                jump_y = (rt.phase * 2.0).sin().abs() * 2.1 * scale;
                lean = s * 0.035;
                far_hip = s2 * 0.72;
                far_knee = (-s2).max(0.0) * 0.74 + 0.12;
                near_hip = s * 0.72;
                near_knee = (-s).max(0.0) * 0.74 + 0.12;
            }
            ActorAction::Sprint => {
                let s = rt.phase.sin();
                let s2 = (rt.phase + std::f32::consts::PI).sin();
                jump_y = (rt.phase * 2.0).sin().abs() * 3.0 * scale;
                lean = 0.06 + s * 0.04;
                scale_x = 1.04;
                scale_y = 0.96;
                far_hip = s2 * 0.92;
                far_knee = (-s2).max(0.0) * 0.92 + 0.18;
                near_hip = s * 0.92;
                near_knee = (-s).max(0.0) * 0.92 + 0.18;
            }
            ActorAction::Hop => {
                let cyc = (progress * 2.0).fract();
                if cyc < 0.20 {
                    let k = cyc / 0.20;
                    scale_y = 1.0 - 0.14 * k;
                    scale_x = 1.0 + 0.12 * k;
                    squat_drop = 2.0 * k * scale;
                    far_hip = -0.35 * k;
                    far_knee = 0.72 * k;
                    near_hip = 0.35 * k;
                    near_knee = 0.72 * k;
                } else if cyc < 0.80 {
                    let u = (cyc - 0.20) / 0.60;
                    let arc = 4.0 * u * (1.0 - u);
                    jump_y = arc * 8.4 * scale;
                    scale_y = 1.0 + 0.08 * arc;
                    scale_x = 1.0 - 0.06 * arc;
                    far_hip = -0.45 * arc;
                    far_knee = 0.85 * arc;
                    near_hip = 0.50 * arc;
                    near_knee = 0.85 * arc;
                } else {
                    let k = 1.0 - (cyc - 0.80) / 0.20;
                    scale_y = 1.0 - 0.10 * k;
                    scale_x = 1.0 + 0.09 * k;
                }
            }
            ActorAction::PeekLook => {
                let look_left = (0.28..0.70).contains(&progress);
                look_flip_override = Some(if look_left { !flip } else { flip });
                let crouch = (progress * std::f32::consts::PI).sin();
                squat_drop = 1.6 * crouch * scale;
                lean = 0.07 * crouch + (rt.timer * 4.0).sin() * 0.04;
                scale_y = 1.0 - 0.03 * crouch;
                far_hip = -0.14;
                far_knee = 0.22;
                near_hip = 0.14;
                near_knee = 0.22;
            }
            ActorAction::DashSlide => {
                if progress < 0.38 {
                    let u = progress / 0.38;
                    let s = rt.phase.sin();
                    let s2 = (rt.phase + std::f32::consts::PI).sin();
                    jump_y = (rt.phase * 2.0).sin().abs() * 2.4 * scale;
                    lunge_x = -2.5 * (1.0 - u) * scale + 3.5 * u * scale;
                    lean = 0.12;
                    scale_x = 1.06;
                    scale_y = 0.94;
                    far_hip = s2 * 0.95;
                    far_knee = 0.55;
                    near_hip = s * 0.95;
                    near_knee = 0.55;
                } else {
                    let k = ((progress - 0.38) / 0.62).min(1.0);
                    let slide = (1.0 - (k * 0.9).powi(2)).max(0.0);
                    lunge_x = (3.5 + (1.0 - (1.0 - k).powi(2)) * 6.5) * scale * (1.0 - (k - 0.72).max(0.0) / 0.28);
                    lean = -0.34 * slide;
                    squat_drop = 3.6 * slide * scale;
                    scale_y = 1.0 - 0.10 * slide;
                    scale_x = 1.0 + 0.12 * slide;
                    far_hip = -0.58 * slide;
                    far_knee = 0.95 * slide;
                    near_hip = 0.88 * slide;
                    near_knee = 0.18;
                }
            }
            ActorAction::SitRest => {
                let k = if progress < 0.16 {
                    progress / 0.16
                } else if progress > 0.84 {
                    (1.0 - progress) / 0.16
                } else {
                    1.0
                };
                let breathe = (rt.timer * 2.6).sin();
                let drop_fac = if spec.style == LoreStyle::LanYangyang { 2.4 } else { 4.6 };
                squat_drop = drop_fac * k * scale;
                scale_y = 1.0 - 0.08 * k + breathe * 0.03;
                scale_x = 1.0 + 0.08 * k - breathe * 0.02;
                lean = -0.02 * k + breathe * 0.025;
                far_hip = 0.72 * k;
                far_knee = 1.05 * k;
                near_hip = 0.80 * k;
                near_knee = 1.00 * k;
            }
            ActorAction::DrinkWater => {
                // Joyful cheerful hydrate bounce!
                let cyc = (progress * 3.0).fract();
                let arc = (cyc * std::f32::consts::PI).sin();
                jump_y = arc * 5.2 * scale;
                scale_y = 1.0 + arc * 0.06;
                scale_x = 1.0 - arc * 0.04;
                lean = (rt.timer * 5.0).sin() * 0.08;
                far_hip = -0.22 * arc;
                near_hip = 0.26 * arc;
            }
            ActorAction::MailCarryFeishu | ActorAction::MailCarryWeChat => {
                // Cheerful mail-delivery rhythmic hop + curious leaning wave!
                let cyc = (progress * 4.0).fract();
                let arc = (cyc * std::f32::consts::PI).sin();
                jump_y = arc * 5.6 * scale;
                scale_y = 1.0 + arc * 0.06;
                scale_x = 1.0 - arc * 0.04;
                lean = (rt.timer * 6.2).sin() * 0.11;
                lunge_x = (rt.timer * 3.1).sin() * 1.8 * scale;
                far_hip = -0.26 * arc;
                near_hip = 0.30 * arc;
            }
            ActorAction::MailVipShock => {
                // Full-squad synchronized "cat-startled" high jump with splayed legs + squash landing!
                let cyc = (progress * 3.0).fract();
                if cyc < 0.14 {
                    let s = cyc / 0.14;
                    squat_drop = 2.6 * s * scale;
                    scale_y = 1.0 - 0.14 * s;
                    scale_x = 1.0 + 0.14 * s;
                } else if cyc < 0.72 {
                    let air = (cyc - 0.14) / 0.58;
                    let arc = (air * std::f32::consts::PI).sin();
                    jump_y = arc * 9.8 * scale;
                    scale_y = 1.0 + 0.09 * arc;
                    scale_x = 1.0 - 0.07 * arc;
                    lean = (rt.timer * 18.0).sin() * 0.14;
                    far_hip = -0.52 * arc;
                    far_knee = 0.25 * arc;
                    near_hip = 0.56 * arc;
                    near_knee = 0.22 * arc;
                } else {
                    let land = (cyc - 0.72) / 0.28;
                    let sq = (land * std::f32::consts::PI).sin();
                    squat_drop = 2.8 * sq * scale;
                    scale_y = 1.0 - 0.12 * sq;
                    scale_x = 1.0 + 0.12 * sq;
                }
            }
            ActorAction::MailSpamDodge => {
                // Hilarious panic side-to-side dodging & dizzy tumbling under falling envelope rain!
                let dodge = (rt.timer * 10.5).sin();
                let duck = (rt.timer * 7.2).cos().abs();
                lunge_x = dodge * 5.4 * scale;
                squat_drop = duck * 3.4 * scale;
                jump_y = (1.0 - duck) * 3.2 * scale;
                // Comic dizzy wobble + synchronized full-squad 360° tumble!
                let dizzy_spin = if (0.36..=0.72).contains(&progress) {
                    let sp = (progress - 0.36) / 0.36;
                    sp * std::f32::consts::TAU
                } else {
                    dodge * 0.30
                };
                lean = dizzy_spin;
                scale_y = 1.0 - duck * 0.08;
                scale_x = 1.0 + duck * 0.08;
                far_hip = dodge * 0.45;
                near_hip = -dodge * 0.45;
                far_knee = 0.35;
                near_knee = 0.35;
            }
            ActorAction::MailThrowReply => {
                // Wind-up lean back -> energetic forward toss hop -> joyful wave!
                if progress < 0.28 {
                    let k = progress / 0.28;
                    lean = -0.26 * k;
                    lunge_x = -2.8 * k * scale;
                    squat_drop = 1.6 * k * scale;
                } else if progress < 0.58 {
                    let k = (progress - 0.28) / 0.30;
                    let arc = (k * std::f32::consts::PI).sin();
                    lean = 0.24 * arc;
                    lunge_x = 4.8 * arc * scale;
                    jump_y = 6.2 * arc * scale;
                    far_hip = -0.35 * arc;
                    near_hip = 0.42 * arc;
                } else {
                    let k = (progress - 0.58) / 0.42;
                    let hop = (k * std::f32::consts::PI * 2.0).sin().abs();
                    jump_y = hop * 3.2 * scale;
                    lean = (rt.timer * 8.0).sin() * 0.08;
                }
            }
            // === SYLPHIETTE (FITZ) ===
            ActorAction::SylphyWindGlide => {
                let env = (progress * std::f32::consts::PI).sin().powf(0.45);
                jump_y = (7.2 + (rt.timer * 4.2).sin() * 1.9) * env * scale;
                lean = 0.04 * env + (rt.timer * 2.6).sin() * 0.035;
                let dangle = (rt.timer * 3.8).sin() * 0.16;
                far_hip = -0.22 + dangle;
                far_knee = 0.24;
                near_hip = -0.05 - dangle;
                near_knee = 0.18;
            }
            ActorAction::SylphyHealBloom => {
                let breathe = (rt.timer * 3.0).sin();
                jump_y = (1.6 + breathe.abs() * 1.2) * scale;
                scale_y = 1.0 + breathe * 0.028;
                lean = breathe * 0.025;
                far_hip = -0.08;
                near_hip = 0.10;
            }
            ActorAction::SylphySilentBarrier => {
                // Composed upright Fitz bodyguard protective stance
                let pulse = (rt.timer * 5.0).sin();
                lean = 0.0;
                scale_y = 0.99 + pulse * 0.014;
                far_hip = -0.18;
                far_knee = 0.14;
                near_hip = 0.22;
                near_knee = 0.12;
            }
            ActorAction::SylphyWindBlade => {
                let flick = (rt.timer * 8.5).sin().max(0.0);
                lean = 0.05 * flick;
                lunge_x = 2.8 * flick * scale;
                jump_y = (1.5 + flick * 1.6) * scale;
                far_hip = -0.18;
                near_hip = 0.24;
            }
            // === ROXY MIGURDIA ===
            ActorAction::RoxyCumulonimbus => {
                // Raises staff toward storm cloud -> slight recoil on lightning strike
                let strike = (0.58..=0.72).contains(&progress);
                jump_y = (if strike { 2.8 } else { 1.0 + (rt.timer * 3.5).sin().abs() * 0.9 }) * scale;
                lean = if strike { -0.08 } else { -0.02 };
                scale_y = if strike { 1.04 } else { 1.0 };
                far_hip = -0.12;
                near_hip = 0.14;
            }
            ActorAction::RoxyIcicleBarrage => {
                let pulse = ((progress * 3.0).fract() * std::f32::consts::PI).sin();
                lean = 0.02 - pulse * 0.08;
                lunge_x = -pulse * 1.8 * scale;
                far_hip = -0.18;
                near_hip = 0.22;
            }
            ActorAction::RoxyChantCircle => {
                // Formal composed upright chanting posture
                let sway = (rt.timer * 2.8).sin();
                jump_y = (1.2 + sway.abs() * 0.9) * scale;
                lean = sway * 0.025;
                far_hip = -0.10;
                near_hip = 0.10;
            }
            ActorAction::RoxyHatBlink => {
                // Petite hat-adjust tilt & deadpan stillness
                let dip = if (0.15..0.42).contains(&progress) {
                    ((progress - 0.15) / 0.27 * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                lean = -0.05 * dip;
                scale_y = 1.0 - 0.04 * dip;
                scale_x = 1.0 + 0.025 * dip;
                far_hip = -0.06;
                near_hip = 0.08;
            }
            // === RUDEUS GREYRAT ===
            ActorAction::RudeusStoneCannon => {
                // Compact sniper stance -> sharp recoil kickback when Stone Cannon fires!
                if progress < 0.44 {
                    let c = progress / 0.44;
                    lean = 0.04 * c;
                    squat_drop = 1.4 * c * scale;
                    scale_y = 1.0 - 0.04 * c;
                } else {
                    let r = (1.0 - ((progress - 0.44) / 0.35).min(1.0)).powi(2);
                    lean = -0.18 * r;
                    lunge_x = -4.5 * r * scale;
                    jump_y = 1.5 * r * scale;
                }
                far_hip = -0.26;
                far_knee = 0.24;
                near_hip = 0.30;
                near_knee = 0.20;
            }
            ActorAction::RudeusQuagmire => {
                // Upright ground-tap cast stance
                let tap = if progress < 0.30 {
                    (progress / 0.30 * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                lean = 0.10 * tap;
                squat_drop = 1.8 * tap * scale;
                far_hip = -0.16;
                near_hip = 0.20;
            }
            ActorAction::RudeusForesightEye => {
                // Demon Eye flash (0..0.42) -> slick evasive back-hop (0.42..0.85)!
                if progress > 0.42 && progress < 0.85 {
                    let u = (progress - 0.42) / 0.43;
                    let arc = 4.0 * u * (1.0 - u);
                    jump_y = arc * 8.2 * scale;
                    lunge_x = -arc * 7.5 * scale;
                    lean = -0.14 * arc;
                    far_hip = -0.45 * arc;
                    far_knee = 0.80 * arc;
                    near_hip = 0.48 * arc;
                    near_knee = 0.72 * arc;
                }
            }
            ActorAction::RudeusEarthPillar => {
                // Stone pillar bursts under feet -> Rudeus rides it up and leaps cleanly inside headroom!
                if progress < 0.42 {
                    let u = (progress / 0.42).powf(0.55);
                    pillar_h = u * 7.8 * scale;
                    jump_y = pillar_h;
                } else if progress < 0.82 {
                    let u = (progress - 0.42) / 0.40;
                    pillar_h = (1.0 - u * 0.88) * 7.8 * scale;
                    jump_y = (7.8 + 4.0 * u * (1.0 - u) * 3.2 - u * 7.8).max(0.0) * scale;
                    far_hip = -0.34;
                    far_knee = 0.58;
                    near_hip = 0.38;
                    near_knee = 0.58;
                }
            }
            // === ERIS BOREAS GREYRAT (ZERO MAGIC!) ===
            ActorAction::ErisSwordOfLight => {
                // Deep low Iaido draw crouch (0..0.42) -> supersonic flash dash (0.42..0.60) -> sharp follow-through!
                if progress < 0.42 {
                    let c = (progress / 0.42).min(1.0);
                    squat_drop = 3.8 * c * scale;
                    scale_y = 1.0 - 0.14 * c;
                    scale_x = 1.0 + 0.12 * c;
                    lean = 0.16 * c;
                    far_hip = -0.58 * c;
                    far_knee = 0.92 * c;
                    near_hip = 0.56 * c;
                    near_knee = 0.68 * c;
                } else if progress < 0.64 {
                    let u = (progress - 0.42) / 0.22;
                    lunge_x = (u * 11.0).min(11.0) * scale;
                    lean = 0.24 * (1.0 - u * 0.4);
                    scale_x = 1.14;
                    scale_y = 0.90;
                    jump_y = 2.6 * (1.0 - u) * scale;
                    far_hip = -0.78;
                    far_knee = 0.25;
                    near_hip = 0.82;
                    near_knee = 0.38;
                } else {
                    let rec = (progress - 0.64) / 0.36;
                    lunge_x = 11.0 * (1.0 - rec) * scale;
                    lean = 0.10 * (1.0 - rec);
                    far_hip = -0.40 * (1.0 - rec);
                    near_hip = 0.45 * (1.0 - rec);
                }
            }
            ActorAction::ErisMadDogCombo => {
                // Explosive 3-beat Mad Dog sword rush: low dash up-slash -> airborne overhead slam -> flash X-cross finisher!
                let beat_idx = ((progress * 3.0).floor() as i32).clamp(0, 2);
                let beat = (progress * 3.0).fract();
                match beat_idx {
                    0 => {
                        // Beat 0: crouch wind-up -> rapid forward lunge & upward rising slash
                        if beat < 0.22 {
                            let w = beat / 0.22;
                            lunge_x = -4.2 * w * scale;
                            squat_drop = 2.4 * w * scale;
                            scale_y = 1.0 - 0.08 * w;
                            scale_x = 1.0 + 0.07 * w;
                            lean = 0.06 * w;
                        } else {
                            let u = (beat - 0.22) / 0.78;
                            let burst = (u * 2.4).min(1.0);
                            let arc = (u * std::f32::consts::PI).sin();
                            lunge_x = (-4.2 + burst * 10.6) * scale;
                            jump_y = arc * 4.8 * scale;
                            lean = -0.14 * (1.0 - u * 0.45);
                            scale_x = 1.0 + 0.09 * arc;
                            scale_y = 1.0 - 0.06 * arc;
                        }
                    }
                    1 => {
                        // Beat 1: high airborne leap -> fierce downward overhead cleave slam!
                        let arc = (beat * std::f32::consts::PI).sin();
                        let slam = ((beat - 0.35) / 0.65).clamp(0.0, 1.0);
                        lunge_x = (6.4 + slam * 4.4) * scale;
                        jump_y = if beat < 0.52 {
                            (beat / 0.52 * std::f32::consts::PI * 0.85).sin() * 7.8 * scale
                        } else {
                            (1.0 - (beat - 0.52) / 0.48) * 2.0 * scale
                        };
                        squat_drop = if beat > 0.56 {
                            ((1.0 - (beat - 0.56) / 0.44).max(0.0)) * 2.2 * scale
                        } else {
                            0.0
                        };
                        lean = -0.10 + slam * 0.18;
                        scale_x = 1.0 + 0.08 * arc;
                        scale_y = 1.0 - 0.06 * arc;
                    }
                    _ => {
                        // Beat 2: brief gather -> blazing flash-through X-cross finisher!
                        if beat < 0.18 {
                            let w = beat / 0.18;
                            lunge_x = (10.8 - 6.8 * w) * scale;
                            squat_drop = 2.6 * w * scale;
                            scale_y = 1.0 - 0.10 * w;
                            scale_x = 1.0 + 0.08 * w;
                            lean = 0.08 * w;
                        } else if beat < 0.62 {
                            let u = (beat - 0.18) / 0.44;
                            let dash = 1.0 - (1.0 - u).powi(3);
                            lunge_x = (4.0 + dash * 11.2) * scale;
                            jump_y = (1.0 - u) * 2.4 * scale;
                            scale_x = 1.15 - 0.08 * u;
                            scale_y = 0.89 + 0.06 * u;
                            lean = 0.10 * (1.0 - u * 0.4);
                        } else {
                            let rec = (beat - 0.62) / 0.38;
                            lunge_x = 15.2 * (1.0 - rec) * scale;
                            lean = 0.06 * (1.0 - rec);
                        }
                    }
                }
                let stride = (beat * std::f32::consts::PI).sin();
                far_hip = -0.62 * stride;
                far_knee = 0.38;
                near_hip = 0.68 * stride;
                near_knee = 0.34;
            }
            ActorAction::ErisToukiBurst => {
                // Fierce upright grounded warrior battle-aura surge!
                let vib = (rt.timer * 24.0).sin();
                squat_drop = 1.6 * scale;
                lean = 0.02 + vib * 0.022;
                scale_y = 0.96 + (rt.timer * 9.0).sin() * 0.028;
                scale_x = 1.04;
                far_hip = -0.34;
                far_knee = 0.38;
                near_hip = 0.38;
                near_knee = 0.34;
            }
            ActorAction::ErisFierceTsundere => {
                // Classic fiery Eris double-stomp & proud upright hmph!
                let stomp = ((progress * 2.0).fract() * std::f32::consts::PI).sin();
                jump_y = stomp * 3.4 * scale;
                lean = -0.06 + stomp * 0.08;
                scale_y = 1.0 - 0.05 * (1.0 - stomp);
                far_hip = -0.16;
                near_hip = 0.28 * stomp;
                near_knee = 0.45 * stomp;
            }
            // === FRIEREN (GREAT MAGE OF BEYOND JOURNEY'S END) ===
            ActorAction::FrierenZoltraak => {
                // Calm levitating cast stance -> crisp crisp mana-lance recoil!
                let hover = (rt.timer * 3.8).sin();
                if progress < 0.36 {
                    let c = (progress / 0.36).clamp(0.0, 1.0);
                    jump_y = (2.4 + c * 2.2 + hover * 0.8) * scale;
                    lean = -0.03 + c * 0.06;
                    scale_y = 1.0 + 0.03 * c;
                } else {
                    let rec = (1.0 - ((progress - 0.36) / 0.34).min(1.0)).powi(2);
                    jump_y = (3.4 + hover * 0.9) * scale;
                    lean = -0.14 * rec;
                    lunge_x = -3.2 * rec * scale;
                }
                far_hip = -0.16;
                far_knee = 0.18;
                near_hip = 0.14;
                near_knee = 0.16;
            }
            ActorAction::FrierenFlowerField => {
                // Serene contented sway as a pastel meadow blooms around her!
                let sway = (rt.timer * 2.8).sin();
                jump_y = (1.4 + sway.abs() * 1.1) * scale;
                lean = sway * 0.05;
                scale_y = 1.0 + sway.abs() * 0.025;
                far_hip = -0.10;
                near_hip = 0.12;
            }
            ActorAction::FrierenMimic => {
                // Iconic "It's dark! It's scary!" mimic bite — leaning forward & kicking legs frantically!
                let kick = (rt.timer * 18.0).sin();
                let tug = (rt.timer * 11.0).sin();
                lunge_x = (3.4 + tug * 1.4) * scale;
                jump_y = (2.2 + kick.abs() * 1.4) * scale;
                lean = 0.24 + tug * 0.07;
                scale_x = 1.04;
                scale_y = 0.96;
                far_hip = -0.65 + kick * 0.55;
                far_knee = 0.45 + (-kick).max(0.0) * 0.5;
                near_hip = -0.65 - kick * 0.55;
                near_knee = 0.45 + kick.max(0.0) * 0.5;
            }
            ActorAction::FrierenSleepy => {
                // Oversleeping thousand-year elf drowsy slouch & gentle head-nod
                let k = if progress < 0.15 {
                    progress / 0.15
                } else if progress > 0.85 {
                    (1.0 - progress) / 0.15
                } else {
                    1.0
                };
                let nod = (rt.timer * 2.1).sin();
                squat_drop = 4.2 * k * scale;
                scale_y = 1.0 - 0.07 * k + nod * 0.025;
                scale_x = 1.0 + 0.07 * k - nod * 0.02;
                lean = 0.06 * k + nod * 0.06;
                far_hip = 0.68 * k;
                far_knee = 1.02 * k;
                near_hip = 0.74 * k;
                near_knee = 0.96 * k;
            }
            // === LAN YANGYANG (LAZY SHEEP OF GOAT VILLAGE) ===
            ActorAction::LanNapCloud => {
                // Drifting lazily atop a fluffy cloud cushion!
                let env = (progress * std::f32::consts::PI).sin().powf(0.35);
                let bob = (rt.timer * 2.5).sin();
                jump_y = (5.4 + bob * 1.5) * env * scale;
                lean = -0.10 * env + bob * 0.035;
                scale_y = 1.0 - 0.03 * env + bob * 0.025;
                scale_x = 1.0 + 0.04 * env;
                far_hip = -0.18 + bob * 0.12;
                far_knee = 0.42;
                near_hip = 0.22 - bob * 0.12;
                near_knee = 0.42;
            }
            ActorAction::LanSnackFeast => {
                // Happy nom-nom bouncing while feasting on grass cake & lollipop!
                let chomp = (rt.timer * 8.4).sin().abs();
                let wiggle = (rt.timer * 4.2).sin();
                jump_y = chomp * 3.8 * scale;
                scale_y = 1.0 + chomp * 0.07 - (1.0 - chomp) * 0.05;
                scale_x = 1.0 - chomp * 0.05 + (1.0 - chomp) * 0.06;
                lean = wiggle * 0.09;
                far_hip = -0.22 * chomp;
                near_hip = 0.28 * chomp;
            }
            ActorAction::LanPanicRun => {
                // "Wolffy is coming!" frantic high-speed comic cartoon panic sprint!
                let s = rt.phase.sin();
                let s2 = (rt.phase + std::f32::consts::PI).sin();
                jump_y = (rt.phase * 2.0).sin().abs() * 3.8 * scale;
                lean = 0.16 + (rt.timer * 22.0).sin() * 0.05;
                scale_x = 1.08;
                scale_y = 0.93;
                far_hip = s2 * 1.05;
                far_knee = (-s2).max(0.0) * 1.0 + 0.22;
                near_hip = s * 1.05;
                near_knee = (-s).max(0.0) * 1.0 + 0.22;
            }
            ActorAction::LanHappyBounce => {
                // Super buoyant ice-cream swirl joy hops with snappy squash-and-stretch!
                let cyc = (progress * 3.0).fract();
                if cyc < 0.18 {
                    let k = cyc / 0.18;
                    squat_drop = 2.4 * k * scale;
                    scale_y = 1.0 - 0.16 * k;
                    scale_x = 1.0 + 0.15 * k;
                } else if cyc < 0.82 {
                    let u = (cyc - 0.18) / 0.64;
                    let arc = 4.0 * u * (1.0 - u);
                    jump_y = arc * 10.2 * scale;
                    scale_y = 1.0 + 0.11 * arc;
                    scale_x = 1.0 - 0.08 * arc;
                    lean = (u - 0.5) * 0.16;
                    far_hip = -0.48 * arc;
                    far_knee = 0.78 * arc;
                    near_hip = 0.52 * arc;
                    near_knee = 0.78 * arc;
                } else {
                    let k = 1.0 - (cyc - 0.82) / 0.18;
                    squat_drop = 2.0 * k * scale;
                    scale_y = 1.0 - 0.12 * k;
                    scale_x = 1.0 + 0.11 * k;
                }
            }
            ActorAction::Wave => {
                let w = (rt.timer * 5.2).sin();
                let bounce = (rt.timer * 5.2).sin().abs();
                jump_y = bounce * 2.0 * scale;
                scale_y = 1.0 + bounce * 0.04;
                scale_x = 1.0 - bounce * 0.02;
                lean = w * 0.08;
                far_hip = -0.10;
                near_hip = 0.12 + w.max(0.0) * 0.16;
            }
        }
    }

    // Apply upright posture compensation so forward-pitched base running sprites stand tall & straight!
    let upright_factor = match action {
        ActorAction::Sprint | ActorAction::DashSlide | ActorAction::LanPanicRun => 0.18,
        ActorAction::Run | ActorAction::SylphyWindGlide => 0.52,
        ActorAction::ErisSwordOfLight | ActorAction::FrierenMimic => 0.30,
        ActorAction::ErisMadDogCombo => 0.32,
        _ => 1.0,
    };
    let final_lean = if anim_on {
        lean + spec.upright_lean * upright_factor
    } else {
        spec.upright_lean * 0.65
    };

    let base_flip = look_flip_override.unwrap_or(flip);
    let dir_sign = if base_flip { -1.0 } else { 1.0 };
    let draw_x = cx + dir_sign * lunge_x;

    // 1. Ground shadow (or Quagmire / Earth Pillar beneath!)
    if !compact && anim_on && action == ActorAction::RudeusQuagmire {
        draw_quagmire_fx(pixmap, ss, draw_x + dir_sign * 10.0, bottom_y, draw_h, progress, rt.timer);
    }
    if !compact && anim_on && pillar_h > 0.5 {
        draw_earth_pillar(pixmap, ss, draw_x, bottom_y, pillar_h, scale);
    }

    let shadow_s = (1.0 - jump_y / (18.0 * scale)).clamp(0.45, 1.0);
    let shadow_col = if is_dark {
        Color::from_rgba8(0, 0, 0, 110)
    } else {
        Color::from_rgba8(0, 0, 0, 38)
    };
    draw_ellipse_fill(pixmap, ss, draw_x, bottom_y, 8.2 * scale * shadow_s, 1.5 * shadow_s, shadow_col);

    // 2. Background character-specific FX (behind character body)
    if anim_on && !compact {
        match action {
            ActorAction::SylphyWindGlide => {
                draw_sylphy_wind_glide_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::SylphyHealBloom => {
                draw_sylphy_heal_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::RoxyChantCircle => {
                draw_roxy_magic_circle(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::ErisToukiBurst => {
                draw_eris_touki_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::ErisSwordOfLight if (0.40..=0.86).contains(&progress) => {
                draw_eris_sword_of_light_trail_bg(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign);
            }
            ActorAction::FrierenZoltraak => {
                draw_frieren_zoltraak_bg_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer, dir_sign);
            }
            ActorAction::FrierenFlowerField => {
                draw_frieren_flower_field_bg_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer);
            }
            ActorAction::FrierenSleepy => {
                draw_frieren_sleepy_bg_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::LanNapCloud => {
                draw_lan_nap_cloud_bg_fx(pixmap, ss, draw_x, bottom_y - jump_y * 0.72, draw_h, rt.timer);
            }
            ActorAction::LanPanicRun => {
                draw_lan_panic_run_bg_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign, is_dark);
            }
            ActorAction::Sprint => {
                // Crisp tapered aerodynamic speed-lances trailing behind!
                let col_main = if is_dark {
                    Color::from_rgba8(255, 255, 255, 130)
                } else {
                    Color::from_rgba8(51, 65, 85, 90)
                };
                for k in 0..3 {
                    let ly = bottom_y - draw_h * (0.26 + k as f32 * 0.23);
                    let shift = ((rt.timer * 56.0 + k as f32 * 7.5) % 10.0) * scale;
                    let lx = draw_x - dir_sign * (8.0 * scale + shift);
                    draw_tapered_lance(
                        pixmap,
                        ss,
                        lx - dir_sign * 13.0 * scale,
                        ly,
                        lx,
                        ly,
                        1.15 * scale,
                        if k == 1 { with_alpha(spec.glow, 0.78) } else { col_main },
                    );
                }
            }
            ActorAction::DashSlide if progress >= 0.36 => {
                draw_dash_slide_bg_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign, spec.glow);
            }
            ActorAction::SitRest => {
                // Soft warm resting aura cushion beneath seated character
                draw_ellipse_fill(
                    pixmap,
                    ss,
                    draw_x,
                    bottom_y - 0.5,
                    11.5 * scale,
                    2.6 * scale,
                    with_alpha(spec.glow, 0.16),
                );
            }
            ActorAction::DrinkWater => {
                // Refreshing expanding sky-blue water ripple rings beneath feet
                let u1 = (rt.timer * 1.1).fract();
                let u2 = (rt.timer * 1.1 + 0.5).fract();
                for u in [u1, u2] {
                    draw_ellipse_stroke(
                        pixmap,
                        ss,
                        draw_x,
                        bottom_y - 0.6,
                        (7.0 + u * 10.0) * scale,
                        (1.8 + u * 2.2) * scale,
                        1.1,
                        with_alpha(hex_color("#38bdf8"), (1.0 - u) * 0.72),
                    );
                }
            }
            ActorAction::MailVipShock => {
                let u1 = (rt.timer * 1.8).fract();
                let u2 = (rt.timer * 1.8 + 0.5).fract();
                for u in [u1, u2] {
                    draw_ellipse_stroke(
                        pixmap,
                        ss,
                        draw_x,
                        bottom_y - 0.6,
                        (6.5 + u * 12.5) * scale,
                        (1.6 + u * 2.6) * scale,
                        1.25,
                        with_alpha(hex_color("#fb7185"), (1.0 - u) * 0.82),
                    );
                }
            }
            ActorAction::RudeusForesightEye if (0.42..=0.86).contains(&progress) => {
                // Translucent emerald time-dodge afterimage where Rudeus stood before evading!
                let fade = (1.0 - ((progress - 0.42) / 0.44).clamp(0.0, 1.0)) * 0.42;
                if let ActorVisual::Puppet { full, upper, .. } = &spec.visual {
                    if let Some(sp) = full.as_ref().or(upper.as_ref()) {
                        let aspect = sp.pixmap.width() as f32 / sp.pixmap.height().max(1) as f32;
                        let draw_w = draw_h * aspect;
                        draw_sprite_transformed_opacity(
                            pixmap,
                            ss,
                            &sp.pixmap,
                            cx,
                            bottom_y - draw_h * 0.5,
                            draw_w,
                            draw_h,
                            if base_flip { -1.0 } else { 1.0 },
                            1.0,
                            0.0,
                            fade,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    // 3. Character body (articulated legs + upper torso OR action pose OR spritesheet OR animated GIF)
    match &spec.visual {
        ActorVisual::Puppet { upper, full, action_pose } => {
            let ref_sp = upper.as_ref().or(full.as_ref());
            if let Some(rsp) = ref_sp {
                let aspect = rsp.pixmap.width() as f32 / rsp.pixmap.height().max(1) as f32;
                let draw_w = draw_h * aspect;
                let base_y = bottom_y - jump_y + squat_drop;
                let sx_signed = if base_flip { -scale_x } else { scale_x };

                let use_slash_pose = anim_on
                    && !compact
                    && action_pose.is_some()
                    && (action == ActorAction::ErisMadDogCombo
                        || (action == ActorAction::ErisSwordOfLight && (0.36..=0.90).contains(&progress)));

                if use_slash_pose {
                    let pose = action_pose.as_ref().unwrap();
                    let pose_aspect = pose.pixmap.width() as f32 / pose.pixmap.height().max(1) as f32;
                    let pose_w = draw_h * pose_aspect;
                    // Supersonic speed afterimage ghosts during Sword of Light & Mad Dog 3-hit rush!
                    if action == ActorAction::ErisSwordOfLight && (0.40..=0.72).contains(&progress) {
                        let ghost_fade = 1.0 - ((progress - 0.40) / 0.32).clamp(0.0, 1.0);
                        draw_sprite_transformed_opacity(
                            pixmap,
                            ss,
                            &pose.pixmap,
                            draw_x - dir_sign * 13.0 * scale,
                            base_y - draw_h * 0.5,
                            pose_w,
                            draw_h,
                            sx_signed,
                            scale_y,
                            final_lean,
                            0.18 * ghost_fade,
                        );
                        draw_sprite_transformed_opacity(
                            pixmap,
                            ss,
                            &pose.pixmap,
                            draw_x - dir_sign * 6.5 * scale,
                            base_y - draw_h * 0.5,
                            pose_w,
                            draw_h,
                            sx_signed,
                            scale_y,
                            final_lean,
                            0.34 * ghost_fade,
                        );
                    } else if action == ActorAction::ErisMadDogCombo {
                        let beat_idx = ((progress * 3.0).floor() as i32).clamp(0, 2);
                        let beat_t = (progress * 3.0).fract();
                        let ghost_a = if beat_idx == 2 {
                            if (0.18..=0.74).contains(&beat_t) {
                                1.0 - ((beat_t - 0.18) / 0.56).clamp(0.0, 1.0)
                            } else {
                                0.0
                            }
                        } else if (0.20..=0.75).contains(&beat_t) {
                            (1.0 - ((beat_t - 0.20) / 0.55).clamp(0.0, 1.0)) * 0.8
                        } else {
                            0.0
                        };
                        if ghost_a > 0.04 {
                            draw_sprite_transformed_opacity(
                                pixmap,
                                ss,
                                &pose.pixmap,
                                draw_x - dir_sign * 6.5 * scale,
                                base_y - draw_h * 0.5 + if beat_idx == 1 { -2.5 * scale } else { 0.0 },
                                pose_w,
                                draw_h,
                                sx_signed,
                                scale_y,
                                final_lean,
                                0.34 * ghost_a,
                            );
                            if beat_idx == 2 {
                                draw_sprite_transformed_opacity(
                                    pixmap,
                                    ss,
                                    &pose.pixmap,
                                    draw_x - dir_sign * 13.0 * scale,
                                    base_y - draw_h * 0.5,
                                    pose_w,
                                    draw_h,
                                    sx_signed,
                                    scale_y,
                                    final_lean,
                                    0.20 * ghost_a,
                                );
                            }
                        }
                    }
                    draw_sprite_transformed(
                        pixmap,
                        ss,
                        &pose.pixmap,
                        draw_x,
                        base_y - draw_h * 0.5,
                        pose_w,
                        draw_h,
                        sx_signed,
                        scale_y,
                        final_lean,
                    );
                } else if !anim_on || upper.is_none() {
                    let img = full.as_ref().or(upper.as_ref()).unwrap();
                    draw_sprite_transformed(
                        pixmap,
                        ss,
                        &img.pixmap,
                        draw_x,
                        base_y - draw_h * 0.5,
                        draw_w,
                        draw_h,
                        sx_signed,
                        scale_y,
                        if anim_on { final_lean } else { spec.upright_lean * 0.5 },
                    );
                } else {
                    let up = upper.as_ref().unwrap();
                    let left_x = -draw_w * 0.5;
                    let top_y = -draw_h + 1.0;
                    let hip_x = left_x + draw_w * spec.hip_x;
                    let hip_y = top_y + draw_h * spec.hip_y;

                    // Articulated far & near legs
                    draw_articulated_leg(
                        pixmap,
                        ss,
                        draw_x,
                        base_y,
                        sx_signed,
                        scale_y,
                        hip_x - 1.2 * scale,
                        hip_y,
                        scale,
                        far_hip,
                        far_knee,
                        spec.far_leg,
                        spec.far_boot,
                        spec.style,
                    );
                    draw_articulated_leg(
                        pixmap,
                        ss,
                        draw_x,
                        base_y,
                        sx_signed,
                        scale_y,
                        hip_x + 0.8 * scale,
                        hip_y,
                        scale,
                        near_hip,
                        near_knee,
                        spec.leg_color,
                        spec.boot,
                        spec.style,
                    );

                    // Upper body pivoted smoothly around hip
                    let px_w = up.pixmap.width() as f32;
                    let px_h = up.pixmap.height() as f32;
                    let img_sx = draw_w / px_w;
                    let img_sy = draw_h / px_h;

                    let ts = Transform::from_translate(left_x - hip_x, top_y - hip_y)
                        .pre_scale(img_sx, img_sy)
                        .post_rotate(final_lean.to_degrees())
                        .post_translate(hip_x, hip_y)
                        .post_scale(sx_signed, scale_y)
                        .post_translate(draw_x, base_y)
                        .post_scale(ss, ss);

                    pixmap.draw_pixmap(
                        0,
                        0,
                        up.pixmap.as_ref(),
                        &PixmapPaint {
                            opacity: 1.0,
                            blend_mode: tiny_skia::BlendMode::SourceOver,
                            quality: FilterQuality::Bilinear,
                        },
                        ts,
                        None,
                    );
                }
            }
        }
        ActorVisual::SpriteSheet {
            sheet,
            frame_w,
            frame_h,
            fps,
            row_run,
            row_idle,
            row_jump,
            row_cast,
        } => {
            let (row, count) = match action {
                ActorAction::Hop | ActorAction::RudeusEarthPillar | ActorAction::LanHappyBounce => *row_jump,
                ActorAction::Wave
                | ActorAction::SitRest
                | ActorAction::RoxyHatBlink
                | ActorAction::FrierenSleepy
                | ActorAction::LanNapCloud => *row_idle,
                ActorAction::Run
                | ActorAction::Sprint
                | ActorAction::DashSlide
                | ActorAction::LanPanicRun => *row_run,
                _ => *row_cast,
            };
            let col = if anim_on && count > 1 {
                ((rt.timer * *fps) as u32) % count
            } else {
                0
            };
            let fw = (*frame_w).max(1);
            let fh = (*frame_h).max(1);
            if let Some(sub) = crop_pixmap(&sheet.pixmap, col * fw, row * fh, fw, fh) {
                let draw_w = draw_h * (fw as f32 / fh as f32);
                draw_sprite_transformed(
                    pixmap,
                    ss,
                    &sub,
                    draw_x,
                    bottom_y - jump_y + squat_drop - draw_h * 0.5,
                    draw_w,
                    draw_h,
                    if base_flip { -scale_x } else { scale_x },
                    scale_y,
                    lean,
                );
            }
        }
        ActorVisual::Animated { frames } => {
            if !frames.is_empty() {
                let fr = &frames[rt.anim_frame_idx % frames.len()];
                let aspect = fr.pixmap.width() as f32 / fr.pixmap.height().max(1) as f32;
                let draw_w = draw_h * aspect;
                draw_sprite_transformed(
                    pixmap,
                    ss,
                    &fr.pixmap,
                    draw_x,
                    bottom_y - jump_y + squat_drop - draw_h * 0.5,
                    draw_w,
                    draw_h,
                    if base_flip { -scale_x } else { scale_x },
                    scale_y,
                    0.0,
                );
            }
        }
    }

    // 4. Foreground canonical signature FX (drawn crisp ON TOP of character!)
    if anim_on && !compact {
        match action {
            ActorAction::Hop => {
                draw_hop_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, spec.glow);
            }
            ActorAction::Wave => {
                draw_wave_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign, spec.glow);
            }
            ActorAction::PeekLook => {
                draw_peek_question_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign, spec.glow);
            }
            ActorAction::DashSlide if progress >= 0.36 => {
                draw_dash_slide_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign);
            }
            ActorAction::DrinkWater => {
                draw_drink_water_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::MailCarryFeishu => {
                draw_mail_carry_fx(pixmap, ss, icons.for_app(MsgAppKind::Feishu), draw_x, bottom_y, draw_h, rt.timer, dir_sign, icons.accent);
            }
            ActorAction::MailCarryWeChat => {
                draw_mail_carry_fx(pixmap, ss, icons.for_app(MsgAppKind::WeChat), draw_x, bottom_y, draw_h, rt.timer, dir_sign, icons.accent);
            }
            ActorAction::MailVipShock => {
                draw_mail_vip_shock_fx(pixmap, ss, icons.for_app(icons.active_app), draw_x, bottom_y - jump_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::MailSpamDodge => {
                draw_mail_spam_dodge_fx(pixmap, ss, icons.for_app(icons.active_app), draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::MailThrowReply => {
                draw_mail_throw_reply_fx(pixmap, ss, icons.for_app(icons.active_app), draw_x, bottom_y, draw_h, progress, dir_sign);
            }
            ActorAction::SylphyWindGlide => {
                draw_sylphy_wind_glide_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::SylphyHealBloom => {
                draw_sylphy_heal_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::SylphySilentBarrier => {
                draw_sylphy_barrier_fx(pixmap, ss, draw_x, bottom_y - draw_h * 0.48, draw_h * 0.56, rt.timer);
            }
            ActorAction::SylphyWindBlade => {
                // Crisp swirling emerald muzzle vortex right in front of staff on shot beats
                let pulse = ((progress * 3.0).fract() * std::f32::consts::PI).sin();
                draw_ellipse_stroke(
                    pixmap,
                    ss,
                    draw_x + dir_sign * 13.0 * scale,
                    bottom_y - draw_h * 0.52,
                    2.2 * scale,
                    (4.5 + pulse * 2.5) * scale,
                    1.25,
                    with_alpha(hex_color("#34d399"), 0.45 + pulse * 0.5),
                );
            }
            ActorAction::RoxyCumulonimbus => {
                draw_roxy_cumulonimbus_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer, dir_sign);
            }
            ActorAction::RoxyChantCircle => {
                draw_roxy_magic_circle_fg(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::RoxyIcicleBarrage => {
                draw_roxy_icicle_sigil_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::RoxyHatBlink => {
                draw_roxy_hat_blink_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign);
            }
            ActorAction::RudeusStoneCannon => {
                draw_rudeus_stone_cannon_charge_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer, dir_sign);
            }
            ActorAction::RudeusForesightEye => {
                draw_rudeus_foresight_eye_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer, dir_sign);
            }
            ActorAction::ErisSwordOfLight => {
                draw_eris_sword_of_light_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign);
            }
            ActorAction::ErisMadDogCombo => {
                draw_eris_maddog_combo_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign);
            }
            ActorAction::ErisToukiBurst => {
                draw_eris_touki_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer);
            }
            ActorAction::ErisFierceTsundere => {
                draw_eris_tsundere_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign);
            }
            ActorAction::FrierenZoltraak => {
                draw_frieren_zoltraak_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer, dir_sign);
            }
            ActorAction::FrierenFlowerField => {
                draw_frieren_flower_field_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer);
            }
            ActorAction::FrierenMimic => {
                draw_frieren_mimic_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::FrierenSleepy => {
                draw_frieren_sleepy_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer, dir_sign);
            }
            ActorAction::LanNapCloud => {
                draw_lan_nap_cloud_fg_fx(pixmap, ss, draw_x, bottom_y - jump_y, draw_h, progress, rt.timer, dir_sign);
            }
            ActorAction::LanSnackFeast => {
                draw_lan_snack_feast_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::LanPanicRun => {
                draw_lan_panic_run_fg_fx(pixmap, ss, draw_x, bottom_y, draw_h, rt.timer, dir_sign);
            }
            ActorAction::LanHappyBounce => {
                draw_lan_happy_bounce_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, rt.timer);
            }
            ActorAction::SitRest => {
                draw_sit_zzz_fx(pixmap, ss, draw_x, bottom_y, draw_h, progress, dir_sign, spec.glow);
            }
            _ => {}
        }
    }
}

/* ================= CANONICAL MUSHOKU TENSEI FX DRAWERS ================= */

/// Draws a crisp tapered flame tongue rising from (base_x, base_y) with sway & pointed tip.
#[allow(clippy::too_many_arguments)]
fn draw_flame_tongue(
    pixmap: &mut Pixmap,
    ss: f32,
    base_x: f32,
    base_y: f32,
    half_w: f32,
    height: f32,
    sway: f32,
    color: Color,
) {
    if height <= 0.6 || half_w <= 0.25 {
        return;
    }
    let tip_x = base_x + sway;
    let tip_y = base_y - height;
    let mut pb = PathBuilder::new();
    pb.move_to(base_x - half_w, base_y);
    pb.quad_to(
        base_x - half_w * 0.95 + sway * 0.35,
        base_y - height * 0.55,
        tip_x,
        tip_y,
    );
    pb.quad_to(
        base_x + half_w * 0.95 + sway * 0.35,
        base_y - height * 0.55,
        base_x + half_w,
        base_y,
    );
    pb.close();
    fill_path(pixmap, ss, &pb, color);
}

fn draw_4pt_star(pixmap: &mut Pixmap, ss: f32, cx: f32, cy: f32, r: f32, color: Color) {
    if r <= 0.4 {
        return;
    }
    draw_tapered_lance(pixmap, ss, cx - r, cy, cx + r, cy, r * 0.24, color);
    draw_tapered_lance(pixmap, ss, cx, cy - r, cx, cy + r, r * 0.24, color);
}

fn draw_hop_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    glow: Color,
) {
    let scale = draw_h / 31.0;
    let cyc = (progress * 2.0).fract();
    if cyc < 0.24 || cyc > 0.76 {
        let u = if cyc < 0.24 { cyc / 0.24 } else { (cyc - 0.76) / 0.24 };
        draw_ellipse_stroke(
            pixmap,
            ss,
            cx,
            bottom_y - 0.4,
            (6.0 + u * 8.5) * scale,
            (1.4 + u * 1.4) * scale,
            1.05,
            with_alpha(glow, (1.0 - u) * 0.8),
        );
    } else {
        let u = (cyc - 0.24) / 0.52;
        let a = (u * std::f32::consts::PI).sin();
        draw_4pt_star(pixmap, ss, cx - 10.5 * scale, bottom_y - draw_h * 0.88 - u * 3.0, 2.8 * scale * a, with_alpha(hex_color("#fde68a"), a));
        draw_4pt_star(pixmap, ss, cx + 10.5 * scale, bottom_y - draw_h * 0.78 - u * 4.0, 2.3 * scale * a, with_alpha(glow, a));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_wave_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
    glow: Color,
) {
    let scale = draw_h / 31.0;
    let wag = (timer * 5.2).sin();
    let ox = cx + dir * 11.5 * scale;
    let oy = bottom_y - draw_h * 0.74 + wag * 1.8 * scale;
    // Twin cheerful waving motion arcs "))"
    for k in 0..2 {
        let r = (3.4 + k as f32 * 2.4) * scale;
        let a = (0.85 - k as f32 * 0.22) * (0.65 + 0.35 * wag.abs());
        let (a0, a1) = if dir >= 0.0 { (-0.75, 0.75) } else { (std::f32::consts::PI - 0.75, std::f32::consts::PI + 0.75) };
        draw_arc_stroke(pixmap, ss, ox, oy, r, a0, a1, 1.25, with_alpha(hex_color("#fde68a"), a));
    }
    // Floating cheerful sparkle / mini greeting heart above
    let u = (timer * 0.9).fract();
    let hy = (bottom_y - draw_h * 0.92 - u * 5.0 * scale).max(4.5);
    let ha = (u * std::f32::consts::PI).sin();
    draw_4pt_star(pixmap, ss, cx + dir * 8.5 * scale, hy, 2.8 * scale * ha, with_alpha(glow, ha));
}

#[allow(clippy::too_many_arguments)]
fn draw_peek_question_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
    glow: Color,
) {
    let scale = draw_h / 31.0;
    let a = (progress * std::f32::consts::PI).sin().powf(0.4);
    let qx = cx + dir * 10.5 * scale;
    let qy = (bottom_y - draw_h - 1.5 * scale - a * 2.0).max(5.5);
    let col = with_alpha(hex_color("#fbbf24"), a);
    // Crisp vector "?" mark
    let mut pb = PathBuilder::new();
    pb.move_to(qx - 2.1 * scale, qy - 1.2 * scale);
    pb.quad_to(qx - 2.1 * scale, qy - 3.6 * scale, qx + 0.2 * scale, qy - 3.6 * scale);
    pb.quad_to(qx + 2.4 * scale, qy - 3.6 * scale, qx + 2.2 * scale, qy - 1.5 * scale);
    pb.quad_to(qx + 2.0 * scale, qy - 0.2 * scale, qx, qy + 0.4 * scale);
    pb.line_to(qx, qy + 1.5 * scale);
    stroke_path(pixmap, ss, &pb, 1.55 * scale, col);
    draw_circle_fill(pixmap, ss, qx, qy + 3.2 * scale, 0.9 * scale, col);
    draw_circle_stroke(pixmap, ss, qx, qy, 5.2 * scale, 0.8, with_alpha(glow, a * 0.35));
}

#[allow(clippy::too_many_arguments)]
fn draw_dash_slide_bg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
    glow: Color,
) {
    let scale = draw_h / 31.0;
    let k = ((progress - 0.36) / 0.64).clamp(0.0, 1.0);
    let fade = (1.0 - k).powf(0.5);
    // Razor horizontal slide streak behind character
    draw_tapered_lance(
        pixmap,
        ss,
        cx - dir * (22.0 * scale),
        bottom_y - 3.5 * scale,
        cx + dir * 4.0 * scale,
        bottom_y - 3.5 * scale,
        2.0 * scale * fade,
        with_alpha(glow, fade * 0.78),
    );
    draw_tapered_lance(
        pixmap,
        ss,
        cx - dir * (16.0 * scale),
        bottom_y - 3.5 * scale,
        cx + dir * 4.0 * scale,
        bottom_y - 3.5 * scale,
        0.85 * scale * fade,
        with_alpha(Color::WHITE, fade * 0.9),
    );
}

fn draw_dash_slide_fg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let k = ((progress - 0.36) / 0.64).clamp(0.0, 1.0);
    let fade = (1.0 - k).powf(0.55);
    // Billowing brake dust clouds + friction sparks at leading boot!
    for i in 0..3 {
        let u = (k * 1.4 + i as f32 * 0.14).clamp(0.0, 1.0);
        let dx = cx + dir * (7.5 - i as f32 * 3.8) * scale + dir * u * 3.0;
        let dy = bottom_y - (1.8 + u * 4.5 + i as f32 * 1.2) * scale;
        draw_circle_fill(
            pixmap,
            ss,
            dx,
            dy,
            (2.2 + u * 2.4) * scale,
            with_alpha(hex_color("#e2e8f0"), (1.0 - u) * 0.65),
        );
    }
    draw_4pt_star(
        pixmap,
        ss,
        cx + dir * 8.5 * scale,
        bottom_y - 2.0 * scale,
        3.2 * scale * fade,
        with_alpha(hex_color("#fde68a"), fade),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_sit_zzz_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
    glow: Color,
) {
    let scale = draw_h / 31.0;
    // Two crisp vector "Z" letters floating upward smoothly
    for k in 0..2 {
        let u = (progress * 1.4 + k as f32 * 0.45).fract();
        let a = (u * std::f32::consts::PI).sin() * 0.95;
        let zx = cx + dir * (8.0 + k as f32 * 4.5) * scale + (u * 4.0).sin() * 1.5;
        let zy = (bottom_y - draw_h * 0.72 - u * 9.5 * scale - k as f32 * 3.0).max(5.0);
        let sz = (2.1 + k as f32 * 0.7) * scale;
        let mut pb = PathBuilder::new();
        pb.move_to(zx - sz, zy - sz);
        pb.line_to(zx + sz, zy - sz);
        pb.line_to(zx - sz, zy + sz);
        pb.line_to(zx + sz, zy + sz);
        stroke_path(pixmap, ss, &pb, 1.35 * scale, with_alpha(glow, a));
    }
}

fn draw_drink_water_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let bob = (timer * 4.2).sin() * 1.8 * scale;
    // Crisp crystal-blue floating water droplet emblem beside character!
    let dx = cx + dir * 12.0 * scale;
    let dy = (bottom_y - draw_h * 0.72 + bob).max(9.0);
    let r = 4.2 * scale;
    let mut pb = PathBuilder::new();
    pb.move_to(dx, dy - r * 1.35);
    pb.quad_to(dx + r * 1.15, dy + r * 0.15, dx, dy + r * 0.95);
    pb.quad_to(dx - r * 1.15, dy + r * 0.15, dx, dy - r * 1.35);
    pb.close();
    fill_path(pixmap, ss, &pb, with_alpha(hex_color("#38bdf8"), 0.92));
    stroke_path(pixmap, ss, &pb, 1.0 * scale, with_alpha(Color::WHITE, 0.95));
    // Glossy specular shine dot inside droplet
    draw_circle_fill(
        pixmap,
        ss,
        dx - r * 0.25,
        dy + r * 0.1,
        1.1 * scale,
        with_alpha(Color::WHITE, 0.92),
    );
    // Twin floating sparkle stars
    let s_a = 0.55 + 0.45 * (timer * 5.0).sin().abs();
    draw_4pt_star(pixmap, ss, dx + r * 1.25, dy - r * 0.8, 2.3 * scale, with_alpha(hex_color("#bae6fd"), s_a));
    draw_4pt_star(pixmap, ss, cx - dir * 10.0 * scale, (bottom_y - draw_h * 0.85 - bob).max(5.0), 2.1 * scale, with_alpha(hex_color("#34d399"), s_a));
}

#[derive(Clone, Copy)]
struct AppIconSet<'a> {
    feishu: &'a Pixmap,
    wechat: &'a Pixmap,
    active_override: Option<&'a Pixmap>,
    active_app: MsgAppKind,
    accent: Color,
}

impl<'a> AppIconSet<'a> {
    fn for_app(&self, app: MsgAppKind) -> &'a Pixmap {
        if let Some(ov) = self.active_override {
            return ov;
        }
        match app {
            MsgAppKind::WeChat => self.wechat,
            _ => self.feishu,
        }
    }
}

fn premul_extracted_icon(ext: &ledge_win32::icon::ExtractedIcon) -> Option<Pixmap> {
    let mut pm = Pixmap::new(ext.width, ext.height)?;
    let dst = pm.data_mut();
    for (s, d) in ext.rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        let a = s[3] as u16;
        d[0] = ((s[0] as u16 * a + 127) / 255) as u8;
        d[1] = ((s[1] as u16 * a + 127) / 255) as u8;
        d[2] = ((s[2] as u16 * a + 127) / 255) as u8;
        d[3] = s[3];
    }
    Some(pm)
}

fn load_or_render_source_icon(
    app_id: &str,
    process_hints: &[String],
    accent_hex: &str,
) -> (Pixmap, bool) {
    if let Some(ext) = ledge_win32::icon::extract_app_icon_for_source(app_id, process_hints, 64) {
        if let Some(pm) = premul_extracted_icon(&ext) {
            return (pm, true);
        }
    }
    // Crisp fallback envelope tile in the app's accent color (used for chibi props when .exe isn't installed locally)
    let mut pm = Pixmap::new(64, 64).unwrap();
    let accent = hex_color(if accent_hex.is_empty() { "#38bdf8" } else { accent_hex });
    fill_rounded_square(&mut pm, 4.0, 4.0, 56.0, 56.0, 14.0, accent);
    fill_rounded_square(&mut pm, 13.0, 19.0, 38.0, 26.0, 5.0, Color::WHITE);
    let mut pb = PathBuilder::new();
    pb.move_to(15.0, 21.0);
    pb.line_to(32.0, 34.0);
    pb.line_to(49.0, 21.0);
    stroke_path(&mut pm, 1.0, &pb, 3.2, accent);
    (pm, false)
}

fn load_or_render_app_icon(app: MsgAppKind) -> Pixmap {
    if let Some(ext) = ledge_win32::icon::extract_installed_app_icon(app, 64) {
        if let Some(pm) = premul_extracted_icon(&ext) {
            return pm;
        }
    }
    match app {
        MsgAppKind::WeChat => render_fallback_wechat_icon(),
        _ => render_fallback_feishu_icon(),
    }
}

fn fill_rounded_square(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    fill_path(pixmap, 1.0, &pb, color);
}

fn render_fallback_feishu_icon() -> Pixmap {
    let mut pm = Pixmap::new(64, 64).unwrap();
    fill_rounded_square(&mut pm, 3.0, 3.0, 58.0, 58.0, 14.0, hex_color("#ffffff"));
    // Iconic Feishu blue/cyan layered wing mark
    let mut wing1 = PathBuilder::new();
    wing1.move_to(14.0, 18.0);
    wing1.line_to(35.0, 29.0);
    wing1.line_to(26.0, 44.0);
    wing1.line_to(16.0, 32.0);
    wing1.close();
    fill_path(&mut pm, 1.0, &wing1, hex_color("#00d6b9"));

    let mut wing2 = PathBuilder::new();
    wing2.move_to(50.0, 22.0);
    wing2.line_to(34.0, 33.0);
    wing2.line_to(25.0, 47.0);
    wing2.line_to(48.0, 39.0);
    wing2.close();
    fill_path(&mut pm, 1.0, &wing2, hex_color("#3370ff"));

    let mut wing3 = PathBuilder::new();
    wing3.move_to(21.0, 16.0);
    wing3.line_to(45.0, 23.0);
    wing3.line_to(33.0, 34.0);
    wing3.close();
    fill_path(&mut pm, 1.0, &wing3, hex_color("#1456f0"));
    pm
}

fn render_fallback_wechat_icon() -> Pixmap {
    let mut pm = Pixmap::new(64, 64).unwrap();
    fill_rounded_square(&mut pm, 3.0, 3.0, 58.0, 58.0, 14.0, hex_color("#07c160"));
    // Iconic WeChat dual overlapping chat bubbles
    draw_ellipse_fill(&mut pm, 1.0, 26.0, 27.0, 15.0, 12.0, Color::WHITE);
    draw_ellipse_fill(&mut pm, 1.0, 40.0, 38.0, 13.0, 10.5, hex_color("#e6fff0"));
    draw_circle_fill(&mut pm, 1.0, 21.0, 25.0, 2.2, hex_color("#07c160"));
    draw_circle_fill(&mut pm, 1.0, 30.5, 25.0, 2.2, hex_color("#07c160"));
    draw_circle_fill(&mut pm, 1.0, 36.0, 37.0, 1.9, hex_color("#07c160"));
    draw_circle_fill(&mut pm, 1.0, 44.0, 37.0, 1.9, hex_color("#07c160"));
    pm
}

#[allow(clippy::too_many_arguments)]
fn draw_app_icon_prop(
    pixmap: &mut Pixmap,
    ss: f32,
    icon_pm: &Pixmap,
    cx: f32,
    cy: f32,
    size: f32,
    rot_rad: f32,
    alpha: f32,
) {
    if alpha <= 0.02 || size <= 1.0 {
        return;
    }
    // Subtle dark grounding glow so real icons pop cleanly against any island background
    draw_circle_fill(
        pixmap,
        ss,
        cx,
        cy + size * 0.08,
        size * 0.48,
        with_alpha(Color::BLACK, alpha * 0.24),
    );
    let pw = icon_pm.width() as f32;
    let ph = icon_pm.height() as f32;
    if pw <= 0.0 || ph <= 0.0 {
        return;
    }
    let sx = size / pw;
    let sy = size / ph;
    let ts = Transform::from_translate(-pw * 0.5, -ph * 0.5)
        .post_scale(sx, sy)
        .post_rotate(rot_rad.to_degrees())
        .post_translate(cx, cy)
        .post_scale(ss, ss);
    pixmap.draw_pixmap(
        0,
        0,
        icon_pm.as_ref(),
        &PixmapPaint {
            opacity: alpha.clamp(0.0, 1.0),
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality: FilterQuality::Bilinear,
        },
        ts,
        None,
    );
}

fn draw_vip_exclaim_badge(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    cy: f32,
    scale: f32,
    alpha: f32,
) {
    if alpha <= 0.02 {
        return;
    }
    let crimson = hex_color("#f43f5e");
    let gold = hex_color("#fef08a");
    draw_circle_fill(pixmap, ss, cx, cy, 4.8 * scale, with_alpha(crimson, alpha * 0.92));
    draw_ellipse_stroke(pixmap, ss, cx, cy, 4.8 * scale, 4.8 * scale, 0.9, with_alpha(gold, alpha * 0.85));
    // Crisp "!" stem + dot
    draw_line(
        pixmap,
        ss,
        cx,
        cy - 2.6 * scale,
        cx,
        cy + 0.5 * scale,
        1.5 * scale,
        with_alpha(gold, alpha),
    );
    draw_circle_fill(pixmap, ss, cx, cy + 2.3 * scale, 0.9 * scale, with_alpha(gold, alpha));
}

fn is_mail_action(act: ActorAction) -> bool {
    matches!(
        act,
        ActorAction::MailCarryFeishu
            | ActorAction::MailCarryWeChat
            | ActorAction::MailVipShock
            | ActorAction::MailSpamDodge
            | ActorAction::MailThrowReply
    )
}

fn mail_event_action(ev: ChibiEvent) -> Option<(ActorAction, f32)> {
    match ev {
        ChibiEvent::MailFeishu => Some((ActorAction::MailCarryFeishu, 3.2)),
        ChibiEvent::MailWeChat => Some((ActorAction::MailCarryWeChat, 3.2)),
        ChibiEvent::MailVip => Some((ActorAction::MailVipShock, 2.9)),
        ChibiEvent::MailSpam => Some((ActorAction::MailSpamDodge, 3.6)),
        ChibiEvent::MailReplySent => Some((ActorAction::MailThrowReply, 2.2)),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mail_carry_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    icon_pm: &Pixmap,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
    accent: Color,
) {
    let scale = draw_h / 31.0;
    let bob = (timer * 6.0).sin() * 2.0 * scale;
    // Real Feishu / WeChat app icon held cleanly above-front so faces are NEVER obscured!
    let ex = cx + dir * 11.5 * scale;
    let ey = (bottom_y - draw_h * 0.86 + bob).max(7.0);
    draw_app_icon_prop(
        pixmap,
        ss,
        icon_pm,
        ex,
        ey,
        13.0 * scale,
        (timer * 5.0).sin() * 0.14,
        0.99,
    );
    let sa = 0.45 + 0.55 * (timer * 6.5).sin().abs();
    draw_4pt_star(
        pixmap,
        ss,
        ex + dir * 6.2 * scale,
        (ey - 5.2 * scale).max(3.0),
        2.0 * scale,
        with_alpha(accent, sa),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_mail_vip_shock_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    icon_pm: &Pixmap,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let pulse = 0.88 + 0.18 * (timer * 14.0).sin().abs();
    let by = (bottom_y - draw_h * 1.06).max(6.5);
    draw_vip_exclaim_badge(pixmap, ss, cx, by, scale * pulse, 0.98);
    // Startled shock rays fanning out on both sides of head
    let ray_col = with_alpha(hex_color("#fda4af"), 0.85);
    for side in [-1.0_f32, 1.0] {
        draw_line(
            pixmap,
            ss,
            cx + side * 7.5 * scale,
            by + 1.5 * scale,
            cx + side * 11.2 * scale,
            by - 1.2 * scale,
            1.1 * scale,
            ray_col,
        );
    }
    // Real Feishu / WeChat icon pulsing right in front of each startled character!
    let ix = cx + dir * 11.8 * scale;
    let iy = (bottom_y - draw_h * 0.62).max(8.0);
    draw_app_icon_prop(
        pixmap,
        ss,
        icon_pm,
        ix,
        iy,
        11.2 * scale * (0.94 + 0.09 * (timer * 14.0).sin().abs()),
        (timer * 16.0).sin() * 0.16,
        0.98,
    );
}

fn draw_mail_spam_dodge_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    icon_pm: &Pixmap,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
) {
    let scale = draw_h / 31.0;
    // Rain of tumbling real app icons showering past the dodging squad!
    for k in 0..2 {
        let u = (timer * 1.25 + k as f32 * 0.5).fract();
        let ex = cx + ((k as f32 * 2.0 - 1.0) * 6.5 + (timer * 4.0 + k as f32).sin() * 2.8) * scale;
        let ey = (bottom_y - draw_h * 1.12 + u * draw_h * 1.08).max(5.5);
        let a = (u * (1.0 - u) * 4.5).clamp(0.0, 1.0);
        draw_app_icon_prop(
            pixmap,
            ss,
            icon_pm,
            ex,
            ey,
            9.6 * scale,
            timer * 5.2 + k as f32 * 2.1,
            a * 0.96,
        );
    }
    // Orbiting golden dizzy stars above character's head
    let sy = (bottom_y - draw_h * 0.98).max(5.0);
    for s in 0..2 {
        let ang = timer * 7.2 + s as f32 * std::f32::consts::PI;
        let sx = cx + ang.cos() * 8.5 * scale;
        let oy = sy + ang.sin() * 2.0 * scale;
        draw_4pt_star(pixmap, ss, sx, oy, 2.3 * scale, with_alpha(hex_color("#fde047"), 0.92));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_mail_throw_reply_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    icon_pm: &Pixmap,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    if progress < 0.36 {
        // Real app icon held back during wind-up
        let ex = cx - dir * 8.5 * scale;
        let ey = (bottom_y - draw_h * 0.68).max(7.0);
        draw_app_icon_prop(pixmap, ss, icon_pm, ex, ey, 12.2 * scale, -dir * 0.32, 0.99);
    } else {
        // Launched forward & upward along a crisp parabolic arc with sparkle trail!
        let u = ((progress - 0.36) / 0.64).clamp(0.0, 1.0);
        let ex = cx + dir * (6.0 + u * 36.0) * scale;
        let ey = (bottom_y - draw_h * 0.68 - (u * 14.0 + (u * std::f32::consts::PI).sin() * 7.0) * scale).max(5.5);
        let a = (1.0 - u * 0.85).clamp(0.0, 1.0);
        for t_idx in 1..=3 {
            let tu = (u - t_idx as f32 * 0.08).max(0.0);
            let tx = cx + dir * (6.0 + tu * 36.0) * scale;
            let ty = (bottom_y - draw_h * 0.68 - (tu * 14.0 + (tu * std::f32::consts::PI).sin() * 7.0) * scale).max(5.5);
            draw_circle_fill(pixmap, ss, tx, ty, (1.8 - t_idx as f32 * 0.35) * scale, with_alpha(hex_color("#7dd3fc"), a * 0.65));
        }
        draw_app_icon_prop(pixmap, ss, icon_pm, ex, ey, 11.8 * scale, dir * (0.25 - u * 0.65), a);
    }
}

fn draw_sylphy_wind_glide_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    // Back half of the 3D wind spiral (behind Sylphy)
    let scale = draw_h / 31.0;
    let c1 = hex_color("#10b981");
    let c2 = hex_color("#a7f3d0");
    for k in 0..2 {
        let phase = timer * 4.4 + k as f32 * 1.4;
        let y = bottom_y - (4.5 + k as f32 * 7.5) * scale;
        let span = (15.0 - k as f32 * 2.0) * scale;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - dir * span, y + phase.sin() * 1.6 * scale);
        pb.quad_to(cx, y - 3.6 * scale, cx + dir * span * 0.85, y - phase.cos() * 1.2 * scale);
        stroke_path(pixmap, ss, &pb, 1.5, with_alpha(if k == 0 { c1 } else { c2 }, 0.58));
    }
    draw_tapered_lance(
        pixmap,
        ss,
        cx - dir * 19.0 * scale,
        bottom_y - draw_h * 0.44,
        cx - dir * 3.0 * scale,
        bottom_y - draw_h * 0.52,
        1.9 * scale,
        with_alpha(c2, 0.46),
    );
}

fn draw_sylphy_wind_glide_fg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    // Front 3D wrap-around wind ribbons sweeping IN FRONT of Sylphy's hovering boots & lower hem!
    let scale = draw_h / 31.0;
    let c1 = hex_color("#34d399");
    let c2 = hex_color("#d1fae5");
    for k in 0..2 {
        let phase = timer * 4.8 + k as f32 * 1.7;
        let y = bottom_y - (2.2 + k as f32 * 6.2) * scale + phase.sin() * 1.4 * scale;
        let span = (15.5 - k as f32 * 2.5) * scale;
        let mut pb = PathBuilder::new();
        pb.move_to(cx - dir * span * 0.9, y - 1.2 * scale);
        pb.quad_to(cx, y + 3.2 * scale, cx + dir * span * 0.95, y - 0.8 * scale);
        stroke_path(pixmap, ss, &pb, if k == 0 { 2.0 } else { 1.3 }, with_alpha(c1, 0.82));
        stroke_path(pixmap, ss, &pb, 0.85, with_alpha(c2, 0.90));
    }
    // Floating translucent wind-leaf glints orbiting in front
    for i in 0..2 {
        let u = (timer * 1.2 + i as f32 * 0.5).fract();
        let lx = cx + (u * std::f32::consts::TAU).cos() * 13.0 * scale;
        let ly = bottom_y - (4.0 + u * 16.0) * scale;
        let a = (u * std::f32::consts::PI).sin() * 0.9;
        draw_tapered_lance(
            pixmap,
            ss,
            lx - dir * 2.8 * scale,
            ly + 0.8 * scale,
            lx + dir * 2.8 * scale,
            ly - 0.8 * scale,
            1.05 * scale,
            with_alpha(c2, a),
        );
    }
}

fn draw_sylphy_heal_fg_fx(pixmap: &mut Pixmap, ss: f32, cx: f32, bottom_y: f32, draw_h: f32, timer: f32) {
    let scale = draw_h / 31.0;
    let green = hex_color("#6ee7b7");
    let gold = hex_color("#fef08a");
    // Foreground rising golden stars & "+" crosses passing cleanly in front of lower body/flanks
    for k in 0..3 {
        let u = (timer * 0.72 + k as f32 * 0.33).fract();
        let x = cx + ((k as f32 * 2.1 + timer * 2.0).sin()) * 11.0 * scale;
        let y = (bottom_y - 2.0 - u * (draw_h * 0.82)).max(6.0);
        let a = (u * std::f32::consts::PI).sin() * 0.95;
        if k == 1 {
            draw_4pt_star(pixmap, ss, x, y, 3.0 * scale, with_alpha(gold, a));
        } else {
            let s = 2.1 * scale;
            draw_line(pixmap, ss, x - s, y, x + s, y, 1.25, with_alpha(green, a));
            draw_line(pixmap, ss, x, y - s, x, y + s, 1.25, with_alpha(green, a));
        }
    }
}

fn draw_sylphy_heal_fx(pixmap: &mut Pixmap, ss: f32, cx: f32, bottom_y: f32, draw_h: f32, timer: f32) {
    let scale = draw_h / 31.0;
    let green = hex_color("#34d399");
    let gold = hex_color("#fde68a");
    let pulse = 0.85 + 0.15 * (timer * 4.0).sin();

    // Soft vertical jade-gold healing light column behind Sylphy
    let mut beam = PathBuilder::new();
    beam.move_to(cx - 8.5 * scale, bottom_y);
    beam.line_to(cx - 11.0 * scale, (bottom_y - draw_h * 1.15).max(2.0));
    beam.line_to(cx + 11.0 * scale, (bottom_y - draw_h * 1.15).max(2.0));
    beam.line_to(cx + 8.5 * scale, bottom_y);
    beam.close();
    fill_path(pixmap, ss, &beam, with_alpha(green, 0.14 * pulse));

    // Expanding lotus halo ring at her feet
    draw_ellipse_fill(pixmap, ss, cx, bottom_y - 1.0, 14.5 * scale * pulse, 3.2 * scale, with_alpha(green, 0.30));
    draw_ellipse_stroke(pixmap, ss, cx, bottom_y - 1.0, 14.5 * scale * pulse, 3.2 * scale, 1.3, with_alpha(gold, 0.78));

    // Rising glowing healing "+" crosses & golden 4-point stars
    for k in 0..6 {
        let u = (timer * 0.65 + k as f32 * 0.167).fract();
        let x = cx + ((k as f32 * 1.7 + timer * 1.6).sin()) * 12.5 * scale;
        let y = (bottom_y - 3.0 - u * (draw_h * 1.12)).max(4.0);
        let a = (u * std::f32::consts::PI).sin();
        if k % 2 == 0 {
            let s = 2.6 * scale;
            draw_line(pixmap, ss, x - s, y, x + s, y, 1.45, with_alpha(green, a));
            draw_line(pixmap, ss, x, y - s, x, y + s, 1.45, with_alpha(green, a));
        } else {
            draw_4pt_star(pixmap, ss, x, y, 3.2 * scale, with_alpha(gold, a));
        }
    }
}

fn draw_sylphy_barrier_fx(pixmap: &mut Pixmap, ss: f32, cx: f32, cy: f32, r: f32, timer: f32) {
    let teal = hex_color("#34d399");
    let mint = hex_color("#a7f3d0");
    let pulse = 1.0 + (timer * 4.8).sin() * 0.04;
    let rr = r * pulse;

    // Faceted translucent hexagonal barrier dome
    let mut hex = PathBuilder::new();
    for i in 0..6 {
        let ang = timer * 0.45 + i as f32 * (std::f32::consts::TAU / 6.0);
        let px = cx + ang.cos() * rr;
        let py = cy + ang.sin() * rr * 0.92;
        if i == 0 {
            hex.move_to(px, py);
        } else {
            hex.line_to(px, py);
        }
    }
    hex.close();
    fill_path(pixmap, ss, &hex, with_alpha(teal, 0.14));
    stroke_path(pixmap, ss, &hex, 1.65, with_alpha(teal, 0.85));

    // Counter-rotating crisp white-mint energy arcs + deflection glint star
    let ang1 = timer * 3.8;
    let ang2 = -timer * 2.8 + 1.2;
    draw_arc_stroke(pixmap, ss, cx, cy, rr * 0.84, ang1, ang1 + 1.5, 1.35, with_alpha(Color::WHITE, 0.85));
    draw_arc_stroke(pixmap, ss, cx, cy, rr * 1.06, ang2, ang2 + 1.1, 1.1, with_alpha(mint, 0.72));
    let gx = cx + ang1.cos() * rr * 0.84;
    let gy = cy + ang1.sin() * rr * 0.84;
    draw_4pt_star(pixmap, ss, gx, gy, 3.4, with_alpha(Color::WHITE, 0.92));
}

#[allow(clippy::too_many_arguments)]
fn draw_roxy_cumulonimbus_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let cloud_x = cx + dir * 15.5 * scale;
    let cloud_y = (bottom_y - draw_h - 4.0 * scale).max(6.2);
    let fade = (progress * std::f32::consts::PI).sin().powf(0.3);

    // Layered dark indigo-slate thundercloud with glowing electric-cyan underside!
    let dark = with_alpha(hex_color("#1e293b"), fade * 0.94);
    let mid = with_alpha(hex_color("#334155"), fade * 0.92);
    let hi = with_alpha(hex_color("#64748b"), fade * 0.82);
    draw_ellipse_fill(pixmap, ss, cloud_x, cloud_y + 2.4 * scale, 9.5 * scale, 2.2 * scale, with_alpha(hex_color("#38bdf8"), fade * 0.45));
    draw_circle_fill(pixmap, ss, cloud_x - 6.2 * scale, cloud_y + 1.0 * scale, 3.8 * scale, dark);
    draw_circle_fill(pixmap, ss, cloud_x + 6.2 * scale, cloud_y + 1.0 * scale, 3.6 * scale, hi);
    draw_circle_fill(pixmap, ss, cloud_x - 1.5 * scale, cloud_y - 1.0 * scale, 4.8 * scale, mid);
    draw_circle_fill(pixmap, ss, cloud_x + 2.6 * scale, cloud_y - 0.5 * scale, 4.2 * scale, mid);

    // Diagonal silver-blue rain streaks
    if progress > 0.16 {
        let rain = with_alpha(hex_color("#7dd3fc"), fade * 0.82);
        for k in 0..5 {
            let u = (timer * 4.4 + k as f32 * 0.21).fract();
            let rx = cloud_x + (k as f32 - 2.0) * 3.4 * scale;
            let ry = cloud_y + 3.2 * scale + u * (draw_h * 0.82);
            draw_line(pixmap, ss, rx, ry, rx - 1.2 * scale, ry + 3.8 * scale, 1.0, rain);
        }
    }

    // 2-stage branching jagged golden-white + electric-cyan lightning strikes + ground shockwave!
    let bolt_flash = if (0.34..=0.52).contains(&progress) {
        1.0 - ((progress - 0.43).abs() / 0.09).min(1.0)
    } else if (0.58..=0.80).contains(&progress) {
        1.0 - ((progress - 0.69).abs() / 0.11).min(1.0)
    } else {
        0.0
    };
    if bolt_flash > 0.05 {
        let mut pb = PathBuilder::new();
        let p1x = cloud_x + dir * 3.4 * scale;
        let p1y = cloud_y + draw_h * 0.30;
        let p2x = cloud_x - dir * 2.4 * scale;
        let p2y = cloud_y + draw_h * 0.58;
        let gx = cloud_x + dir * 2.0 * scale;
        pb.move_to(cloud_x, cloud_y + 2.2 * scale);
        pb.line_to(p1x, p1y);
        pb.line_to(p2x, p2y);
        pb.line_to(gx, bottom_y - 0.8);
        stroke_path(pixmap, ss, &pb, 3.8 * scale, with_alpha(hex_color("#38bdf8"), bolt_flash * 0.85));
        stroke_path(pixmap, ss, &pb, 1.7 * scale, with_alpha(hex_color("#fef08a"), bolt_flash));
        stroke_path(pixmap, ss, &pb, 0.85 * scale, with_alpha(Color::WHITE, bolt_flash));

        // Crisp side fork branch
        let mut fork = PathBuilder::new();
        fork.move_to(p1x, p1y);
        fork.line_to(p1x + dir * 4.5 * scale, p1y + 6.5 * scale);
        stroke_path(pixmap, ss, &fork, 1.6 * scale, with_alpha(hex_color("#7dd3fc"), bolt_flash * 0.9));

        // Ground impact flash ring + star
        draw_ellipse_stroke(
            pixmap,
            ss,
            gx,
            bottom_y - 0.5,
            (4.5 + (1.0 - bolt_flash) * 7.5) * scale,
            2.4 * scale,
            1.35,
            with_alpha(hex_color("#fef08a"), bolt_flash * 0.92),
        );
        draw_4pt_star(pixmap, ss, gx, bottom_y - 1.5, 4.5 * scale * bolt_flash, with_alpha(Color::WHITE, bolt_flash));
    }
}

fn draw_roxy_icicle_sigil_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let sx = cx + dir * 13.5 * scale;
    let sy = bottom_y - draw_h * 0.56;
    let pulse = 0.88 + 0.12 * (timer * 10.0).sin();
    // Crisp glowing frost casting ring + snowflake cross in front of staff
    draw_ellipse_stroke(pixmap, ss, sx, sy, 2.8 * scale * pulse, 7.2 * scale * pulse, 1.45, with_alpha(hex_color("#38bdf8"), 0.92));
    draw_ellipse_stroke(pixmap, ss, sx, sy, 1.6 * scale, 4.5 * scale, 0.9, with_alpha(Color::WHITE, 0.9));
    draw_4pt_star(pixmap, ss, sx, sy, 3.6 * scale * pulse, with_alpha(hex_color("#bae6fd"), 0.9));
}

fn draw_roxy_hat_blink_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let a = (progress * std::f32::consts::PI).sin().powf(0.35);
    let bx = cx + dir * 11.5 * scale;
    let by = (bottom_y - draw_h - 1.5 * scale).max(6.5);
    // Cute compact speech pill with animated "..." dots
    draw_ellipse_fill(pixmap, ss, bx, by, 7.2 * scale, 4.0 * scale, with_alpha(hex_color("#1e293b"), a * 0.82));
    draw_ellipse_stroke(pixmap, ss, bx, by, 7.2 * scale, 4.0 * scale, 1.0, with_alpha(hex_color("#60a5fa"), a * 0.9));
    for k in 0..3 {
        let lit = progress > 0.16 + k as f32 * 0.16;
        draw_circle_fill(
            pixmap,
            ss,
            bx + (k as f32 - 1.0) * 3.2 * scale,
            by,
            1.15 * scale,
            with_alpha(hex_color("#bae6fd"), if lit { a } else { a * 0.25 }),
        );
    }
    // Cute tiny blue anime sweatdrop beside cheek
    let sw_x = cx - dir * 9.5 * scale;
    let sw_y = (bottom_y - draw_h * 0.84 + progress * 2.5 * scale).max(5.5);
    let mut pb = PathBuilder::new();
    pb.move_to(sw_x, sw_y - 2.4 * scale);
    pb.quad_to(sw_x + 2.0 * scale, sw_y + 0.5 * scale, sw_x, sw_y + 2.0 * scale);
    pb.quad_to(sw_x - 2.0 * scale, sw_y + 0.5 * scale, sw_x, sw_y - 2.4 * scale);
    pb.close();
    fill_path(pixmap, ss, &pb, with_alpha(hex_color("#38bdf8"), a * 0.9));
}

fn draw_roxy_magic_circle(pixmap: &mut Pixmap, ss: f32, cx: f32, bottom_y: f32, draw_h: f32, timer: f32) {
    let scale = draw_h / 31.0;
    let blue = hex_color("#3b82f6");
    let cyan = hex_color("#7dd3fc");
    let rx = 16.5 * scale;
    let ry = 4.0 * scale;
    let cy = bottom_y - 0.8;

    // Ground isometric sapphire magic circle + inscribed rotating 6-point hexagram!
    draw_ellipse_fill(pixmap, ss, cx, cy, rx, ry, with_alpha(blue, 0.20));
    draw_ellipse_stroke(pixmap, ss, cx, cy, rx, ry, 1.6, with_alpha(blue, 0.92));
    draw_ellipse_stroke(pixmap, ss, cx, cy, rx * 0.72, ry * 0.72, 1.05, with_alpha(cyan, 0.88));
    for tri in 0..2 {
        let mut pb = PathBuilder::new();
        for i in 0..3 {
            let a = timer * 1.8 + tri as f32 * (std::f32::consts::PI / 3.0) + i as f32 * (std::f32::consts::TAU / 3.0);
            let px = cx + a.cos() * rx * 0.92;
            let py = cy + a.sin() * ry * 0.92;
            if i == 0 {
                pb.move_to(px, py);
            } else {
                pb.line_to(px, py);
            }
        }
        pb.close();
        stroke_path(pixmap, ss, &pb, 1.0, with_alpha(cyan, 0.82));
    }

    // Twin spiraling translucent water ribbons + glowing mana pearls rising around Roxy (back half)
    for k in 0..2 {
        let u = (timer * 0.85 + k as f32 * 0.5).fract();
        let a = timer * 4.8 + k as f32 * std::f32::consts::PI;
        let px = cx + a.cos() * rx * 0.78;
        let py = (cy - u * draw_h * 0.98).max(4.0);
        let op = (u * std::f32::consts::PI).sin();
        draw_circle_fill(pixmap, ss, px, py, 1.7 * scale, with_alpha(cyan, op * 0.85));
    }
}

fn draw_roxy_magic_circle_fg(pixmap: &mut Pixmap, ss: f32, cx: f32, bottom_y: f32, draw_h: f32, timer: f32) {
    let scale = draw_h / 31.0;
    let cyan = hex_color("#bae6fd");
    let rx = 15.5 * scale;
    let cy = bottom_y - 1.0;
    // Front orbiting glowing sapphire mana pearls sweeping IN FRONT of Roxy's lower robe!
    for k in 0..3 {
        let u = (timer * 0.85 + k as f32 * 0.33 + 0.16).fract();
        let a = timer * 5.0 + k as f32 * (std::f32::consts::TAU / 3.0);
        if a.sin() > -0.15 {
            let px = cx + a.cos() * rx * 0.82;
            let py = (cy - u * draw_h * 0.78).max(6.0);
            let op = (u * std::f32::consts::PI).sin();
            draw_circle_fill(pixmap, ss, px, py, 1.9 * scale, with_alpha(cyan, op * 0.95));
            draw_circle_fill(pixmap, ss, px, py, 0.85 * scale, with_alpha(Color::WHITE, op));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rudeus_stone_cannon_charge_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let mx = cx + dir * 13.8 * scale;
    let my = bottom_y - draw_h * 0.50;
    if progress < 0.42 {
        // Voiceless spinning compressed rock drill charging right at staff tip!
        let c = (progress / 0.42).clamp(0.0, 1.0);
        let r = (2.0 + c * 3.0) * scale;
        // Converging golden mana compression ring
        draw_circle_stroke(
            pixmap,
            ss,
            mx,
            my,
            (9.5 - c * 5.2) * scale,
            1.2,
            with_alpha(hex_color("#fbbf24"), c * 0.85),
        );
        draw_circle_fill(pixmap, ss, mx, my, r, with_alpha(hex_color("#785233"), 0.95));
        draw_circle_stroke(pixmap, ss, mx, my, r, 1.15, with_alpha(hex_color("#f59e0b"), 0.95));
        let ang = timer * 14.0;
        draw_arc_stroke(pixmap, ss, mx, my, r * 1.25, ang, ang + 1.8, 1.2, with_alpha(Color::WHITE, c * 0.9));
    } else if progress <= 0.68 {
        // Explosive Mach muzzle blast ring + golden star flash on launch!
        let u = ((progress - 0.42) / 0.26).clamp(0.0, 1.0);
        let fade = 1.0 - u;
        draw_ellipse_stroke(
            pixmap,
            ss,
            mx,
            my,
            (2.2 + u * 2.5) * scale,
            (5.5 + u * 5.5) * scale,
            1.6 * fade + 0.5,
            with_alpha(hex_color("#fde68a"), fade * 0.95),
        );
        draw_4pt_star(pixmap, ss, mx, my, 5.8 * scale * fade, with_alpha(Color::WHITE, fade));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rudeus_foresight_eye_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    if progress < 0.56 {
        let a = (progress / 0.56 * std::f32::consts::PI).sin().powf(0.45);
        let ex = cx + dir * 13.0 * scale;
        let ey = (bottom_y - draw_h * 0.78).max(7.5);
        let rx = 6.2 * scale;
        let ry = 3.6 * scale;
        // Expanding emerald prediction halo ring
        let ring_u = (timer * 2.2).fract();
        draw_circle_stroke(
            pixmap,
            ss,
            ex,
            ey,
            (5.0 + ring_u * 6.5) * scale,
            1.0,
            with_alpha(hex_color("#10b981"), (1.0 - ring_u) * a * 0.85),
        );
        // Almond Demon Eye silhouette
        let mut eye = PathBuilder::new();
        eye.move_to(ex - rx, ey);
        eye.quad_to(ex, ey - ry * 1.45, ex + rx, ey);
        eye.quad_to(ex, ey + ry * 1.45, ex - rx, ey);
        eye.close();
        fill_path(pixmap, ss, &eye, with_alpha(hex_color("#064e3b"), a * 0.88));
        stroke_path(pixmap, ss, &eye, 1.35 * scale, with_alpha(hex_color("#34d399"), a));
        // Radiant emerald-gold iris + vertical slit pupil
        draw_circle_fill(pixmap, ss, ex, ey, 2.5 * scale, with_alpha(hex_color("#10b981"), a));
        draw_circle_stroke(pixmap, ss, ex, ey, 2.5 * scale, 0.9, with_alpha(hex_color("#fbbf24"), a));
        draw_tapered_lance(pixmap, ss, ex, ey - 2.3 * scale, ex, ey + 2.3 * scale, 0.75 * scale, with_alpha(Color::WHITE, a));
    }
}

fn draw_quagmire_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
) {
    let scale = draw_h / 31.0;
    let grow = (progress * std::f32::consts::PI).sin().powf(0.32);
    let rx = 19.5 * scale * grow;
    let ry = 4.0 * scale * grow;
    // Deep swirling dark-earth bog vortex with amber shock rim
    draw_ellipse_fill(pixmap, ss, cx, bottom_y + 0.2, rx, ry, with_alpha(hex_color("#452c16"), 0.88));
    draw_ellipse_stroke(pixmap, ss, cx, bottom_y + 0.2, rx, ry, 1.3, with_alpha(hex_color("#d97706"), 0.75 * grow));
    draw_ellipse_stroke(pixmap, ss, cx, bottom_y + 0.2, rx * 0.65, ry * 0.65, 1.1, with_alpha(hex_color("#92643a"), 0.88));
    // Popping mud bubbles & splashing droplets
    for k in 0..5 {
        let u = (timer * 2.8 + k as f32 * 0.21).fract();
        let bx = cx + (k as f32 - 2.0) * rx * 0.36;
        let by = bottom_y - 0.5 - u * 6.5 * scale;
        draw_circle_fill(pixmap, ss, bx, by, (1.6 - u * 0.7) * scale, with_alpha(hex_color("#b48352"), (1.0 - u) * 0.95));
        draw_circle_stroke(pixmap, ss, bx, by, (1.9 - u * 0.6) * scale, 0.9, with_alpha(hex_color("#fde68a"), (1.0 - u) * 0.75));
    }
}

fn draw_earth_pillar(pixmap: &mut Pixmap, ss: f32, cx: f32, bottom_y: f32, h: f32, scale: f32) {
    let w = 13.5 * scale;
    // Craggy faceted stone pillar with sunlit highlight bevel & crack lines
    let mut pb = PathBuilder::new();
    pb.move_to(cx - w * 0.56, bottom_y);
    pb.line_to(cx - w * 0.44, bottom_y - h);
    pb.line_to(cx + w * 0.44, bottom_y - h);
    pb.line_to(cx + w * 0.56, bottom_y);
    pb.close();
    fill_path(pixmap, ss, &pb, hex_color("#7c5c3d"));
    stroke_path(pixmap, ss, &pb, 1.2, hex_color("#3d2b1a"));
    // Bright top bevel & inner rock fracture facets
    draw_line(pixmap, ss, cx - w * 0.38, bottom_y - h + 1.2, cx + w * 0.38, bottom_y - h + 1.2, 1.5, hex_color("#e7d3b8"));
    draw_line(pixmap, ss, cx - w * 0.12, bottom_y - h * 0.82, cx + w * 0.16, bottom_y - h * 0.48, 1.0, hex_color("#4a3724"));
    draw_line(pixmap, ss, cx + w * 0.16, bottom_y - h * 0.48, cx - w * 0.08, bottom_y - h * 0.20, 1.0, hex_color("#4a3724"));
    // Ground upheaval dust puffs & stone chips at base
    for side in [-1.0f32, 1.0] {
        draw_circle_fill(
            pixmap,
            ss,
            cx + side * (w * 0.62),
            bottom_y - 1.8 * scale,
            2.6 * scale,
            with_alpha(hex_color("#d6bfa3"), 0.72),
        );
        draw_circle_fill(
            pixmap,
            ss,
            cx + side * (w * 0.78),
            bottom_y - 4.2 * scale,
            1.4 * scale,
            hex_color("#8b6b4a"),
        );
    }
}

fn draw_eris_sword_of_light_trail_bg(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
) {
    // Drawn BEHIND Eris so the supersonic speed trail never covers her face!
    let scale = draw_h / 31.0;
    let mid_y = bottom_y - draw_h * 0.48;
    let u = ((progress - 0.40) / 0.46).clamp(0.0, 1.0);
    let fade = (1.0 - u).powf(0.65);
    let tail_x = cx - dir * (26.0 + u * 14.0) * scale;
    let head_x = cx + dir * 6.0 * scale;

    // Razor-tapered crimson supersonic wake
    draw_tapered_lance(
        pixmap,
        ss,
        tail_x,
        mid_y,
        head_x,
        mid_y - 0.8 * scale,
        2.6 * scale * fade,
        with_alpha(hex_color("#ef4444"), fade * 0.78),
    );
    // Crisp white-gold light-speed core
    draw_tapered_lance(
        pixmap,
        ss,
        tail_x + dir * 5.0 * scale,
        mid_y,
        head_x,
        mid_y - 0.8 * scale,
        1.05 * scale * fade,
        with_alpha(Color::WHITE, fade * 0.92),
    );
    // Expanding translucent sonic boom ring cleanly behind her
    draw_ellipse_stroke(
        pixmap,
        ss,
        cx - dir * (9.5 + u * 9.0) * scale,
        mid_y,
        1.9 * scale,
        (5.0 + u * 5.5) * scale,
        1.1,
        with_alpha(hex_color("#fca5a5"), fade * 0.82),
    );
}

fn draw_eris_sword_of_light_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    if (0.28..0.40).contains(&progress) {
        // Iaido draw glint 4-point star right at waist hilt (never on face!)
        let g = 1.0 - ((progress - 0.34).abs() / 0.06).min(1.0);
        let gx = cx - dir * 1.2 * scale;
        let gy = bottom_y - draw_h * 0.34;
        let r = 5.6 * scale * g;
        draw_tapered_lance(pixmap, ss, gx - r, gy, gx + r, gy, 0.9 * scale * g, with_alpha(Color::WHITE, g));
        draw_tapered_lance(
            pixmap,
            ss,
            gx,
            gy - r,
            gx,
            gy + r,
            0.9 * scale * g,
            with_alpha(hex_color("#fbbf24"), g),
        );
    } else if (0.40..=0.80).contains(&progress) {
        // Razor-sharp forward light-blade flash strictly AHEAD of her extended sword tip!
        let u = ((progress - 0.40) / 0.40).clamp(0.0, 1.0);
        let fade = (1.0 - u).powf(0.65);
        let tip_x = cx + dir * 14.2 * scale;
        let tip_y = bottom_y - draw_h * 0.50;
        let end_x = tip_x + dir * (13.5 + u * 5.0) * scale;
        let end_y = tip_y - 2.6 * scale;

        draw_tapered_lance(
            pixmap,
            ss,
            tip_x - dir * 1.5 * scale,
            tip_y + 0.4 * scale,
            end_x,
            end_y,
            2.2 * scale * fade,
            with_alpha(hex_color("#ef4444"), fade * 0.88),
        );
        draw_tapered_lance(
            pixmap,
            ss,
            tip_x - dir * 0.8 * scale,
            tip_y + 0.2 * scale,
            end_x,
            end_y,
            0.95 * scale * fade,
            with_alpha(Color::WHITE, fade),
        );
        // Tiny crisp impact star right at the sword tip
        let sr = 4.2 * scale * fade;
        draw_tapered_lance(
            pixmap,
            ss,
            tip_x - sr,
            tip_y,
            tip_x + sr,
            tip_y,
            0.7 * scale * fade,
            with_alpha(Color::WHITE, fade * 0.9),
        );
        draw_tapered_lance(
            pixmap,
            ss,
            tip_x,
            tip_y - sr,
            tip_x,
            tip_y + sr,
            0.7 * scale * fade,
            with_alpha(hex_color("#fde68a"), fade * 0.9),
        );
    }
}

fn draw_eris_maddog_combo_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let beat_idx = ((progress * 3.0).floor() as i32).clamp(0, 2);
    let beat_t = (progress * 3.0).fract();
    // Instant fiery attack + slow lingering slash trail so every cut is unmistakable!
    let fade = if beat_t < 0.14 {
        (beat_t / 0.14).clamp(0.0, 1.0)
    } else {
        (1.0 - (beat_t - 0.14) / 0.86).clamp(0.0, 1.0).powf(0.62)
    };
    let reach = 0.84 + 0.24 * beat_t;
    let mid_y = bottom_y - draw_h * 0.50;
    let crimson = hex_color("#dc2626");
    let scarlet = hex_color("#ef4444");
    let flame = hex_color("#fb923c");
    let gold = hex_color("#fef08a");

    // Tightly anchored right at Eris's sword swing radius so slashes stay vivid & never clip off-stage
    let tip_x = cx + dir * 9.0 * scale;

    if beat_idx == 2 {
        // Beat 2: Blazing Crimson X-Cross Finisher + horizontal flash dash needles + shock ring!
        let active_t = ((beat_t - 0.16) / 0.84).clamp(0.0, 1.0);
        if active_t <= 0.01 {
            return;
        }
        let f2 = if active_t < 0.15 {
            active_t / 0.15
        } else {
            (1.0 - (active_t - 0.15) / 0.85).powf(0.58)
        };
        let r2 = 0.82 + 0.34 * active_t;
        let xc = tip_x + dir * (4.2 * r2) * scale;
        let dx = 8.4 * r2 * scale;
        let dy = 9.6 * r2 * scale;

        // Trailing crimson dash speed-lances behind Eris
        for k in 0..3 {
            let ly = mid_y + (k as f32 - 1.0) * 5.2 * scale;
            draw_tapered_lance(
                pixmap,
                ss,
                cx - dir * (22.0 - k as f32 * 3.0) * scale,
                ly,
                cx + dir * 4.0 * scale,
                ly,
                1.5 * scale * f2,
                with_alpha(scarlet, f2 * 0.72),
            );
        }

        // Expanding fiery impact ring behind X-cross
        draw_ellipse_stroke(
            pixmap,
            ss,
            xc,
            mid_y,
            (3.5 + active_t * 10.5) * scale,
            (3.5 + active_t * 10.5) * scale,
            1.35 * scale,
            with_alpha(flame, f2 * 0.78),
        );

        // Giant double-layered X-Cross slash blades
        for (ax, ay, bx, by) in [
            (xc - dx, mid_y - dy, xc + dx, mid_y + dy),
            (xc + dx, mid_y - dy, xc - dx, mid_y + dy),
        ] {
            draw_tapered_lance(pixmap, ss, ax, ay, bx, by, 3.0 * scale * f2, with_alpha(crimson, f2 * 0.82));
            draw_tapered_lance(pixmap, ss, ax, ay, bx, by, 1.8 * scale * f2, with_alpha(flame, f2 * 0.92));
            draw_tapered_lance(pixmap, ss, ax, ay, bx, by, 0.95 * scale * f2, with_alpha(Color::WHITE, f2));
        }
        // Central diamond impact star
        draw_4pt_star(pixmap, ss, xc, mid_y, 5.2 * scale * f2, with_alpha(gold, f2));
        draw_4pt_star(pixmap, ss, xc, mid_y, 2.8 * scale * f2, with_alpha(Color::WHITE, f2));
    } else if beat_idx == 0 {
        // Beat 0: Sweeping Rising Diagonal Crimson Crescent (low -> high) + flying slash streaks!
        let active_t = ((beat_t - 0.14) / 0.86).clamp(0.0, 1.0);
        if active_t <= 0.01 {
            return;
        }
        let x0 = tip_x - dir * 3.5 * scale;
        let y0 = bottom_y - 2.2 * scale;
        let x1 = tip_x + dir * 2.5 * scale;
        let y1 = (mid_y - 11.5 * reach * scale).max(4.5);

        draw_tapered_crescent(
            pixmap,
            ss,
            x0,
            y0,
            tip_x + dir * 13.8 * reach * scale,
            mid_y + 0.5 * scale,
            tip_x + dir * 6.8 * reach * scale,
            mid_y + 0.8 * scale,
            x1,
            y1,
            with_alpha(crimson, fade * 0.92),
        );
        draw_tapered_crescent(
            pixmap,
            ss,
            tip_x - dir * 1.8 * scale,
            bottom_y - 4.0 * scale,
            tip_x + dir * 13.2 * reach * scale,
            mid_y + 0.3 * scale,
            tip_x + dir * 9.0 * reach * scale,
            mid_y + 0.5 * scale,
            tip_x + dir * 2.2 * scale,
            (mid_y - 9.8 * reach * scale).max(5.5),
            with_alpha(flame, fade * 0.94),
        );
        draw_tapered_crescent(
            pixmap,
            ss,
            tip_x - dir * 0.8 * scale,
            bottom_y - 5.2 * scale,
            tip_x + dir * 12.6 * reach * scale,
            mid_y + 0.2 * scale,
            tip_x + dir * 10.6 * reach * scale,
            mid_y + 0.3 * scale,
            tip_x + dir * 2.0 * scale,
            (mid_y - 8.5 * reach * scale).max(6.0),
            with_alpha(Color::WHITE, fade * 0.98),
        );
        // Sharp upward slash spark streaks
        draw_tapered_lance(
            pixmap,
            ss,
            tip_x + dir * 5.0 * scale,
            mid_y + 3.0 * scale,
            tip_x + dir * 13.5 * scale,
            (mid_y - 8.0 * scale).max(5.0),
            1.0 * scale * fade,
            with_alpha(gold, fade * 0.9),
        );
    } else {
        // Beat 1: Blazing Airborne Overhead Cleave + Ground Impact Shockwave Ring!
        let x0 = tip_x + dir * 2.0 * scale;
        let y0 = (mid_y - 12.0 * reach * scale).max(4.5);
        let x1 = tip_x - dir * 2.6 * scale;
        let y1 = bottom_y - 1.2 * scale;

        draw_tapered_crescent(
            pixmap,
            ss,
            x0,
            y0,
            tip_x + dir * 14.5 * reach * scale,
            mid_y + 1.0 * scale,
            tip_x + dir * 7.2 * reach * scale,
            mid_y + 0.8 * scale,
            x1,
            y1,
            with_alpha(crimson, fade * 0.94),
        );
        draw_tapered_crescent(
            pixmap,
            ss,
            tip_x + dir * 2.2 * scale,
            (mid_y - 10.2 * reach * scale).max(5.5),
            tip_x + dir * 13.9 * reach * scale,
            mid_y + 0.9 * scale,
            tip_x + dir * 9.5 * reach * scale,
            mid_y + 0.7 * scale,
            tip_x - dir * 1.2 * scale,
            bottom_y - 2.6 * scale,
            with_alpha(flame, fade * 0.95),
        );
        draw_tapered_crescent(
            pixmap,
            ss,
            tip_x + dir * 2.0 * scale,
            (mid_y - 8.6 * reach * scale).max(6.0),
            tip_x + dir * 13.3 * reach * scale,
            mid_y + 0.8 * scale,
            tip_x + dir * 11.2 * reach * scale,
            mid_y + 0.6 * scale,
            tip_x - dir * 0.4 * scale,
            bottom_y - 3.6 * scale,
            with_alpha(Color::WHITE, fade * 0.98),
        );

        // Fiery ground impact shockwave ring when overhead cleave slams down!
        if beat_t >= 0.34 {
            let imp = ((beat_t - 0.34) / 0.66).clamp(0.0, 1.0);
            let ix = tip_x + dir * 5.5 * scale;
            draw_ellipse_stroke(
                pixmap,
                ss,
                ix,
                bottom_y - 0.6,
                (3.5 + imp * 11.5) * scale,
                (1.4 + imp * 2.4) * scale,
                1.5 * scale,
                with_alpha(flame, (1.0 - imp) * 0.92),
            );
            draw_4pt_star(
                pixmap,
                ss,
                ix,
                bottom_y - 2.0 * scale,
                3.6 * scale * (1.0 - imp),
                with_alpha(gold, (1.0 - imp) * 0.95),
            );
        }
    }
}

fn draw_eris_touki_fx(pixmap: &mut Pixmap, ss: f32, cx: f32, bottom_y: f32, draw_h: f32, timer: f32) {
    // Back layer: subtle translucent battle-aura halo + ground pressure shock ring (NOT a solid orange wall!)
    let scale = draw_h / 31.0;
    let red = hex_color("#dc2626");
    let orange = hex_color("#f97316");

    let shock_u = (timer * 1.9).fract();
    draw_ellipse_stroke(
        pixmap,
        ss,
        cx,
        bottom_y - 0.6,
        (9.0 + shock_u * 12.0) * scale,
        (2.0 + shock_u * 2.2) * scale,
        1.4,
        with_alpha(orange, (1.0 - shock_u) * 0.85),
    );

    // Soft translucent crimson silhouette aura hugging behind her flanks
    for side in [-1.0f32, 1.0] {
        let phase = timer * 7.5 + if side > 0.0 { 1.4 } else { 0.0 };
        let flicker = 0.76 + 0.24 * phase.sin().abs();
        let bx = cx + side * 9.0 * scale;
        let h = draw_h * 0.92 * flicker;
        let sway = side * 2.2 * scale + phase.cos() * 1.6 * scale;
        draw_flame_tongue(pixmap, ss, bx, bottom_y, 4.4 * scale, h, sway, with_alpha(red, 0.42));
        draw_flame_tongue(pixmap, ss, bx, bottom_y, 2.4 * scale, h * 0.68, sway * 0.7, with_alpha(orange, 0.50));
    }
}

fn draw_eris_touki_fg_fx(pixmap: &mut Pixmap, ss: f32, cx: f32, bottom_y: f32, draw_h: f32, timer: f32) {
    // Foreground 3D Touki wrap: translucent fiery crimson-gold wisps curling IN FRONT of boots/flanks (face stays clear!)
    let scale = draw_h / 31.0;
    let red = hex_color("#ef4444");
    let orange = hex_color("#fb923c");
    let gold = hex_color("#fef08a");

    // 4 crisp swirling foreground flame wisps around boots & flanks
    for (idx, &(ox, h_fac, w_fac)) in [
        (-10.5f32, 0.56f32, 2.5f32),
        (-4.5, 0.34, 2.2),
        (5.0, 0.36, 2.2),
        (10.5, 0.58, 2.5),
    ]
    .iter()
    .enumerate()
    {
        let phase = timer * (8.5 + idx as f32 * 0.9) + idx as f32 * 1.5;
        let flicker = 0.70 + 0.30 * phase.sin().abs();
        let bx = cx + ox * scale;
        let h = draw_h * h_fac * flicker;
        let sway = -ox.signum() * 1.8 * scale + phase.cos() * 2.0 * scale;
        draw_flame_tongue(pixmap, ss, bx, bottom_y + 0.5, w_fac * scale, h, sway, with_alpha(red, 0.58));
        draw_flame_tongue(pixmap, ss, bx, bottom_y + 0.5, w_fac * 0.58 * scale, h * 0.68, sway * 0.8, with_alpha(orange, 0.76));
        draw_flame_tongue(pixmap, ss, bx, bottom_y + 0.5, w_fac * 0.28 * scale, h * 0.40, sway * 0.6, with_alpha(gold, 0.88));
    }

    // Sweeping front Touki energy arc across her waist/boots + rising foreground ember glints
    let u = (timer * 2.2).fract();
    let arc_y = bottom_y - (3.5 + u * 11.0) * scale;
    let arc_a = (u * std::f32::consts::PI).sin() * 0.78;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 11.5 * scale, arc_y - 1.5 * scale);
    pb.quad_to(cx, arc_y + 2.8 * scale, cx + 11.5 * scale, arc_y - 1.2 * scale);
    stroke_path(pixmap, ss, &pb, 1.4, with_alpha(orange, arc_a));
    stroke_path(pixmap, ss, &pb, 0.65, with_alpha(gold, arc_a));
}

fn draw_eris_tsundere_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let a = (progress * std::f32::consts::PI).sin().powf(0.35);
    // Vivid pulsing crimson anime anger pop mark (💢) cleanly inside headroom
    let pulse = 1.0 + (progress * 18.0).sin() * 0.14;
    let ax = cx + dir * 10.5 * scale;
    let ay = (bottom_y - draw_h - 1.5 * scale).max(6.2);
    draw_anger_vein_mark(pixmap, ss, ax, ay, 3.8 * scale * pulse, a);

    // Double foot-stomp ground shockwaves + fiery steam puffs
    let beat = (progress * 2.0).fract();
    if beat > 0.65 {
        let u = (beat - 0.65) / 0.35;
        draw_ellipse_stroke(
            pixmap,
            ss,
            cx,
            bottom_y - 0.4,
            (7.0 + u * 10.0) * scale,
            (1.6 + u * 1.8) * scale,
            1.4,
            with_alpha(hex_color("#ef4444"), (1.0 - u) * 0.9),
        );
    }
    let puff_u = (progress * 2.0).fract();
    let px = cx - dir * (9.5 + puff_u * 4.0) * scale;
    let py = (bottom_y - draw_h * 0.86 - puff_u * 5.5 * scale).max(5.0);
    draw_circle_fill(pixmap, ss, px, py, (2.2 + puff_u * 1.8) * scale, with_alpha(hex_color("#fca5a5"), (1.0 - puff_u) * 0.72));
}

fn draw_anger_vein_mark(pixmap: &mut Pixmap, ss: f32, cx: f32, cy: f32, r: f32, alpha: f32) {
    let col = with_alpha(hex_color("#ef4444"), alpha);
    for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let mut pb = PathBuilder::new();
        pb.move_to(cx + dx * r, cy + dy * 0.38 * r);
        pb.quad_to(cx + dx * 0.38 * r, cy + dy * 0.38 * r, cx + dx * 0.38 * r, cy + dy * r);
        stroke_path(pixmap, ss, &pb, 1.65, col);
    }
}

/* ================= FRIEREN & LAN YANGYANG EXCLUSIVE FX DRAWERS ================= */

#[allow(clippy::too_many_arguments)]
fn draw_frieren_zoltraak_bg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let fade = (progress * std::f32::consts::PI).sin().powf(0.32);
    let mx = cx + dir * 4.0 * scale;
    let my = bottom_y - draw_h * 0.56;
    let r = (10.5 + (progress * 2.5).min(1.0) * 3.5) * scale;
    let sky = hex_color("#60a5fa");
    let ice = hex_color("#e0f2fe");

    // Translucent mana halo behind Frieren
    draw_circle_fill(pixmap, ss, mx, my, r * 0.92, with_alpha(sky, fade * 0.14));
    draw_circle_stroke(pixmap, ss, mx, my, r, 1.15 * scale, with_alpha(sky, fade * 0.78));
    draw_circle_stroke(pixmap, ss, mx, my, r * 0.74, 0.85 * scale, with_alpha(ice, fade * 0.82));

    // Rotating 6-point hexagonal mage sigil
    let rot = timer * 1.45;
    for tri in 0..2 {
        let mut pb = PathBuilder::new();
        let offset = rot + tri as f32 * (std::f32::consts::PI / 3.0);
        for v in 0..3 {
            let a = offset + v as f32 * (std::f32::consts::TAU / 3.0);
            let vx = mx + a.cos() * r * 0.94;
            let vy = my + a.sin() * r * 0.94;
            if v == 0 {
                pb.move_to(vx, vy);
            } else {
                pb.line_to(vx, vy);
            }
        }
        pb.close();
        stroke_path(pixmap, ss, &pb, 0.9 * scale, with_alpha(ice, fade * 0.78));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_frieren_zoltraak_fg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let tip_x = cx + dir * 13.5 * scale;
    let tip_y = bottom_y - draw_h * 0.56;
    let sky = hex_color("#93c5fd");

    if progress < 0.36 {
        // Gathering luminous mana ring in front of crimson-ring staff!
        let c = (progress / 0.36).clamp(0.0, 1.0);
        let ry = (3.5 + c * 5.2) * scale;
        draw_ellipse_stroke(pixmap, ss, tip_x, tip_y, 2.2 * scale, ry, 1.25 * scale, with_alpha(sky, 0.85));
        draw_circle_fill(pixmap, ss, tip_x, tip_y, (1.6 + c * 2.2) * scale, with_alpha(Color::WHITE, 0.92));
        draw_4pt_star(pixmap, ss, tip_x, tip_y, (3.2 + c * 3.5) * scale, with_alpha(Color::WHITE, 0.95));
    } else if progress < 0.74 {
        // Blazing Zoltraak muzzle flash & concentric casting rings!
        let u = ((progress - 0.36) / 0.38).clamp(0.0, 1.0);
        let blast = (1.0 - u).powf(0.45);
        let beam_len = (16.0 + u * 18.0) * scale;
        draw_tapered_lance(
            pixmap,
            ss,
            tip_x,
            tip_y,
            tip_x + dir * beam_len,
            tip_y,
            3.2 * scale * blast,
            with_alpha(hex_color("#60a5fa"), blast * 0.75),
        );
        draw_tapered_lance(
            pixmap,
            ss,
            tip_x,
            tip_y,
            tip_x + dir * beam_len * 0.96,
            tip_y,
            1.4 * scale * blast,
            with_alpha(Color::WHITE, blast),
        );
        for (off, rad) in [(0.0_f32, 6.2), (5.5, 4.4)] {
            draw_ellipse_stroke(
                pixmap,
                ss,
                tip_x + dir * off * scale,
                tip_y,
                1.8 * scale,
                rad * scale * (0.85 + 0.15 * (timer * 18.0).sin()),
                1.2 * scale,
                with_alpha(hex_color("#e0f2fe"), blast * 0.9),
            );
        }
        draw_4pt_star(pixmap, ss, tip_x, tip_y, 5.2 * scale * blast, with_alpha(Color::WHITE, blast));
    }
}

fn draw_frieren_flower_field_bg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
) {
    let scale = draw_h / 31.0;
    let grow = (progress * 3.2).min(1.0) * (1.0 - ((progress - 0.84) / 0.16).clamp(0.0, 1.0));
    if grow <= 0.02 {
        return;
    }
    // Soft verdant meadow patch blooming around Frieren's feet
    draw_ellipse_fill(
        pixmap,
        ss,
        cx,
        bottom_y - 0.8 * scale,
        15.5 * scale * grow,
        3.2 * scale * grow,
        with_alpha(hex_color("#34d399"), 0.34 * grow),
    );
    let flowers: [(f32, f32, &str); 6] = [
        (-13.0, 4.2, "#93c5fd"),
        (-8.2, 6.0, "#f9a8d4"),
        (-3.5, 3.8, "#fde68a"),
        (4.2, 5.6, "#93c5fd"),
        (9.5, 6.4, "#f9a8d4"),
        (13.5, 4.0, "#fef08a"),
    ];
    for (idx, (ox, stem_h, col_hex)) in flowers.iter().enumerate() {
        let sway = (timer * 2.6 + idx as f32 * 1.1).sin() * 1.1 * scale;
        let bx = cx + ox * scale;
        let top_x = bx + sway;
        let top_y = bottom_y - stem_h * scale * grow;
        draw_line(
            pixmap,
            ss,
            bx,
            bottom_y - 0.5,
            top_x,
            top_y,
            1.1 * scale,
            with_alpha(hex_color("#10b981"), 0.85 * grow),
        );
        let pr = 1.65 * scale * grow;
        let col = with_alpha(hex_color(col_hex), 0.94 * grow);
        for p in 0..4 {
            let a = p as f32 * std::f32::consts::FRAC_PI_2 + timer * 0.4;
            draw_circle_fill(pixmap, ss, top_x + a.cos() * pr * 0.72, top_y + a.sin() * pr * 0.72, pr * 0.62, col);
        }
        draw_circle_fill(pixmap, ss, top_x, top_y, pr * 0.48, with_alpha(hex_color("#fef08a"), grow));
    }
}

fn draw_frieren_flower_field_fg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
) {
    let scale = draw_h / 31.0;
    let grow = (progress * 3.0).min(1.0) * (1.0 - ((progress - 0.85) / 0.15).clamp(0.0, 1.0));
    if grow <= 0.02 {
        return;
    }
    // Floating Blue-Moon Weed & cherry petals swirling gently around Frieren
    let cols = [hex_color("#93c5fd"), hex_color("#f9a8d4"), hex_color("#fde68a"), Color::WHITE];
    for k in 0..4 {
        let u = (timer * 0.55 + k as f32 * 0.25).fract();
        let a = (u * std::f32::consts::PI).sin() * grow;
        let px = cx + ((timer * 2.2 + k as f32 * 1.7).sin() * 11.5) * scale;
        let py = (bottom_y - draw_h * (0.20 + u * 0.82)).max(4.5);
        draw_ellipse_fill(pixmap, ss, px, py, 1.8 * scale, 1.05 * scale, with_alpha(cols[k], a * 0.92));
    }
    let sa = (0.45 + 0.55 * (timer * 4.5).sin().abs()) * grow;
    draw_4pt_star(pixmap, ss, cx + 11.0 * scale, (bottom_y - draw_h * 0.90).max(5.0), 2.8 * scale, with_alpha(hex_color("#bae6fd"), sa));
}

#[allow(clippy::too_many_arguments)]
fn draw_frieren_mimic_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let chomp = (timer * 10.5).sin().abs();
    // Miniature wooden-and-gold Mimic chest chomping right in front of Frieren!
    let mx = cx + dir * 13.5 * scale;
    let my = bottom_y - 6.8 * scale;
    let w = 11.5 * scale;
    let h = 8.4 * scale;
    let wood = hex_color("#7c4a26");
    let wood_dark = hex_color("#4b2c15");
    let gold = hex_color("#f59e0b");
    let gold_hi = hex_color("#fde68a");
    let dark_mouth = hex_color("#1e1b2e");

    // Chest lower box
    let mut base_pb = PathBuilder::new();
    base_pb.move_to(mx - w * 0.5, my);
    base_pb.line_to(mx + w * 0.5, my);
    base_pb.line_to(mx + w * 0.46, my + h * 0.72);
    base_pb.line_to(mx - w * 0.46, my + h * 0.72);
    base_pb.close();
    fill_path(pixmap, ss, &base_pb, wood);
    stroke_path(pixmap, ss, &base_pb, 1.15 * scale, gold);

    // Dark gaping mimic mouth interior
    let mouth_h = (2.2 + chomp * 2.8) * scale;
    let mut mouth_pb = PathBuilder::new();
    mouth_pb.move_to(mx - w * 0.46, my);
    mouth_pb.line_to(mx + w * 0.46, my);
    mouth_pb.line_to(mx + w * 0.48, my - mouth_h);
    mouth_pb.line_to(mx - w * 0.48, my - mouth_h);
    mouth_pb.close();
    fill_path(pixmap, ss, &mouth_pb, dark_mouth);

    // Jagged white mimic fangs!
    for f in 0..4 {
        let fx = mx - w * 0.34 + f as f32 * (w * 0.22);
        let mut fang = PathBuilder::new();
        fang.move_to(fx - 1.1 * scale, my - mouth_h);
        fang.line_to(fx, my - mouth_h + 2.2 * scale);
        fang.line_to(fx + 1.1 * scale, my - mouth_h);
        fang.close();
        fill_path(pixmap, ss, &fang, Color::WHITE);
    }

    // Arched treasure chest lid snapping up and down!
    let lid_y = my - mouth_h;
    let mut lid_pb = PathBuilder::new();
    lid_pb.move_to(mx - w * 0.52, lid_y);
    lid_pb.quad_to(mx, lid_y - 5.2 * scale, mx + w * 0.52, lid_y);
    lid_pb.close();
    fill_path(pixmap, ss, &lid_pb, wood_dark);
    stroke_path(pixmap, ss, &lid_pb, 1.2 * scale, gold);
    draw_circle_fill(pixmap, ss, mx, my + h * 0.30, 1.35 * scale, gold_hi);

    // Flying blue comic panic sweat droplets behind Frieren ("好黑好可怕！")
    for k in 0..2 {
        let u = (timer * 2.2 + k as f32 * 0.5).fract();
        let sx = cx - dir * (6.5 + u * 8.5) * scale;
        let sy = (bottom_y - draw_h * (0.72 + k as f32 * 0.16) - u * 4.0 * scale).max(4.5);
        let a = (1.0 - u) * 0.92;
        draw_ellipse_fill(pixmap, ss, sx, sy, 1.6 * scale, 1.1 * scale, with_alpha(hex_color("#38bdf8"), a));
    }
}

fn draw_frieren_sleepy_bg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
) {
    let scale = draw_h / 31.0;
    let pulse = 0.85 + 0.15 * (timer * 2.2).sin();
    draw_ellipse_fill(
        pixmap,
        ss,
        cx,
        bottom_y - 0.8 * scale,
        12.5 * scale * pulse,
        3.0 * scale,
        with_alpha(hex_color("#c4b5fd"), 0.24),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_frieren_sleepy_fg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    // Floating dreamy silver-gold crescent moon beside Frieren
    let mx = cx - dir * 10.5 * scale;
    let my = (bottom_y - draw_h * 0.88 + (timer * 2.0).sin() * 1.6 * scale).max(6.0);
    draw_arc_stroke(pixmap, ss, mx, my, 3.2 * scale, 0.55, 4.45, 1.55 * scale, with_alpha(hex_color("#fde68a"), 0.92));
    // Rising soft lavender-sky "Zzz"
    draw_sit_zzz_fx(pixmap, ss, cx, bottom_y, draw_h, progress, dir, hex_color("#93c5fd"));
}

fn draw_lan_nap_cloud_bg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    cloud_y: f32,
    draw_h: f32,
    timer: f32,
) {
    let scale = draw_h / 31.0;
    let bob = (timer * 2.5).sin() * 0.8 * scale;
    let cy = cloud_y - 1.2 * scale + bob;
    let sky_tint = with_alpha(hex_color("#bae6fd"), 0.85);
    let white = with_alpha(Color::WHITE, 0.96);

    // Soft sky outline shadow puffs under the white cloud cushion
    for (ox, oy, r) in [(-8.0_f32, 0.5, 4.3), (0.0, 1.2, 5.4), (8.0, 0.5, 4.3)] {
        draw_circle_fill(pixmap, ss, cx + ox * scale, cy + oy * scale, r * scale, sky_tint);
    }
    for (ox, oy, r) in [(-8.2_f32, -0.4, 3.9), (-3.5, -1.6, 4.4), (3.5, -1.5, 4.4), (8.2, -0.4, 3.9), (0.0, 0.2, 4.8)] {
        draw_circle_fill(pixmap, ss, cx + ox * scale, cy + oy * scale, r * scale, white);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_lan_nap_cloud_fg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    base_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    // Iconic Lan Yangyang swelling translucent cartoon snot bubble (鼻涕泡) right at his black oval nose!
    let swell = 0.55 + 0.45 * (timer * 2.8).sin();
    let r = (1.8 + swell * 2.0) * scale;
    let bx = cx + dir * (2.6 * scale + r * 0.55);
    let by = (base_y - draw_h * 0.49).max(6.0);
    draw_circle_fill(pixmap, ss, bx, by, r, with_alpha(hex_color("#e0f2fe"), 0.62));
    draw_circle_stroke(pixmap, ss, bx, by, r, 1.0 * scale, with_alpha(hex_color("#38bdf8"), 0.88));
    // Cute glossy highlight dot on the bubble
    draw_circle_fill(pixmap, ss, bx - r * 0.30, by - r * 0.30, (r * 0.28).max(0.7), with_alpha(Color::WHITE, 0.95));

    // Floating warm golden Zzz
    draw_sit_zzz_fx(pixmap, ss, cx, base_y, draw_h, progress, -dir, hex_color("#fbbf24"));
}

#[allow(clippy::too_many_arguments)]
fn draw_lan_snack_feast_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    let bob = (timer * 6.5).sin() * 2.0 * scale;

    // 1. Bouncing mint-and-cream Grass Cake (青草蛋糕) in front of Lan Yangyang!
    let gx = cx + dir * 11.8 * scale;
    let gy = (bottom_y - draw_h * 0.62 + bob).max(8.5);
    let cw = 7.4 * scale;
    let ch = 5.4 * scale;
    // Cream base layer + fresh green grass frosting + cherry berry on top
    fill_rounded_square_scaled(pixmap, ss, gx - cw * 0.5, gy - ch * 0.3, cw, ch * 0.72, 1.4 * scale, hex_color("#fef3c7"));
    fill_rounded_square_scaled(pixmap, ss, gx - cw * 0.54, gy - ch * 0.58, cw * 1.08, ch * 0.40, 1.4 * scale, hex_color("#4ade80"));
    draw_circle_fill(pixmap, ss, gx, gy - ch * 0.72, 1.35 * scale, hex_color("#f43f5e"));

    // 2. Cute swirl lollipop floating on the opposite side!
    let lx = cx - dir * 10.5 * scale;
    let ly = (bottom_y - draw_h * 0.74 - bob).max(7.0);
    draw_line(pixmap, ss, lx, ly + 2.2 * scale, lx, ly + 7.2 * scale, 1.15 * scale, Color::WHITE);
    draw_circle_fill(pixmap, ss, lx, ly, 3.2 * scale, hex_color("#fb7185"));
    draw_circle_stroke(pixmap, ss, lx, ly, 2.0 * scale, 0.9 * scale, hex_color("#fef08a"));
    draw_circle_fill(pixmap, ss, lx, ly, 0.9 * scale, Color::WHITE);

    // 3. Blissful floating heart & golden sparkle!
    let h_u = (timer * 1.1).fract();
    let ha = (h_u * std::f32::consts::PI).sin();
    draw_mini_heart(pixmap, ss, cx + dir * 4.0 * scale, (bottom_y - draw_h * 0.96 - h_u * 4.5 * scale).max(4.5), 2.5 * scale, with_alpha(hex_color("#fb7185"), ha));
}

#[allow(clippy::too_many_arguments)]
fn draw_lan_panic_run_bg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
    is_dark: bool,
) {
    let scale = draw_h / 31.0;
    let line_col = if is_dark {
        Color::from_rgba8(255, 255, 255, 165)
    } else {
        Color::from_rgba8(51, 65, 85, 115)
    };
    // High-speed frantic anime speed-lines trailing behind!
    for k in 0..4 {
        let ly = bottom_y - draw_h * (0.20 + k as f32 * 0.22);
        let shift = ((timer * 74.0 + k as f32 * 6.5) % 12.0) * scale;
        let lx = cx - dir * (7.5 * scale + shift);
        draw_tapered_lance(
            pixmap,
            ss,
            lx - dir * 15.0 * scale,
            ly,
            lx,
            ly,
            1.15 * scale,
            if k == 1 { with_alpha(hex_color("#fbbf24"), 0.85) } else { line_col },
        );
    }
    // Cartoon billowing dust cloud puffs behind hooves
    for k in 0..2 {
        let u = (timer * 3.4 + k as f32 * 0.5).fract();
        let dx = cx - dir * (7.0 + u * 11.0) * scale;
        let dy = bottom_y - (2.2 + u * 4.0) * scale;
        draw_circle_fill(pixmap, ss, dx, dy, (2.0 + u * 2.2) * scale, with_alpha(hex_color("#e2e8f0"), (1.0 - u) * 0.65));
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_lan_panic_run_fg_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    timer: f32,
    dir: f32,
) {
    let scale = draw_h / 31.0;
    // Cartoon blue flying sweat/teardrops shooting backward as he runs!
    for k in 0..3 {
        let u = (timer * 3.0 + k as f32 * 0.33).fract();
        let tx = cx - dir * (4.0 + u * 14.0) * scale;
        let ty = (bottom_y - draw_h * (0.68 + (k as f32 - 1.0) * 0.12) - (u * std::f32::consts::PI).sin() * 3.5 * scale).max(4.5);
        let a = (1.0 - u) * 0.95;
        draw_ellipse_fill(pixmap, ss, tx, ty, 1.8 * scale, 1.05 * scale, with_alpha(hex_color("#38bdf8"), a));
    }
    // Pulsing warning "!" mark overhead ("灰太狼来了！")
    let pulse = 0.85 + 0.18 * (timer * 15.0).sin().abs();
    draw_vip_exclaim_badge(pixmap, ss, cx + dir * 7.5 * scale, (bottom_y - draw_h * 1.02).max(6.2), scale * 0.78 * pulse, 0.94);
}

fn draw_lan_happy_bounce_fx(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    progress: f32,
    timer: f32,
) {
    let scale = draw_h / 31.0;
    let cyc = (progress * 3.0).fract();
    if cyc < 0.22 || cyc > 0.78 {
        let u = if cyc < 0.22 { cyc / 0.22 } else { (cyc - 0.78) / 0.22 };
        draw_ellipse_stroke(
            pixmap,
            ss,
            cx,
            bottom_y - 0.4,
            (6.5 + u * 9.5) * scale,
            (1.5 + u * 1.6) * scale,
            1.2,
            with_alpha(hex_color("#fbbf24"), (1.0 - u) * 0.88),
        );
    } else {
        // Joyful sparkling stars & tiny musical eighth-note bouncing overhead!
        let u = (cyc - 0.22) / 0.56;
        let a = (u * std::f32::consts::PI).sin();
        draw_4pt_star(pixmap, ss, cx - 10.5 * scale, (bottom_y - draw_h * 0.90 - u * 3.5).max(4.5), 3.1 * scale * a, with_alpha(hex_color("#fde047"), a));
        draw_4pt_star(pixmap, ss, cx + 10.5 * scale, (bottom_y - draw_h * 0.80 - u * 4.0).max(4.5), 2.5 * scale * a, with_alpha(hex_color("#fb923c"), a));
        // Tiny musical note "♪"
        let nx = cx + (timer * 5.0).sin() * 4.5 * scale;
        let ny = (bottom_y - draw_h * 1.0 - u * 3.0 * scale).max(6.0);
        let ncol = with_alpha(hex_color("#fbbf24"), a);
        draw_circle_fill(pixmap, ss, nx, ny + 1.8 * scale, 1.3 * scale, ncol);
        draw_line(pixmap, ss, nx + 1.1 * scale, ny + 1.6 * scale, nx + 1.1 * scale, ny - 2.6 * scale, 1.1 * scale, ncol);
        draw_line(pixmap, ss, nx + 1.1 * scale, ny - 2.6 * scale, nx + 3.4 * scale, ny - 1.6 * scale, 1.1 * scale, ncol);
    }
}

fn fill_rounded_square_scaled(
    pixmap: &mut Pixmap,
    ss: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: Color,
) {
    let r = r.min(w * 0.5).min(h * 0.5);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    fill_path(pixmap, ss, &pb, color);
}

/* ================= LOW-LEVEL TINY-SKIA HELPERS ================= */

#[allow(clippy::too_many_arguments)]
fn draw_articulated_leg(
    pixmap: &mut Pixmap,
    ss: f32,
    root_x: f32,
    root_y: f32,
    sx: f32,
    sy: f32,
    hip_x: f32,
    hip_y: f32,
    scale: f32,
    hip_angle: f32,
    knee_bend: f32,
    skin: Color,
    boot: Color,
    style: LoreStyle,
) {
    if style == LoreStyle::LanYangyang {
        // Classic Lan Yangyang: short stubby bare peach legs + seamless plump rounded bare peach feet (zero boots/seams!)
        let thigh = 2.35 * scale;
        let shin = 2.25 * scale;
        let thick = 1.85 * scale;
        let ink = 0.48 * scale;
        let outline = hex_color("#5c3422");

        let a1 = -hip_angle;
        let kx = hip_x - a1.sin() * thigh;
        let ky = hip_y + a1.cos() * thigh;
        let a2 = a1 + knee_bend * 0.65;
        let fx = kx - a2.sin() * shin;
        let fy = ky + a2.cos() * shin;

        let map = |lx: f32, ly: f32| (root_x + lx * sx, root_y + ly * sy);
        let (hx, hy) = map(hip_x, hip_y);
        let (kx2, ky2) = map(kx, ky);
        let (fx2, fy2) = map(fx, fy);

        let sdx = fx2 - kx2;
        let sdy = fy2 - ky2;
        let slen = (sdx * sdx + sdy * sdy).sqrt().max(0.001);
        let ux = sdx / slen;
        let uy = sdy / slen;
        let dir = if sx >= 0.0 { 1.0 } else { -1.0 };

        let foot_w = 2.35 * scale;
        let f_start_x = fx2 + ux * 0.15 * scale;
        let f_start_y = fy2 + uy * 0.15 * scale;
        let f_end_x = fx2 + ux * 0.48 * scale + dir * 0.78 * scale;
        let f_end_y = fy2 + uy * 0.48 * scale;

        // Pass 1: warm chestnut outlines for BOTH leg and plump bare foot first (so ankle joins seamlessly!)
        let mut leg_pb = PathBuilder::new();
        leg_pb.move_to(hx, hy);
        leg_pb.line_to(kx2, ky2);
        leg_pb.line_to(fx2, fy2);
        stroke_path(pixmap, ss, &leg_pb, thick + ink * 2.0, outline);
        draw_line(
            pixmap,
            ss,
            f_start_x,
            f_start_y,
            f_end_x,
            f_end_y,
            foot_w + ink * 2.0,
            outline,
        );

        // Pass 2: seamless peach skin fills for both leg and plump bare foot!
        stroke_path(pixmap, ss, &leg_pb, thick, skin);
        draw_line(
            pixmap,
            ss,
            f_start_x,
            f_start_y,
            f_end_x,
            f_end_y,
            foot_w,
            boot,
        );

        // Pass 3: subtle classic sheep toe-cleft mark at the very tip of the bare peach foot!
        let fdx = f_end_x - f_start_x;
        let fdy = f_end_y - f_start_y;
        let flen = (fdx * fdx + fdy * fdy).sqrt().max(0.001);
        let fux = fdx / flen;
        let fuy = fdy / flen;
        let tip_x = f_end_x + fux * (foot_w * 0.48);
        let tip_y = f_end_y + fuy * (foot_w * 0.48);
        draw_line(
            pixmap,
            ss,
            tip_x,
            tip_y,
            tip_x - fux * 0.72 * scale,
            tip_y - fuy * 0.72 * scale,
            0.40 * scale,
            outline,
        );
        return;
    }

    let thigh = 4.6 * scale;
    let shin = 4.5 * scale;
    let thick = 3.1 * scale;
    let ink = 1.12 * scale;
    let outline = hex_color("#251a15");

    // Local coordinates before root flip/scale
    let a1 = -hip_angle;
    let kx = hip_x - a1.sin() * thigh;
    let ky = hip_y + a1.cos() * thigh;
    let a2 = a1 + knee_bend;
    let fx = kx - a2.sin() * shin;
    let fy = ky + a2.cos() * shin;

    let map = |lx: f32, ly: f32| (root_x + lx * sx, root_y + ly * sy);
    let (hx, hy) = map(hip_x, hip_y);
    let (kx2, ky2) = map(kx, ky);
    let (fx2, fy2) = map(fx, fy);

    draw_line(pixmap, ss, hx, hy, kx2, ky2, thick + ink * 2.0, outline);
    draw_line(pixmap, ss, hx, hy, kx2, ky2, thick, skin);
    draw_line(pixmap, ss, kx2, ky2, fx2, fy2, thick * 0.92 + ink * 2.0, outline);
    draw_line(pixmap, ss, kx2, ky2, fx2, fy2, thick * 0.92, boot);
    draw_ellipse_fill(pixmap, ss, fx2 + sx * 1.1 * scale, fy2 + 0.5 * scale, 2.3 * scale, 1.45 * scale, outline);
    draw_ellipse_fill(pixmap, ss, fx2 + sx * 1.1 * scale, fy2 + 0.5 * scale, 1.55 * scale, 0.95 * scale, boot);
}

#[allow(clippy::too_many_arguments)]
fn draw_sprite_transformed(
    pixmap: &mut Pixmap,
    ss: f32,
    src: &Pixmap,
    cx: f32,
    cy: f32,
    draw_w: f32,
    draw_h: f32,
    sx: f32,
    sy: f32,
    rot_rad: f32,
) {
    draw_sprite_transformed_opacity(pixmap, ss, src, cx, cy, draw_w, draw_h, sx, sy, rot_rad, 1.0);
}

#[allow(clippy::too_many_arguments)]
fn draw_sprite_transformed_opacity(
    pixmap: &mut Pixmap,
    ss: f32,
    src: &Pixmap,
    cx: f32,
    cy: f32,
    draw_w: f32,
    draw_h: f32,
    sx: f32,
    sy: f32,
    rot_rad: f32,
    opacity: f32,
) {
    let img_sx = draw_w / src.width().max(1) as f32;
    let img_sy = draw_h / src.height().max(1) as f32;
    let ts = Transform::from_translate(-draw_w * 0.5, -draw_h * 0.5 + 1.0)
        .pre_scale(img_sx, img_sy)
        .post_rotate(rot_rad.to_degrees())
        .post_scale(sx, sy)
        .post_translate(cx, cy)
        .post_scale(ss, ss);

    pixmap.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &PixmapPaint {
            opacity: opacity.clamp(0.0, 1.0),
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality: FilterQuality::Bilinear,
        },
        ts,
        None,
    );
}

/// Filled razor-sharp tapered crescent blade arc (needle tips at both ends, zero round blobs).
#[allow(clippy::too_many_arguments)]
fn draw_tapered_crescent(
    pixmap: &mut Pixmap,
    ss: f32,
    x0: f32,
    y0: f32,
    cx_outer: f32,
    cy_outer: f32,
    cx_inner: f32,
    cy_inner: f32,
    x1: f32,
    y1: f32,
    color: Color,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.quad_to(cx_outer, cy_outer, x1, y1);
    pb.quad_to(cx_inner, cy_inner, x0, y0);
    pb.close();
    fill_path(pixmap, ss, &pb, color);
}

/// Filled razor-sharp tapered needle/lance blade from (x0, y0) to (x1, y1).
#[allow(clippy::too_many_arguments)]
fn draw_tapered_lance(
    pixmap: &mut Pixmap,
    ss: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    half_w: f32,
    color: Color,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 0.2 || half_w <= 0.08 {
        return;
    }
    let nx = -dy / len * half_w;
    let ny = dx / len * half_w;
    let mx = x0 + dx * 0.54;
    let my = y0 + dy * 0.54;
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(mx + nx, my + ny);
    pb.line_to(x1, y1);
    pb.line_to(mx - nx, my - ny);
    pb.close();
    fill_path(pixmap, ss, &pb, color);
}

fn draw_line(pixmap: &mut Pixmap, ss: f32, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    stroke_path(pixmap, ss, &pb, width, color);
}

fn stroke_path(pixmap: &mut Pixmap, ss: f32, pb: &PathBuilder, width: f32, color: Color) {
    let Some(path) = pb.clone().finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: width.max(0.4),
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::from_scale(ss, ss), None);
}

fn fill_path(pixmap: &mut Pixmap, ss: f32, pb: &PathBuilder, color: Color) {
    let Some(path) = pb.clone().finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::from_scale(ss, ss), None);
}

fn draw_circle_fill(pixmap: &mut Pixmap, ss: f32, cx: f32, cy: f32, r: f32, color: Color) {
    if r <= 0.1 {
        return;
    }
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::from_scale(ss, ss), None);
}

fn draw_circle_stroke(pixmap: &mut Pixmap, ss: f32, cx: f32, cy: f32, r: f32, width: f32, color: Color) {
    if r <= 0.1 {
        return;
    }
    let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: width.max(0.4),
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::from_scale(ss, ss), None);
}

fn draw_ellipse_fill(pixmap: &mut Pixmap, ss: f32, cx: f32, cy: f32, rx: f32, ry: f32, color: Color) {
    if rx <= 0.1 || ry <= 0.1 {
        return;
    }
    let Some(rect) = tiny_skia::Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0) else {
        return;
    };
    let Some(path) = PathBuilder::from_oval(rect) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::from_scale(ss, ss), None);
}

fn draw_ellipse_stroke(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    width: f32,
    color: Color,
) {
    if rx <= 0.1 || ry <= 0.1 {
        return;
    }
    let Some(rect) = tiny_skia::Rect::from_xywh(cx - rx, cy - ry, rx * 2.0, ry * 2.0) else {
        return;
    };
    let Some(path) = PathBuilder::from_oval(rect) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: width.max(0.4),
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::from_scale(ss, ss), None);
}

fn draw_arc_stroke(
    pixmap: &mut Pixmap,
    ss: f32,
    cx: f32,
    cy: f32,
    r: f32,
    a0: f32,
    a1: f32,
    width: f32,
    color: Color,
) {
    let steps = 14;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
        let x = cx + a.cos() * r;
        let y = cy + a.sin() * r;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    stroke_path(pixmap, ss, &pb, width, color);
}

fn crop_pixmap(src: &Pixmap, x: u32, y: u32, w: u32, h: u32) -> Option<Pixmap> {
    if x + w > src.width() || y + h > src.height() || w == 0 || h == 0 {
        return None;
    }
    let mut dst = Pixmap::new(w, h)?;
    let sw = src.width() as usize;
    let sdata = src.data();
    let ddata = dst.data_mut();
    for row in 0..h as usize {
        let src_off = ((y as usize + row) * sw + x as usize) * 4;
        let dst_off = row * (w as usize) * 4;
        ddata[dst_off..dst_off + (w as usize) * 4]
            .copy_from_slice(&sdata[src_off..src_off + (w as usize) * 4]);
    }
    Some(dst)
}

fn build_custom_actor(p: &CustomCharacterPack) -> Option<ActorSpec> {
    let style = match p.style.as_str() {
        "sylphy" => LoreStyle::Sylphy,
        "roxy" => LoreStyle::Roxy,
        "rudeus" => LoreStyle::Rudeus,
        "eris" => LoreStyle::Eris,
        "frieren" => LoreStyle::Frieren,
        "lanyangyang" => LoreStyle::LanYangyang,
        _ => match p.archetype.as_str() {
            "sword" => LoreStyle::GenericSword,
            "mage" => LoreStyle::GenericMage,
            _ => match p.signature_fx.as_str() {
                "slash" => LoreStyle::GenericSword,
                "wind" | "water" | "mana" => LoreStyle::GenericMage,
                _ => LoreStyle::GenericGeneral,
            },
        },
    };

    let visual = match p.kind.as_str() {
        "animated" => {
            let url = p
                .state_data_urls
                .get("default")
                .or_else(|| p.state_data_urls.get("run"))
                .or_else(|| p.state_data_urls.values().next())?;
            let bytes = decode_data_url_bytes(url)?;
            let frames = decode_media_frames(&bytes);
            if frames.is_empty() {
                return None;
            }
            ActorVisual::Animated { frames }
        }
        "spritesheet" => {
            let url = p.sheet_data_url.as_deref()?;
            let bytes = decode_data_url_bytes(url)?;
            let sheet = decode_png_sprite(&bytes)?;
            let get_st = |k: &str| {
                p.sprite_states
                    .get(k)
                    .or_else(|| p.sprite_states.get("run"))
                    .map(|s| (s.row, s.frames.max(1)))
                    .unwrap_or((0, 1))
            };
            ActorVisual::SpriteSheet {
                sheet,
                frame_w: p.frame_width.max(1),
                frame_h: p.frame_height.max(1),
                fps: p.fps.clamp(1, 60) as f32,
                row_run: get_st("run"),
                row_idle: get_st("idle"),
                row_jump: get_st("jump"),
                row_cast: get_st("cast"),
            }
        }
        _ => {
            let upper = p
                .upper_data_url
                .as_deref()
                .and_then(decode_data_url_bytes)
                .and_then(|b| decode_png_sprite(&b));
            let full = p
                .full_data_url
                .as_deref()
                .and_then(decode_data_url_bytes)
                .and_then(|b| decode_png_sprite(&b));
            if upper.is_none() && full.is_none() {
                return None;
            }
            ActorVisual::Puppet {
                upper,
                full,
                action_pose: None,
            }
        }
    };

    Some(ActorSpec {
        id: p.id.clone(),
        style,
        hip_x: p.hip_x as f32,
        hip_y: p.hip_y as f32,
        upright_lean: 0.0,
        leg_color: hex_color(&p.leg_color),
        far_leg: hex_color(&p.far_leg_color),
        boot: hex_color(&p.boot_color),
        far_boot: hex_color(&p.far_boot_color),
        glow: hex_color(&p.aura_color),
        visual,
    })
}

fn decode_data_url_bytes(url: &str) -> Option<Vec<u8>> {
    let (_, b64) = url.split_once(",")?;
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}

fn decode_png_sprite(bytes: &[u8]) -> Option<DecodedSprite> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    rgba_to_premul_pixmap(img.width(), img.height(), img.as_raw()).map(|pixmap| DecodedSprite { pixmap })
}

fn decode_media_frames(bytes: &[u8]) -> Vec<AnimatedFrame> {
    // Try animated GIF first
    if bytes.starts_with(b"GIF8") {
        if let Ok(dec) = GifDecoder::new(Cursor::new(bytes)) {
            if let Ok(frames) = dec.into_frames().collect_frames() {
                let mut out = Vec::with_capacity(frames.len().min(60));
                for f in frames.into_iter().take(60) {
                    let (num, den) = f.delay().numer_denom_ms();
                    let delay_sec = if den > 0 {
                        (num as f32 / den as f32 / 1000.0).clamp(0.02, 1.0)
                    } else {
                        0.08
                    };
                    let rgba = f.into_buffer();
                    if let Some(pm) = rgba_to_premul_pixmap(rgba.width(), rgba.height(), rgba.as_raw()) {
                        out.push(AnimatedFrame { pixmap: pm, delay_sec });
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
    }
    // Static PNG / WebP / JPEG fallback
    if let Some(sp) = decode_png_sprite(bytes) {
        return vec![AnimatedFrame {
            pixmap: sp.pixmap,
            delay_sec: 1.0,
        }];
    }
    Vec::new()
}

pub fn rgba_to_premul_pixmap(w: u32, h: u32, raw_rgba: &[u8]) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let dst = pm.data_mut();
    for (src_px, dst_px) in raw_rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        let a = src_px[3] as u16;
        dst_px[0] = ((src_px[0] as u16 * a + 127) / 255) as u8;
        dst_px[1] = ((src_px[1] as u16 * a + 127) / 255) as u8;
        dst_px[2] = ((src_px[2] as u16 * a + 127) / 255) as u8;
        dst_px[3] = src_px[3];
    }
    Some(pm)
}

pub fn pixmap_to_slint_image(pm: &Pixmap) -> Image {
    let w = pm.width();
    let h = pm.height();
    // Un-premultiply cleanly for Slint Rgba8Pixel
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let dst = buf.make_mut_bytes();
    for (src_px, dst_px) in pm.data().chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        let a = src_px[3];
        if a == 0 {
            dst_px[0] = 0;
            dst_px[1] = 0;
            dst_px[2] = 0;
            dst_px[3] = 0;
        } else if a == 255 {
            dst_px[0] = src_px[0];
            dst_px[1] = src_px[1];
            dst_px[2] = src_px[2];
            dst_px[3] = 255;
        } else {
            let af = 255.0 / a as f32;
            dst_px[0] = (src_px[0] as f32 * af).min(255.0) as u8;
            dst_px[1] = (src_px[1] as f32 * af).min(255.0) as u8;
            dst_px[2] = (src_px[2] as f32 * af).min(255.0) as u8;
            dst_px[3] = a;
        }
    }
    Image::from_rgba8(buf)
}

pub fn hex_color(hex: &str) -> Color {
    let s = hex.trim().trim_start_matches('#');
    if s.len() >= 6 {
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(120);
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(180);
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(240);
        Color::from_rgba8(r, g, b, 255)
    } else {
        Color::from_rgba8(56, 189, 248, 255)
    }
}

fn with_alpha(c: Color, alpha: f32) -> Color {
    Color::from_rgba(c.red(), c.green(), c.blue(), (c.alpha() * alpha).clamp(0.0, 1.0))
        .unwrap_or(Color::TRANSPARENT)
}

fn draw_mini_heart(pixmap: &mut Pixmap, ss: f32, cx: f32, cy: f32, r: f32, col: Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy + r * 0.95);
    pb.cubic_to(
        cx - r * 1.15,
        cy + r * 0.15,
        cx - r * 1.25,
        cy - r * 0.95,
        cx,
        cy - r * 0.25,
    );
    pb.cubic_to(
        cx + r * 1.25,
        cy - r * 0.95,
        cx + r * 1.15,
        cy + r * 0.15,
        cx,
        cy + r * 0.95,
    );
    pb.close();
    fill_path(pixmap, ss, &pb, col);
}

#[allow(clippy::too_many_arguments)]
fn fill_linear_gradient_rect(
    pixmap: &mut Pixmap,
    ss: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    gx0: f32,
    gy0: f32,
    gx1: f32,
    gy1: f32,
    c0: Color,
    c1: Color,
) {
    if w <= 0.2 || h <= 0.2 {
        return;
    }
    let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) else {
        return;
    };
    let p0 = Point::from_xy(gx0, gy0);
    let p1 = Point::from_xy(gx1, gy1);
    let Some(shader) = LinearGradient::new(
        p0,
        p1,
        vec![GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)],
        SpreadMode::Pad,
        Transform::identity(),
    ) else {
        return;
    };
    let mut paint = Paint::default();
    paint.shader = shader;
    paint.anti_alias = true;
    pixmap.fill_rect(rect, &paint, Transform::from_scale(ss, ss), None);
}

/// Draws a character either trudging hard forward against a strong right-to-left headwind
/// OR tumbling airborne backward after being blown away by a sudden gust!
#[allow(clippy::too_many_arguments)]
fn draw_headwind_actor(
    pixmap: &mut Pixmap,
    ss: f32,
    spec: &ActorSpec,
    rt: &ActorRuntime,
    cx: f32,
    bottom_y: f32,
    draw_h: f32,
    hw_strength: f32,
    is_dark: bool,
) {
    let scale = draw_h / 31.0;
    let base_y = bottom_y - rt.hw_air_y;

    // Ground shadow shrinks smoothly as character is blown airborne
    let shadow_s = (1.0 - rt.hw_air_y / (22.0 * scale)).clamp(0.32, 1.0);
    let shadow_col = if is_dark {
        Color::from_rgba8(0, 0, 0, 105)
    } else {
        Color::from_rgba8(0, 0, 0, 38)
    };
    draw_ellipse_fill(
        pixmap,
        ss,
        cx,
        bottom_y,
        8.0 * scale * shadow_s,
        1.5 * shadow_s,
        shadow_col,
    );

    // Slipstream wake behind character when blown airborne OR straining hard against the gale
    if rt.hw_blown {
        draw_tapered_lance(
            pixmap,
            ss,
            cx + 18.0 * scale,
            base_y - draw_h * 0.48,
            cx,
            base_y - draw_h * 0.48,
            2.2 * scale,
            with_alpha(spec.glow, 0.72),
        );
    } else if hw_strength > 0.25 {
        for k in 0..2 {
            let ly = base_y - draw_h * (0.34 + k as f32 * 0.28);
            draw_tapered_lance(
                pixmap,
                ss,
                cx + 11.0 * scale,
                ly,
                cx - 9.0 * scale,
                ly,
                0.95 * scale,
                with_alpha(spec.glow, 0.45 * hw_strength),
            );
        }
    }

    let (final_lean, far_hip, far_knee, near_hip, near_knee, scale_x, scale_y) = if rt.hw_blown {
        // Blown away! Tumbling spin + wildly dangling/flailing legs!
        let flail = (rt.phase * 1.9).sin() * 0.55;
        (
            rt.hw_spin,
            -0.35 + flail,
            0.55,
            0.35 - flail,
            0.55,
            1.02,
            0.98,
        )
    } else {
        // Struggling walk leaning heavily forward INTO the right-to-left headwind!
        let s = (rt.phase * 1.35).sin();
        let s2 = (rt.phase * 1.35 + std::f32::consts::PI).sin();
        let shiver = (rt.phase * 3.1).sin() * 0.03 * hw_strength;
        (
            0.22 + hw_strength * 0.14 + shiver,
            s2 * 0.85,
            (-s2).max(0.0) * 0.88 + 0.22,
            s * 0.85,
            (-s).max(0.0) * 0.88 + 0.22,
            1.04,
            0.95,
        )
    };

    let bob_y = if rt.hw_blown {
        0.0
    } else {
        (rt.phase * 2.7).sin().abs() * 1.6 * scale
    };
    let y_draw = base_y - bob_y;

    match &spec.visual {
        ActorVisual::Puppet { upper, full, .. } => {
            if let Some(up) = upper.as_ref() {
                let aspect = up.pixmap.width() as f32 / up.pixmap.height().max(1) as f32;
                let draw_w = draw_h * aspect;
                let left_x = -draw_w * 0.5;
                let top_y = -draw_h + 1.0;
                let hip_x = left_x + draw_w * spec.hip_x;
                let hip_y = top_y + draw_h * spec.hip_y;

                if rt.hw_blown {
                    // Rotate whole tumbling body cleanly around torso center!
                    if let Some(sp) = full.as_ref().or(upper.as_ref()) {
                        let f_asp = sp.pixmap.width() as f32 / sp.pixmap.height().max(1) as f32;
                        draw_sprite_transformed(
                            pixmap,
                            ss,
                            &sp.pixmap,
                            cx,
                            y_draw - draw_h * 0.5,
                            draw_h * f_asp,
                            draw_h,
                            scale_x,
                            scale_y,
                            final_lean,
                        );
                    }
                } else {
                    draw_articulated_leg(
                        pixmap,
                        ss,
                        cx,
                        y_draw,
                        scale_x,
                        scale_y,
                        hip_x - 1.2 * scale,
                        hip_y,
                        scale,
                        far_hip,
                        far_knee,
                        spec.far_leg,
                        spec.far_boot,
                        spec.style,
                    );
                    draw_articulated_leg(
                        pixmap,
                        ss,
                        cx,
                        y_draw,
                        scale_x,
                        scale_y,
                        hip_x + 0.8 * scale,
                        hip_y,
                        scale,
                        near_hip,
                        near_knee,
                        spec.leg_color,
                        spec.boot,
                        spec.style,
                    );

                    let px_w = up.pixmap.width() as f32;
                    let px_h = up.pixmap.height() as f32;
                    let img_sx = draw_w / px_w;
                    let img_sy = draw_h / px_h;
                    let ts = Transform::from_translate(left_x - hip_x, top_y - hip_y)
                        .pre_scale(img_sx, img_sy)
                        .post_rotate(final_lean.to_degrees())
                        .post_translate(hip_x, hip_y)
                        .post_scale(scale_x, scale_y)
                        .post_translate(cx, y_draw)
                        .post_scale(ss, ss);
                    pixmap.draw_pixmap(
                        0,
                        0,
                        up.pixmap.as_ref(),
                        &PixmapPaint {
                            opacity: 1.0,
                            blend_mode: tiny_skia::BlendMode::SourceOver,
                            quality: FilterQuality::Bilinear,
                        },
                        ts,
                        None,
                    );
                }
            } else if let Some(sp) = full.as_ref() {
                let aspect = sp.pixmap.width() as f32 / sp.pixmap.height().max(1) as f32;
                draw_sprite_transformed(
                    pixmap,
                    ss,
                    &sp.pixmap,
                    cx,
                    y_draw - draw_h * 0.5,
                    draw_h * aspect,
                    draw_h,
                    scale_x,
                    scale_y,
                    final_lean,
                );
            }
        }
        ActorVisual::SpriteSheet {
            sheet,
            frame_w,
            frame_h,
            fps,
            row_run,
            row_jump,
            ..
        } => {
            let (row, count) = if rt.hw_blown { *row_jump } else { *row_run };
            let col = if count > 1 {
                ((rt.timer * *fps) as u32) % count
            } else {
                0
            };
            let fw = (*frame_w).max(1);
            let fh = (*frame_h).max(1);
            if let Some(sub) = crop_pixmap(&sheet.pixmap, col * fw, row * fh, fw, fh) {
                let draw_w = draw_h * (fw as f32 / fh as f32);
                draw_sprite_transformed(
                    pixmap,
                    ss,
                    &sub,
                    cx,
                    y_draw - draw_h * 0.5,
                    draw_w,
                    draw_h,
                    scale_x,
                    scale_y,
                    final_lean,
                );
            }
        }
        ActorVisual::Animated { frames } => {
            if !frames.is_empty() {
                let fr = &frames[rt.anim_frame_idx % frames.len()];
                let aspect = fr.pixmap.width() as f32 / fr.pixmap.height().max(1) as f32;
                draw_sprite_transformed(
                    pixmap,
                    ss,
                    &fr.pixmap,
                    cx,
                    y_draw - draw_h * 0.5,
                    draw_h * aspect,
                    draw_h,
                    scale_x,
                    scale_y,
                    final_lean,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wind_tunnel_cycles_airflow_and_swaps_character_vertical_order() {
        let mut engine = ChibiEngine::new();
        let settings = AppSettings::default();
        let (w, h) = engine.compute_wind_tunnel_size(&settings);
        assert!(w >= 62.0 && w <= 72.0 && h >= 176.0);

        let mut seen_up = false;
        let mut seen_zero = false;
        let mut seen_down = false;
        let mut orders: std::collections::HashSet<Vec<String>> = std::collections::HashSet::new();

        for _ in 0..360 {
            let (_img, rw, rh) = engine.step_and_render_wind_tunnel(0.04, &settings, 20.0, true, false);
            assert_eq!(rw, w);
            assert_eq!(rh, h);
            if engine.wind_dir > 0.5 {
                seen_up = true;
            } else if engine.wind_dir.abs() < 0.25 {
                seen_zero = true;
            } else if engine.wind_dir < -0.5 {
                seen_down = true;
            }
            let mut ranked: Vec<(String, f32)> = engine
                .runtimes
                .iter()
                .map(|(k, r)| (k.clone(), r.wt_y))
                .collect();
            ranked.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            orders.insert(ranked.into_iter().map(|(k, _)| k).collect());
        }

        assert!(seen_up, "wind tunnel should visit updraft regime");
        assert!(seen_zero, "wind tunnel should visit zero-G float regime");
        assert!(seen_down, "wind tunnel should visit downdraft regime");
        assert!(
            orders.len() >= 3,
            "characters should freely cross and swap vertical order (got {} distinct orders)",
            orders.len()
        );
    }

    #[test]
    fn horizontal_headwind_struggles_and_blows_characters_away() {
        let mut engine = ChibiEngine::new();
        let settings = AppSettings::default();
        engine.set_combo_tier(3);
        engine.set_typing_intensity(0.95);

        let mut saw_blown = false;
        let mut saw_pushed_left = false;
        for _ in 0..220 {
            let (_img, rw, rh) = engine.step_and_render(0.03, &settings, 15.0, true, false);
            assert!(rw > 100.0 && rh >= 40.0);
            for rt in engine.runtimes.values() {
                if rt.hw_blown && rt.hw_air_y > 1.0 {
                    saw_blown = true;
                }
                if rt.hw_offset_x < -4.0 {
                    saw_pushed_left = true;
                }
            }
        }
        assert!(engine.hw_wind_strength > 0.7);
        assert!(saw_pushed_left, "headwind should resist forward movement");
        assert!(saw_blown, "random headwind gusts should blow characters airborne");
    }

    #[test]
    fn mail_hold_synchronizes_all_actors_in_unified_formation() {
        let mut engine = ChibiEngine::new();
        let settings = AppSettings::default();
        // Warm up runtimes in random positions first
        for _ in 0..30 {
            let _ = engine.step_and_render(0.03, &settings, 10.0, true, false);
        }
        // Trigger mail hold and run 5.4s (well beyond single 3.2s cycle)
        engine.set_mail_hold(Some(ChibiEvent::MailFeishu), MsgAppKind::Feishu);
        for _ in 0..180 {
            let _ = engine.step_and_render(0.03, &settings, 10.0, true, false);
        }
        let mut xs: Vec<f32> = Vec::new();
        let mut timers: Vec<f32> = Vec::new();
        for rt in engine.runtimes.values() {
            assert_eq!(rt.action, ActorAction::MailCarryFeishu);
            assert_eq!(rt.patrol_dir, 1.0);
            xs.push(rt.patrol_x);
            timers.push(rt.timer);
        }
        assert_eq!(xs.len(), BUILTIN_PRESETS.len());
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in xs.windows(2) {
            assert!(
                pair[1] - pair[0] >= 26.0,
                "actors should fan out into non-overlapping squad formation: {:?}",
                xs
            );
        }
        let t0 = timers[0];
        for t in timers {
            assert!((t - t0).abs() < 0.001, "all actors must stay in exact timer lockstep");
        }
    }

    #[test]
    fn all_builtin_characters_decode_and_render_exclusive_skills() {
        let mut engine = ChibiEngine::new();
        let settings = AppSettings::default();
        assert_eq!(BUILTIN_PRESETS.len(), 6);
        assert_eq!(engine.active_count(&settings), 6);

        for preset in BUILTIN_PRESETS {
            let spec = engine
                .builtins
                .get(&preset.key)
                .expect("every builtin preset must be loaded into engine.builtins");
            match &spec.visual {
                ActorVisual::Puppet { upper, full, .. } => {
                    let up = upper.as_ref().expect("builtin upper sprite must decode");
                    let fl = full.as_ref().expect("builtin full sprite must decode");
                    assert_eq!(up.pixmap.height(), 384, "{} upper height", preset.id);
                    assert_eq!(fl.pixmap.height(), 384, "{} full height", preset.id);
                    assert!(up.pixmap.width() > 100 && fl.pixmap.width() > 100);
                }
                _ => panic!("builtin {} should be a Puppet", preset.id),
            }
        }

        // Exercise every new exclusive preview skill + guardian render cleanly
        for (tgt, act) in [
            ("frieren", "frieren_zoltraak"),
            ("frieren", "frieren_flower"),
            ("frieren", "frieren_mimic"),
            ("frieren", "frieren_sleepy"),
            ("lanyangyang", "lan_nap"),
            ("lanyangyang", "lan_snack"),
            ("lanyangyang", "lan_panic"),
            ("lanyangyang", "lan_bounce"),
        ] {
            engine.set_action_preview(tgt, act);
            for _ in 0..25 {
                let (_img, w, h) = engine.step_and_render(0.05, &settings, 15.0, true, false);
                assert!(w > 180.0 && h >= 44.0);
            }
        }
        for key in ["frieren", "lanyangyang"] {
            for pose in 0..4u8 {
                let img = engine.render_guardian(key, 1.25, pose, false, false, false, true);
                assert_eq!(img.size().width, 96);
                assert_eq!(img.size().height, 96);
            }
        }
    }

    #[test]
    fn custom_app_mail_hold_uses_override_icon_instead_of_feishu() {
        let mut engine = ChibiEngine::new();
        engine.set_mail_hold_source(
            Some(ChibiEvent::MailFeishu),
            MsgAppKind::Other,
            "custom:antigravity",
            &["Antigravity.exe".to_string()],
            "#8b5cf6",
        );
        let ov = engine
            .active_override_icon()
            .expect("custom app must populate active_override_icon");
        let icons = AppIconSet {
            feishu: &engine.feishu_icon,
            wechat: &engine.wechat_icon,
            active_override: Some(ov),
            active_app: engine.mail_app_kind,
            accent: hex_color(&engine.mail_accent_hex),
        };
        assert!(
            std::ptr::eq(icons.for_app(MsgAppKind::Feishu), ov),
            "MailCarryFeishu must render custom app override icon instead of Feishu"
        );
        assert!(
            !std::ptr::eq(icons.for_app(MsgAppKind::Feishu), &engine.feishu_icon),
            "override icon pointer must not point to feishu_icon"
        );
    }
}
