use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MsgAppKind {
    Feishu,
    WeChat,
    Other,
}

impl MsgAppKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Feishu => "feishu",
            Self::WeChat => "wechat",
            Self::Other => "other",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Feishu => "飞书",
            Self::WeChat => "微信",
            Self::Other => "消息",
        }
    }

    pub fn default_process_hints(&self) -> Vec<String> {
        match self {
            Self::Feishu => vec!["feishu".into(), "lark".into()],
            Self::WeChat => vec!["weixin".into(), "wechat".into()],
            Self::Other => Vec::new(),
        }
    }
}

/// Extracts the lowercase MSIX `PackageFamilyName` (`<Name>_<PublisherId>`) from a
/// Windows Store executable path like:
/// `C:\Program Files\WindowsApps\OpenAI.Codex_26.1120.6357.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe`
/// -> `Some("openai.codex_2p2nqsd0c76g0")`.
pub fn extract_msix_package_family_from_path(exe_path: &str) -> Option<String> {
    let lower = exe_path.replace('/', "\\").to_ascii_lowercase();
    let marker = "\\windowsapps\\";
    let start = lower.find(marker)? + marker.len();
    let rest = &lower[start..];
    let folder = rest.split('\\').next()?.trim();
    if folder.is_empty() {
        return None;
    }
    let (before_pub, pub_id) = folder.rsplit_once("__")?;
    let pkg_name = before_pub.split('_').next()?.trim();
    let pub_id = pub_id.trim();
    if pkg_name.is_empty() || pub_id.is_empty() {
        return None;
    }
    Some(format!("{}_{}", pkg_name, pub_id))
}

/// Known exe-stem -> AUMID aliases for popular Microsoft Store / MSIX desktop apps whose
/// package family name differs from their `.exe` name (e.g. `ChatGPT.exe` inside `OpenAI.Codex`).
pub fn known_aumid_aliases_for_stem(stem: &str) -> &'static [&'static str] {
    match stem
        .trim()
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE")
        .to_ascii_lowercase()
        .as_str()
    {
        "chatgpt" | "codex" => &["openai.codex", "openai.chatgpt"],
        "olk" | "hxoutlook" | "outlook" => &["microsoft.outlookforwindows", "outlook"],
        "ms-teams" | "teams" => &["msteams", "teams"],
        "whatsapp" => &["whatsappdesktop", "whatsapp"],
        "telegram" => &["telegram.telegramdesktop", "telegram"],
        _ => &[],
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchedAppSource {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    #[serde(default)]
    pub process_hints: Vec<String>,
    #[serde(default)]
    pub aumid_hints: Vec<String>,
    #[serde(default)]
    pub accent_hex: String,
    #[serde(default)]
    pub builtin: bool,
}

impl WatchedAppSource {
    pub fn app_kind(&self) -> MsgAppKind {
        match self.id.as_str() {
            "feishu" => MsgAppKind::Feishu,
            "wechat" => MsgAppKind::WeChat,
            _ => MsgAppKind::Other,
        }
    }

    pub fn effective_accent_hex(&self) -> &str {
        if !self.accent_hex.trim().is_empty() {
            self.accent_hex.as_str()
        } else {
            match self.id.as_str() {
                "feishu" => "#0ea5e9",
                "wechat" => "#10b981",
                "qq" => "#38bdf8",
                "dingtalk" => "#3b82f6",
                "wecom" => "#2563eb",
                "teams" => "#818cf8",
                "slack" => "#f43f5e",
                "discord" => "#6366f1",
                _ => "#38bdf8",
            }
        }
    }

    pub fn matches_process(&self, proc_name: &str) -> bool {
        let stem = proc_name
            .trim()
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .to_ascii_lowercase();
        if stem.is_empty() {
            return false;
        }
        self.process_hints.iter().any(|h| {
            let hl = h
                .trim()
                .trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_ascii_lowercase();
            !hl.is_empty() && stem == hl
        })
    }

    pub fn matches_toast(&self, primary_id: &str, header_title: &str) -> bool {
        let pid_l = primary_id.trim().to_lowercase();
        let hdr_l = header_title.trim().to_lowercase();
        let exe_stem = primary_id
            .rsplit(|c| c == '\\' || c == '/')
            .next()
            .unwrap_or("")
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .to_ascii_lowercase();

        fn contains_bounded(haystack: &str, needle: &str) -> bool {
            let mut start = 0usize;
            while let Some(rel) = haystack[start..].find(needle) {
                let idx = start + rel;
                let before_ok = idx == 0
                    || !haystack[..idx]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphabetic());
                let end = idx + needle.len();
                let after_ok = end >= haystack.len()
                    || !haystack[end..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic());
                if before_ok && after_ok {
                    return true;
                }
                start = idx + 1;
            }
            false
        }

        for h in &self.aumid_hints {
            let hl = h.trim().to_lowercase();
            if hl.is_empty() {
                continue;
            }
            // Use ASCII word-boundary matching for short tokens (e.g. "qq") and dotted AUMIDs (e.g. "tencent.qq")
            // so "Tencent.QQMusic" never false-triggers QQ!
            if (hl.len() <= 3 || hl.contains('.')) && hl.is_ascii() {
                if exe_stem == hl
                    || contains_bounded(&pid_l, &hl)
                    || contains_bounded(&hdr_l, &hl)
                {
                    return true;
                }
            } else if pid_l.contains(&hl) || hdr_l.contains(&hl) {
                return true;
            }
        }

        for ph in &self.process_hints {
            for alias in known_aumid_aliases_for_stem(ph) {
                if contains_bounded(&pid_l, alias) || contains_bounded(&hdr_l, alias) {
                    return true;
                }
            }
        }

        if !exe_stem.is_empty() && self.matches_process(&exe_stem) {
            return true;
        }
        false
    }
}

pub fn default_watched_app_sources() -> Vec<WatchedAppSource> {
    vec![
        WatchedAppSource {
            id: "feishu".into(),
            name: "飞书".into(),
            enabled: true,
            process_hints: vec!["feishu".into(), "lark".into()],
            aumid_hints: vec!["feishu".into(), "lark".into(), "飞书".into()],
            accent_hex: "#0ea5e9".into(),
            builtin: true,
        },
        WatchedAppSource {
            id: "wechat".into(),
            name: "微信".into(),
            enabled: true,
            process_hints: vec!["weixin".into(), "wechat".into()],
            aumid_hints: vec!["weixin".into(), "wechat".into(), "微信".into()],
            accent_hex: "#10b981".into(),
            builtin: true,
        },
        WatchedAppSource {
            id: "qq".into(),
            name: "QQ".into(),
            enabled: false,
            process_hints: vec!["qq".into(), "qqnt".into()],
            aumid_hints: vec![
                "tencent.qq".into(),
                "\\qq.exe".into(),
                "qqnt".into(),
                "qq".into(),
            ],
            accent_hex: "#38bdf8".into(),
            builtin: true,
        },
        WatchedAppSource {
            id: "dingtalk".into(),
            name: "钉钉".into(),
            enabled: false,
            process_hints: vec!["dingtalk".into(), "dingtalklauncher".into()],
            aumid_hints: vec!["dingtalk".into(), "钉钉".into()],
            accent_hex: "#3b82f6".into(),
            builtin: true,
        },
        WatchedAppSource {
            id: "wecom".into(),
            name: "企业微信".into(),
            enabled: false,
            process_hints: vec!["wxwork".into(), "wecom".into()],
            aumid_hints: vec!["wxwork".into(), "wecom".into(), "企业微信".into()],
            accent_hex: "#2563eb".into(),
            builtin: true,
        },
        WatchedAppSource {
            id: "teams".into(),
            name: "Teams".into(),
            enabled: false,
            process_hints: vec!["ms-teams".into(), "teams".into()],
            aumid_hints: vec!["teams".into()],
            accent_hex: "#818cf8".into(),
            builtin: true,
        },
        WatchedAppSource {
            id: "slack".into(),
            name: "Slack".into(),
            enabled: false,
            process_hints: vec!["slack".into()],
            aumid_hints: vec!["slack".into()],
            accent_hex: "#f43f5e".into(),
            builtin: true,
        },
        WatchedAppSource {
            id: "discord".into(),
            name: "Discord".into(),
            enabled: false,
            process_hints: vec!["discord".into()],
            aumid_hints: vec!["discord".into()],
            accent_hex: "#6366f1".into(),
            builtin: true,
        },
    ]
}

pub fn make_custom_app_source(raw_name_or_exe: &str) -> Option<WatchedAppSource> {
    let trimmed = raw_name_or_exe.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean = trimmed
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(trimmed)
        .trim();
    let stem = clean
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE")
        .trim();
    if stem.is_empty() {
        return None;
    }
    let stem_l = stem.to_lowercase();
    // Map to a built-in preset if the user picked/typed a known app name!
    for mut preset in default_watched_app_sources() {
        if preset.id == stem_l
            || preset.name.eq_ignore_ascii_case(stem)
            || preset.matches_process(stem)
        {
            preset.enabled = true;
            return Some(preset);
        }
    }
    let slug: String = stem_l
        .chars()
        .map(|c| if c.is_alphanumeric() || !c.is_ascii() { c } else { '_' })
        .collect();
    if slug.is_empty() {
        return None;
    }
    let palette = ["#38bdf8", "#a78bfa", "#34d399", "#fbbf24", "#fb7185", "#60a5fa"];
    let hash = slug.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    let accent = palette[hash % palette.len()].to_string();
    let mut display = stem.to_string();
    if display.is_ascii() && display.chars().all(|c| !c.is_uppercase()) {
        if let Some(first) = display.chars().next() {
            display = first.to_uppercase().collect::<String>() + &display[first.len_utf8()..];
        }
    }
    let mut aumid_hints = vec![stem_l.clone()];
    for alias in known_aumid_aliases_for_stem(&stem_l) {
        if !aumid_hints.iter().any(|h| h == alias) {
            aumid_hints.push((*alias).to_string());
        }
    }
    Some(WatchedAppSource {
        id: format!("custom:{}", slug),
        name: display,
        enabled: true,
        process_hints: vec![stem_l],
        aumid_hints,
        accent_hex: accent,
        builtin: false,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingMessage {
    pub id: String,
    pub app_kind: MsgAppKind,
    #[serde(default)]
    pub app_id: String,
    pub app_name: String,
    pub process_hints: Vec<String>,
    #[serde(default)]
    pub accent_hex: String,
    pub sender: String,
    pub body: String,
    pub is_vip: bool,
    pub merged_count: u32,
    pub received_at: i64,
    pub is_fallback_flash: bool,
}

impl IncomingMessage {
    pub fn resolved_app_id(&self) -> &str {
        if !self.app_id.trim().is_empty() {
            self.app_id.as_str()
        } else {
            self.app_kind.as_str()
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_vip_keywords() -> String {
    "@我, @你, 紧急, 线上, 报警".to_string()
}

fn default_spam_fold_threshold() -> u8 {
    4
}

fn default_snooze_mins() -> u8 {
    10
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub watch_feishu: bool,
    #[serde(default = "default_true")]
    pub watch_wechat: bool,
    #[serde(default)]
    pub watch_other_apps: bool,
    /// Dynamic multi-source app list (built-in presets + user-added desktop apps)
    #[serde(default)]
    pub sources: Vec<WatchedAppSource>,
    /// Hide sender & body behind a playful disguise until cursor hovers for 0.3s
    #[serde(default)]
    pub privacy_mode: bool,
    /// During high typing combo (>= 15x), quietly park normal messages until typing pauses
    #[serde(default = "default_true")]
    pub flow_shield_on_combo: bool,
    /// Comma-separated VIP senders or urgent keywords (e.g. "@我, 老板, 线上, 紧急")
    #[serde(default = "default_vip_keywords")]
    pub vip_keywords: String,
    /// Trigger hilarious envelope-rain dodge animation + fold when >= N rapid msgs arrive from same sender
    #[serde(default = "default_spam_fold_threshold")]
    pub spam_fold_threshold: u8,
    /// Default snooze reminder delay in minutes
    #[serde(default = "default_snooze_mins")]
    pub snooze_mins: u8,
}

impl Default for MessageSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            watch_feishu: true,
            watch_wechat: true,
            watch_other_apps: false,
            sources: default_watched_app_sources(),
            privacy_mode: false,
            flow_shield_on_combo: true,
            vip_keywords: default_vip_keywords(),
            spam_fold_threshold: default_spam_fold_threshold(),
            snooze_mins: default_snooze_mins(),
        }
    }
}

impl MessageSettings {
    /// Returns the canonical merged source list (migrating legacy `watch_feishu`/`watch_wechat`
    /// settings cleanly and guaranteeing all built-in presets exist).
    pub fn resolved_sources(&self) -> Vec<WatchedAppSource> {
        let defaults = default_watched_app_sources();
        if self.sources.is_empty() {
            return defaults
                .into_iter()
                .map(|mut s| {
                    if s.id == "feishu" {
                        s.enabled = self.watch_feishu;
                    } else if s.id == "wechat" {
                        s.enabled = self.watch_wechat;
                    }
                    s
                })
                .collect();
        }
        let mut out = self.sources.clone();
        for def in defaults {
            if !out.iter().any(|s| s.id == def.id) {
                let mut added = def;
                if added.id == "feishu" {
                    added.enabled = self.watch_feishu;
                } else if added.id == "wechat" {
                    added.enabled = self.watch_wechat;
                }
                out.push(added);
            }
        }
        out
    }

    pub fn ensure_sources_initialized(&mut self) {
        self.sources = self.resolved_sources();
        if let Some(f) = self.sources.iter().find(|s| s.id == "feishu") {
            self.watch_feishu = f.enabled;
        }
        if let Some(w) = self.sources.iter().find(|s| s.id == "wechat") {
            self.watch_wechat = w.enabled;
        }
    }

    pub fn set_source_enabled(&mut self, id: &str, enabled: bool) {
        self.ensure_sources_initialized();
        if let Some(src) = self.sources.iter_mut().find(|s| s.id == id) {
            src.enabled = enabled;
        }
        if id == "feishu" {
            self.watch_feishu = enabled;
        } else if id == "wechat" {
            self.watch_wechat = enabled;
        }
    }

    pub fn enabled_sources(&self) -> Vec<WatchedAppSource> {
        if !self.enabled {
            return Vec::new();
        }
        self.resolved_sources()
            .into_iter()
            .filter(|s| s.enabled)
            .collect()
    }

    pub fn should_accept_app(&self, kind: MsgAppKind) -> bool {
        if !self.enabled {
            return false;
        }
        let sources = self.resolved_sources();
        match kind {
            MsgAppKind::Feishu => sources.iter().any(|s| s.id == "feishu" && s.enabled),
            MsgAppKind::WeChat => sources.iter().any(|s| s.id == "wechat" && s.enabled),
            MsgAppKind::Other => {
                self.watch_other_apps
                    || sources
                        .iter()
                        .any(|s| s.id != "feishu" && s.id != "wechat" && s.enabled)
            }
        }
    }

    pub fn matches_vip(&self, sender: &str, body: &str) -> bool {
        let sender_l = sender.to_lowercase();
        let body_l = body.to_lowercase();
        for raw in self
            .vip_keywords
            .split(|c| c == ',' || c == '，' || c == ';' || c == '；' || c == '\n')
        {
            let kw = raw.trim().to_lowercase();
            if kw.is_empty() {
                continue;
            }
            if sender_l.contains(&kw) || body_l.contains(&kw) {
                return true;
            }
        }
        false
    }
}

pub fn privacy_disguise_line(kind: MsgAppKind, is_vip: bool, merged_count: u32) -> &'static str {
    if is_vip {
        return "收到一条紧急密函（悬停偷看）";
    }
    if merged_count >= 3 {
        return "群里聊嗨啦（悬停偷看）";
    }
    match kind {
        MsgAppKind::Feishu => "有一条飞书悄悄话（悬停偷看）",
        MsgAppKind::WeChat => "收到一条神秘微信（悬停偷看）",
        MsgAppKind::Other => "有一条新消息（悬停偷看）",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedToastSource {
    pub app_id: String,
    pub app_kind: MsgAppKind,
    pub app_name: String,
    pub process_hints: Vec<String>,
    pub accent_hex: String,
}

/// Classifies a Windows Toast against the user's dynamic `WatchedAppSource` list first,
/// falling back to generic `classify_toast_app` when `watch_other_apps` is enabled.
pub fn classify_toast_against_sources(
    primary_id: &str,
    header_title: &str,
    sources: &[WatchedAppSource],
    watch_other_apps: bool,
) -> Option<MatchedToastSource> {
    let pid_l = primary_id.trim().to_lowercase();
    if pid_l.is_empty()
        || pid_l.contains("ledge")
        || pid_l.starts_with("windows.systemtoast")
        || pid_l.contains("softlanding")
        || pid_l.contains("securityandmaintenance")
        || pid_l.contains("cortana")
        || pid_l.contains("screenclipping")
        || pid_l.contains("desktopsticker")
        || pid_l.contains("filepicker")
        || pid_l.contains("realtek")
        || pid_l.contains("nvidia")
    {
        return None;
    }

    for src in sources {
        if src.matches_toast(primary_id, header_title) {
            if !src.enabled {
                return None;
            }
            return Some(MatchedToastSource {
                app_id: src.id.clone(),
                app_kind: src.app_kind(),
                app_name: src.name.clone(),
                process_hints: src.process_hints.clone(),
                accent_hex: src.effective_accent_hex().to_string(),
            });
        }
    }

    if !watch_other_apps {
        return None;
    }

    let (kind, name, hints) = classify_toast_app(primary_id, header_title)?;
    let app_id = match kind {
        MsgAppKind::Feishu => "feishu".to_string(),
        MsgAppKind::WeChat => "wechat".to_string(),
        MsgAppKind::Other => {
            if let Some(first) = hints.first() {
                format!("other:{}", first.to_lowercase())
            } else {
                "other".to_string()
            }
        }
    };
    Some(MatchedToastSource {
        app_id,
        app_kind: kind,
        app_name: name,
        process_hints: hints,
        accent_hex: "#38bdf8".into(),
    })
}

/// Classifies a Windows Notification `PrimaryId` (AUMID or executable path) and optional XML header
/// into a Ledge `MsgAppKind`, human-readable app name, and candidate process stems for window focus.
/// Returns `None` for ignored noisy Windows system shell / Ledge self toasts.
pub fn classify_toast_app(
    primary_id: &str,
    header_title: &str,
) -> Option<(MsgAppKind, String, Vec<String>)> {
    let pid_l = primary_id.trim().to_lowercase();
    let hdr_l = header_title.trim().to_lowercase();

    // Never reflect our own or noisy OS maintenance toasts
    if pid_l.is_empty()
        || pid_l.contains("ledge")
        || pid_l.starts_with("windows.systemtoast")
        || pid_l.contains("softlanding")
        || pid_l.contains("securityandmaintenance")
        || pid_l.contains("cortana")
        || pid_l.contains("screenclipping")
        || pid_l.contains("desktopsticker")
        || pid_l.contains("filepicker")
        || pid_l.contains("realtek")
        || pid_l.contains("nvidia")
    {
        return None;
    }

    if pid_l.contains("feishu")
        || pid_l.contains("lark")
        || pid_l.contains("飞书")
        || hdr_l.contains("飞书")
        || hdr_l.contains("feishu")
        || hdr_l.contains("lark")
    {
        return Some((
            MsgAppKind::Feishu,
            "飞书".into(),
            MsgAppKind::Feishu.default_process_hints(),
        ));
    }

    if pid_l.contains("weixin")
        || pid_l.contains("wechat")
        || pid_l.contains("微信")
        || hdr_l.contains("微信")
        || hdr_l.contains("wechat")
        || hdr_l.contains("weixin")
    {
        return Some((
            MsgAppKind::WeChat,
            "微信".into(),
            MsgAppKind::WeChat.default_process_hints(),
        ));
    }

    // Friendly mappings for common other desktop apps when `watch_other_apps` is enabled
    let (name, hints): (&str, Vec<&str>) = if pid_l.contains("dingtalk") || pid_l.contains("钉钉") {
        ("钉钉", vec!["dingtalk"])
    } else if pid_l.contains("tencent.qq") || pid_l.ends_with("\\qq.exe") || pid_l == "qq" {
        ("QQ", vec!["qq"])
    } else if pid_l.contains("discord") {
        ("Discord", vec!["discord"])
    } else if pid_l.contains("slack") {
        ("Slack", vec!["slack"])
    } else if pid_l.contains("teams") {
        ("Teams", vec!["ms-teams", "teams"])
    } else if pid_l.contains("openai.codex") || pid_l.contains("openai.chatgpt") || pid_l.contains("chatgpt") {
        ("ChatGPT", vec!["chatgpt", "codex"])
    } else if pid_l.contains("antigravity") {
        ("Antigravity", vec!["antigravity"])
    } else if pid_l.contains("telegram") {
        ("Telegram", vec!["telegram"])
    } else if pid_l.contains("outlook") || pid_l.contains("windowslive.mail") {
        ("邮件", vec!["olk", "outlook", "hxoutlook"])
    } else if pid_l.contains("chrome") {
        ("Chrome", vec!["chrome"])
    } else if pid_l.contains("msedge") || pid_l.contains("edge") {
        ("Edge", vec!["msedge"])
    } else if !header_title.trim().is_empty() {
        (header_title.trim(), vec![])
    } else {
        // Extract readable tail token from AUMID / path
        let tail = primary_id
            .rsplit(|c| c == '\\' || c == '/' || c == '!' || c == '.')
            .find(|seg| {
                let s = seg.trim();
                !s.is_empty()
                    && !s.eq_ignore_ascii_case("exe")
                    && !s.eq_ignore_ascii_case("app")
            })
            .unwrap_or("应用");
        if tail.starts_with("NotifyIconGeneratedAumid") {
            return Some((MsgAppKind::Other, "系统消息".into(), Vec::new()));
        }
        return Some((MsgAppKind::Other, tail.to_string(), vec![tail.to_lowercase()]));
    };

    Some((
        MsgAppKind::Other,
        name.to_string(),
        hints.into_iter().map(String::from).collect(),
    ))
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi_rel) = input[i..].find(';') {
                let entity = &input[i + 1..i + semi_rel];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                        u32::from_str_radix(&entity[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    _ if entity.starts_with('#') => {
                        entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i += semi_rel + 1;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Parses a Windows Toast XML payload into `(header_title, sender_title, body_text)`.
pub fn parse_windows_toast_xml(xml: &str) -> (String, String, String) {
    let mut header_title = String::new();
    // Optional <header ... title="..."/>
    if let Some(h_start) = xml.find("<header") {
        if let Some(h_end_rel) = xml[h_start..].find('>') {
            let tag = &xml[h_start..h_start + h_end_rel];
            for attr in ["title=\"", "title='"] {
                if let Some(a_idx) = tag.find(attr) {
                    let q = attr.chars().last().unwrap();
                    let val_start = a_idx + attr.len();
                    if let Some(val_end) = tag[val_start..].find(q) {
                        header_title = decode_xml_entities(tag[val_start..val_start + val_end].trim());
                        break;
                    }
                }
            }
        }
    }

    // Extract all <text ...>...</text> nodes cleanly
    let mut texts: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = xml[cursor..].find("<text") {
        let tag_start = cursor + rel;
        let after_name = tag_start + 5;
        // Ensure `<text>` or `<text ...>` (not `<textbox>`)
        let next_ch = xml[after_name..].chars().next();
        if !matches!(next_ch, Some('>') | Some(' ') | Some('\t') | Some('\r') | Some('\n') | Some('/')) {
            cursor = after_name;
            continue;
        }
        let Some(open_end_rel) = xml[tag_start..].find('>') else {
            break;
        };
        let open_end = tag_start + open_end_rel;
        // Skip self-closing `<text .../>`
        if xml[tag_start..open_end].trim_end().ends_with('/') {
            cursor = open_end + 1;
            continue;
        }
        let content_start = open_end + 1;
        let Some(close_rel) = xml[content_start..].find("</text>") else {
            break;
        };
        let raw_inner = &xml[content_start..content_start + close_rel];
        let cleaned = if let Some(inner_cdata) = raw_inner
            .trim()
            .strip_prefix("<![CDATA[")
            .and_then(|s| s.strip_suffix("]]>"))
        {
            inner_cdata.trim().to_string()
        } else {
            decode_xml_entities(raw_inner)
        };
        let collapsed: String = cleaned
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !collapsed.is_empty() {
            texts.push(collapsed);
        }
        cursor = content_start + close_rel + 7;
    }

    let sender = texts.first().cloned().unwrap_or_default();
    let body = if texts.len() > 1 {
        texts[1..].join(" · ")
    } else {
        String::new()
    };
    (header_title, sender, body)
}

fn is_wechat_timestamp_segment(seg: &str) -> bool {
    let s = seg.trim();
    if s.is_empty() {
        return false;
    }
    let is_hhmm = |t: &str| {
        t.len() == 5
            && t.as_bytes()[2] == b':'
            && t.as_bytes()[0].is_ascii_digit()
            && t.as_bytes()[1].is_ascii_digit()
            && t.as_bytes()[3].is_ascii_digit()
            && t.as_bytes()[4].is_ascii_digit()
    };
    let is_day = |t: &str| {
        matches!(
            t,
            "刚刚" | "今天" | "昨天" | "前天" | "星期一" | "星期二" | "星期三" | "星期四" | "星期五" | "星期六" | "星期日"
        ) || (t.contains('/') && t.chars().all(|c| c.is_ascii_digit() || c == '/'))
            || (t.ends_with('日') && t.contains('月'))
    };
    if is_hhmm(s) || is_day(s) {
        return true;
    }
    // e.g. "昨天 12:30" or "上午 10:15"
    let mut parts = s.split_whitespace();
    if let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) {
        if (is_day(a) || matches!(a, "上午" | "下午" | "晚上" | "凌晨" | "中午")) && is_hhmm(b) {
            return true;
        }
    }
    false
}

fn parse_unread_token(raw_tok: &str) -> Option<u32> {
    let tok = raw_tok.trim().trim_matches(|c| matches!(c, ',' | '，' | '·' | ';' | '；'));
    if tok.is_empty() {
        return None;
    }
    if let Some(prefix) = tok
        .strip_suffix("条未读")
        .or_else(|| tok.strip_suffix("条新消息"))
        .or_else(|| tok.strip_suffix("条消息"))
    {
        let digits: String = prefix.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            if n > 0 {
                return Some(n);
            }
        }
    }
    let low = tok.to_ascii_lowercase();
    if low == "未读" || low == "unread" || low == "有未读" {
        return Some(1);
    }
    if let Some(inner) = tok.strip_prefix('[').and_then(|s| s.strip_suffix("条]")) {
        if let Ok(n) = inner.parse::<u32>() {
            if n > 0 {
                return Some(n);
            }
        }
    }
    if low.ends_with("unread") && low.len() > 6 {
        let digits: String = low[..low.len() - 6]
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse::<u32>() {
            if n > 0 {
                return Some(n);
            }
        }
    }
    None
}

fn is_wechat_meta_tag(seg: &str) -> bool {
    matches!(
        seg.trim(),
        "已置顶" | "置顶" | "消息免打扰" | "已静音" | "免打扰" | "折叠"
    )
}

/// Parses a WeChat 4.x (`Weixin.exe`) UI Automation `mmui::ChatSessionCell` Name into
/// `(sender_name, unread_count, message_preview)`.
/// Supports BOTH comma-delimited (`"李四, 1条未读, 在吗?, 09:41"`) and space/newline-delimited
/// (`"李四 1条未读 在吗? 09:41"` / `"文件传输助手 昨天 1条未读"`) variants.
/// Returns `None` when the row has no unread indicator or is a muted chat without `@我`.
pub fn parse_wechat_uia_session_name(raw: &str) -> Option<(String, u32, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let has_at_me = trimmed.contains("@我") || trimmed.contains("有人@");
    if (trimmed.contains("消息免打扰") || trimmed.contains("已静音")) && !has_at_me {
        return None;
    }

    // Mode 1: Comma or newline separated segments (standard WeChat 4.x `mmui::ChatSessionCell` format!)
    if trimmed.contains(',') || trimmed.contains('，') || trimmed.contains('\n') {
        let raw_segs: Vec<&str> = trimmed
            .split(|c: char| matches!(c, ',' | '，' | '\n' | '\r'))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let mut unread_count = 0u32;
        let mut content_segs: Vec<&str> = Vec::new();
        for seg in raw_segs {
            if let Some(n) = parse_unread_token(seg) {
                unread_count = unread_count.max(n);
                continue;
            }
            if is_wechat_meta_tag(seg) || is_wechat_timestamp_segment(seg) {
                continue;
            }
            content_segs.push(seg);
        }
        if unread_count > 0 && !content_segs.is_empty() {
            let sender = content_segs[0].to_string();
            let body = if content_segs.len() > 1 {
                content_segs[1..].join(" ")
            } else {
                String::new()
            };
            return Some((sender, unread_count, body));
        }
    }

    // Mode 2: Whitespace-delimited tokens (e.g. "小陈 2条未读 下班吃火锅不 14:08" or "文件传输助手 昨天 1条未读")
    let tokens: Vec<&str> = trimmed
        .split(|c: char| c == '\n' || c == '\r' || c == '\t' || c == ' ')
        .map(|s| s.trim().trim_matches(|c| matches!(c, ',' | '，')))
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }

    let mut unread_idx: Option<usize> = None;
    let mut unread_count: u32 = 0;
    for (i, tok) in tokens.iter().enumerate() {
        if let Some(n) = parse_unread_token(tok) {
            unread_idx = Some(i);
            unread_count = n;
            break;
        }
    }

    let idx = unread_idx?;
    let before: Vec<&str> = tokens[..idx]
        .iter()
        .copied()
        .filter(|t| !is_wechat_meta_tag(t) && !is_wechat_timestamp_segment(t))
        .collect();
    let after: Vec<&str> = tokens[idx + 1..]
        .iter()
        .copied()
        .filter(|t| !is_wechat_meta_tag(t) && !is_wechat_timestamp_segment(t))
        .collect();

    if before.is_empty() {
        return None;
    }

    // If tokens follow the unread marker -> before is sender, after is body.
    // If unread marker is at the very end -> first token is sender, remaining `before` tokens are body!
    let (sender, body) = if !after.is_empty() {
        (before.join(" "), after.join(" "))
    } else if before.len() > 1 {
        (before[0].to_string(), before[1..].join(" "))
    } else {
        (before[0].to_string(), String::new())
    };
    Some((sender, unread_count, body))
}

/// Extracts an unread message counter from a desktop app window title,
/// e.g. `"(3) 飞书"`, `"飞书 (12)"`, `"[4] Feishu"`, `"微信 (2)"`.
pub fn extract_title_unread_count(title: &str) -> Option<u32> {
    let bytes = title.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let open = bytes[i];
        let close = match open {
            b'(' => b')',
            b'[' => b']',
            _ => {
                i += 1;
                continue;
            }
        };
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 1 && j < bytes.len() && (bytes[j] == close || bytes[j] == b'+') {
            let num_end = j;
            if bytes[j] == b'+' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == close {
                if let Ok(n) = title[i + 1..num_end].parse::<u32>() {
                    if (1..=9999).contains(&n) && !(2020..=2035).contains(&n) {
                        return Some(n);
                    }
                }
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_toast_xml_with_entities_and_header() {
        let xml = r#"<toast><header id="1" title="飞书" /><visual><binding template="ToastGeneric"><text>产品 · 林林</text><text>今晚 8 点前帮我看下 &quot;A &amp; B&quot; 接口&#x7684;字段</text></binding></visual></toast>"#;
        let (hdr, sender, body) = parse_windows_toast_xml(xml);
        assert_eq!(hdr, "飞书");
        assert_eq!(sender, "产品 · 林林");
        assert_eq!(body, "今晚 8 点前帮我看下 \"A & B\" 接口的字段");
    }

    #[test]
    fn classifies_feishu_wechat_and_ignores_os_noise() {
        let (k1, n1, h1) = classify_toast_app("com.bytedance.feishu", "").unwrap();
        assert_eq!(k1, MsgAppKind::Feishu);
        assert_eq!(n1, "飞书");
        assert!(h1.contains(&"feishu".to_string()));

        let (k2, n2, _) = classify_toast_app("WeixinShare_fv0hcek9q9tbw!WeixinShare", "").unwrap();
        assert_eq!(k2, MsgAppKind::WeChat);
        assert_eq!(n2, "微信");

        assert!(classify_toast_app("Windows.SystemToast.SoftLanding", "").is_none());
        assert!(classify_toast_app("ledge-native", "").is_none());
    }

    #[test]
    fn matches_vip_keywords_case_insensitively() {
        let cfg = MessageSettings::default();
        assert!(cfg.matches_vip("技术总监", "@你 线上报警快看"));
        assert!(cfg.matches_vip("老周", "紧急修复一下"));
        assert!(!cfg.matches_vip("小陈", "中午吃啥呀"));
    }

    #[test]
    fn parses_wechat_4_uia_session_names_and_skips_muted_unless_mentioned() {
        assert_eq!(
            parse_wechat_uia_session_name("小陈 2条未读 下班去吃火锅不 14:08"),
            Some(("小陈".into(), 2, "下班去吃火锅不".into()))
        );
        assert_eq!(
            parse_wechat_uia_session_name("李四, 1条未读, 在吗?, 09:41"),
            Some(("李四".into(), 1, "在吗?".into()))
        );
        assert_eq!(
            parse_wechat_uia_session_name("产品研发交流群, 3条未读, 张三: 大家下午好, 10:15"),
            Some(("产品研发交流群".into(), 3, "张三: 大家下午好".into()))
        );
        assert_eq!(
            parse_wechat_uia_session_name("文件传输助手 昨天 1条未读"),
            Some(("文件传输助手".into(), 1, "".into()))
        );
        assert_eq!(
            parse_wechat_uia_session_name("已置顶 研发大群 5条未读 消息免打扰 [有人@我] 线上告警 14:12"),
            Some(("研发大群".into(), 5, "[有人@我] 线上告警".into()))
        );
        assert_eq!(
            parse_wechat_uia_session_name("摸鱼群 12条未读 消息免打扰 哈哈哈哈 14:15"),
            None
        );
        assert_eq!(
            parse_wechat_uia_session_name("小陈 好的收到 14:05"),
            None
        );
    }

    #[test]
    fn extracts_unread_counts_from_window_titles() {
        assert_eq!(extract_title_unread_count("(3) 飞书"), Some(3));
        assert_eq!(extract_title_unread_count("飞书 (99+)"), Some(99));
        assert_eq!(extract_title_unread_count("[4] Feishu"), Some(4));
        assert_eq!(extract_title_unread_count("飞书 2026"), None);
        assert_eq!(extract_title_unread_count("Feishu (2026)"), None);
    }

    #[test]
    fn matches_multi_source_presets_and_custom_apps_precisely() {
        let mut cfg = MessageSettings::default();
        cfg.set_source_enabled("qq", true);
        cfg.set_source_enabled("dingtalk", true);
        let tg = make_custom_app_source("Telegram.exe").unwrap();
        assert_eq!(tg.id, "custom:telegram");
        cfg.sources.push(tg);
        let sources = cfg.resolved_sources();

        let qq = classify_toast_against_sources("Tencent.QQ.NT", "", &sources, false).unwrap();
        assert_eq!(qq.app_id, "qq");
        assert_eq!(qq.app_name, "QQ");

        // Must not false-match QQMusic!
        assert!(classify_toast_against_sources("Tencent.QQMusic", "", &sources, false).is_none());

        let dt = classify_toast_against_sources("C:\\Program Files\\DingTalk\\DingTalk.exe", "", &sources, false).unwrap();
        assert_eq!(dt.app_id, "dingtalk");
        assert_eq!(dt.app_name, "钉钉");

        let tgm = classify_toast_against_sources("Telegram.TelegramDesktop", "", &sources, false).unwrap();
        assert_eq!(tgm.app_id, "custom:telegram");
    }

    #[test]
    fn matches_msix_packaged_apps_with_mismatched_exe_and_package_names() {
        assert_eq!(
            extract_msix_package_family_from_path(
                r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1120.6357.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe"
            ),
            Some("openai.codex_2p2nqsd0c76g0".into())
        );

        // Even an already-saved legacy ChatGPT source with only aumid_hints=["chatgpt"] must match OpenAI.Codex!
        let legacy_chatgpt = WatchedAppSource {
            id: "custom:chatgpt".into(),
            name: "ChatGPT".into(),
            enabled: true,
            process_hints: vec!["chatgpt".into()],
            aumid_hints: vec!["chatgpt".into()],
            accent_hex: "#a78bfa".into(),
            builtin: false,
        };
        let sources = vec![legacy_chatgpt];
        let matched = classify_toast_against_sources(
            "OpenAI.Codex_2p2nqsd0c76g0!App",
            "",
            &sources,
            false,
        )
        .expect("OpenAI.Codex MSIX toast must match ChatGPT source");
        assert_eq!(matched.app_id, "custom:chatgpt");
        assert_eq!(matched.app_name, "ChatGPT");
    }
}
