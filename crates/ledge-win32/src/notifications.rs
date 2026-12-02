use ledge_core::{
    default_watched_app_sources, extract_msix_package_family_from_path, extract_title_unread_count,
    parse_wechat_uia_session_name, parse_windows_toast_xml, MsgAppKind, WatchedAppSource,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct ObservedToast {
    pub order_id: i64,
    pub primary_id: String,
    pub header_title: String,
    pub sender: String,
    pub body: String,
    pub arrival_unix_secs: i64,
}

#[derive(Debug, Clone)]
pub struct ObservedPopupAlert {
    pub app_id: String,
    pub app_kind: MsgAppKind,
    pub app_name: String,
    pub process_hints: Vec<String>,
    pub accent_hex: String,
    pub sender: String,
    pub body: String,
    pub is_fallback_flash: bool,
}

#[cfg(windows)]
#[derive(Debug, Clone)]
enum HookSignal {
    TaskbarFlash {
        proc_name: String,
        title_hint: String,
    },
    PopupShown {
        hwnd: isize,
        proc_name: String,
        title_hint: String,
    },
}

pub struct WinNotificationWatcher {
    db_path: Option<PathBuf>,
    last_order: i64,
    initialized: bool,
    last_toast_poll: Instant,
    /// Maps visible popup HWND -> last non-empty title_hint (ignores closing/resize animations!)
    seen_popups: HashMap<isize, String>,
    /// Tracks last observed main-window unread title counter per (app_id, hwnd)
    title_unreads: HashMap<(String, isize), u32>,
    /// Tracks WeChat 4.x UIA unread sessions: sender -> (unread_count, latest_body)
    wechat_uia_seen: HashMap<String, (u32, String)>,
    wechat_uia_seeded: bool,
    last_uia_poll: Instant,
    popup_cooldown: HashMap<String, Instant>,
    rich_recent: HashMap<String, Instant>,
    /// App IDs known to emit rich sender+body notifications (silences duplicate generic "收到新消息" flashes!)
    apps_with_rich_signal: HashSet<String>,
    /// Tracks when each watched app was last the foreground process (suppresses in-app reply/popover false triggers!)
    last_fg_seen: HashMap<String, Instant>,
    /// Live-discovered MSIX / packaged AUMID hints per watched `app_id` (e.g. ChatGPT.exe -> OpenAI.Codex_...!App)
    discovered_aumids: HashMap<String, Vec<String>>,
    last_aumid_probe: Instant,
    #[cfg(windows)]
    hook_rx: Option<Receiver<HookSignal>>,
    #[cfg(windows)]
    uia: Option<win_uia::UiaReader>,
}

fn filetime_to_unix_secs(ft: i64) -> i64 {
    // Windows FILETIME: 100ns intervals since 1601-01-01; Unix epoch offset = 11644473600s
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    if ft <= 0 {
        return SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
    }
    let secs = ft / 10_000_000;
    if secs > EPOCH_DIFF_SECS {
        secs - EPOCH_DIFF_SECS
    } else {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }
}

impl WinNotificationWatcher {
    pub fn new() -> Self {
        let db_path = Self::locate_wpn_path();
        #[cfg(windows)]
        let hook_rx = win_hooks::spawn_shell_and_popup_hooks();
        #[cfg(windows)]
        let uia = win_uia::UiaReader::new();
        let now = Instant::now();
        let mut w = Self {
            db_path,
            last_order: 0,
            initialized: false,
            last_toast_poll: now - Duration::from_secs(2),
            seen_popups: HashMap::new(),
            title_unreads: HashMap::new(),
            wechat_uia_seen: HashMap::new(),
            wechat_uia_seeded: false,
            last_uia_poll: now - Duration::from_secs(2),
            popup_cooldown: HashMap::new(),
            rich_recent: HashMap::new(),
            apps_with_rich_signal: HashSet::new(),
            last_fg_seen: HashMap::new(),
            discovered_aumids: HashMap::new(),
            last_aumid_probe: now - Duration::from_secs(30),
            #[cfg(windows)]
            hook_rx,
            #[cfg(windows)]
            uia,
        };
        w.seed_high_watermark();
        w
    }

    fn locate_wpn_path() -> Option<PathBuf> {
        #[cfg(windows)]
        {
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                let db = PathBuf::from(local)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Notifications")
                    .join("wpndatabase.db");
                if db.exists() {
                    return Some(db);
                }
            }
        }
        None
    }

    fn open_ro(&self) -> Option<rusqlite::Connection> {
        let path = self.db_path.as_ref()?;
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = rusqlite::Connection::open_with_flags(path, flags).ok()?;
        let _ = conn.busy_timeout(Duration::from_millis(80));
        let _ = conn.execute_batch("PRAGMA query_only = ON;");
        Some(conn)
    }

    fn seed_high_watermark(&mut self) {
        if let Some(conn) = self.open_ro() {
            if let Ok(max_ord) = conn.query_row(
                "SELECT COALESCE(MAX(\"Order\"), 0) FROM Notification WHERE Type = 'toast'",
                [],
                |row| row.get::<_, i64>(0),
            ) {
                self.last_order = max_ord;
                self.initialized = true;
            }
        }
        #[cfg(windows)]
        {
            let defaults = default_watched_app_sources();
            let snap = win_popup::scan_im_windows(&defaults);
            for p in snap.popups {
                self.seen_popups.insert(p.hwnd, p.title_hint);
            }
            for (app_id, _, _, _, _, hwnd, cnt) in snap.title_unreads {
                self.title_unreads.insert((app_id, hwnd), cnt);
            }
            if let (Some(uia), Some(wx_hwnd)) = (self.uia.as_ref(), snap.wechat_main_hwnd) {
                for (sender, cnt, body) in uia.read_wechat_unread_sessions(wx_hwnd) {
                    self.wechat_uia_seen.insert(sender, (cnt, body));
                }
                self.wechat_uia_seeded = true;
            }
        }
    }

    /// Marks that a rich Windows Toast or UIA message was observed for `app_id` so fallback
    /// flash/popup detectors won't emit a duplicate generic alert right beside it.
    pub fn note_toast_seen(&mut self, app_id: &str) {
        let key = app_id.to_string();
        self.rich_recent.insert(key.clone(), Instant::now());
        self.apps_with_rich_signal.insert(key);
    }

    /// Enriches enabled watched sources with live OS-discovered MSIX / packaged AUMIDs from running
    /// processes (e.g. `ChatGPT.exe` -> `OpenAI.Codex_2p2nqsd0c76g0!App`), cached for 10 seconds.
    pub fn enrich_sources(&mut self, sources: &[WatchedAppSource]) -> Vec<WatchedAppSource> {
        let now = Instant::now();
        let has_unprobed = sources
            .iter()
            .any(|s| s.enabled && !self.discovered_aumids.contains_key(&s.id));
        if has_unprobed || now.duration_since(self.last_aumid_probe) >= Duration::from_secs(10) {
            self.last_aumid_probe = now;
            for src in sources {
                if !src.enabled {
                    continue;
                }
                let found = discover_aumid_hints_for_processes(&src.process_hints);
                if !found.is_empty() {
                    let entry = self
                        .discovered_aumids
                        .entry(src.id.clone())
                        .or_default();
                    for h in found {
                        if !entry.iter().any(|e| e.eq_ignore_ascii_case(&h)) {
                            entry.push(h);
                        }
                    }
                } else {
                    self.discovered_aumids.entry(src.id.clone()).or_default();
                }
            }
        }
        sources
            .iter()
            .cloned()
            .map(|mut s| {
                if let Some(extra) = self.discovered_aumids.get(&s.id) {
                    for h in extra {
                        if !s.aumid_hints.iter().any(|x| x.eq_ignore_ascii_case(h)) {
                            s.aumid_hints.push(h.clone());
                        }
                    }
                }
                s
            })
            .collect()
    }

    /// WAL-safe incremental poll of Windows `wpndatabase.db` Toasts.
    /// Does NOT rely on NTFS `mtime`/`len` metadata (which Windows does not always flush
    /// on in-place WAL writes); instead runs a sub-millisecond indexed `MAX("Order")` check.
    pub fn poll_toasts(&mut self) -> Vec<ObservedToast> {
        let now = Instant::now();
        if now.duration_since(self.last_toast_poll) < Duration::from_millis(550) {
            return Vec::new();
        }
        self.last_toast_poll = now;

        if self.db_path.is_none() {
            self.db_path = Self::locate_wpn_path();
            if self.db_path.is_some() && !self.initialized {
                self.seed_high_watermark();
            }
            return Vec::new();
        }

        if !self.initialized {
            self.seed_high_watermark();
            return Vec::new();
        }

        let Some(conn) = self.open_ro() else {
            return Vec::new();
        };

        let max_ord: i64 = match conn.query_row(
            "SELECT COALESCE(MAX(\"Order\"), 0) FROM Notification WHERE Type = 'toast'",
            [],
            |row| row.get(0),
        ) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        };
        if max_ord <= self.last_order {
            return Vec::new();
        }

        let mut stmt = match conn.prepare(
            "SELECT n.\"Order\", COALESCE(h.PrimaryId, ''), n.Payload, COALESCE(n.ArrivalTime, 0)
             FROM Notification n
             LEFT JOIN NotificationHandler h ON n.HandlerId = h.RecordId
             WHERE n.Type = 'toast' AND n.\"Order\" > ?1
             ORDER BY n.\"Order\" ASC
             LIMIT 16",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        let mut out = Vec::new();
        if let Ok(rows) = stmt.query_map([self.last_order], |row| {
            let order_id: i64 = row.get(0)?;
            let primary_id: String = row.get(1)?;
            let payload: Option<Vec<u8>> = row.get(2)?;
            let arrival_ft: i64 = row.get(3)?;
            Ok((order_id, primary_id, payload, arrival_ft))
        }) {
            for item in rows.flatten() {
                let (order_id, primary_id, payload_opt, arrival_ft) = item;
                if order_id > self.last_order {
                    self.last_order = order_id;
                }
                let xml = payload_opt
                    .as_deref()
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .unwrap_or("");
                if xml.is_empty() {
                    continue;
                }
                let (header_title, sender, body) = parse_windows_toast_xml(xml);
                if sender.is_empty() && body.is_empty() {
                    continue;
                }
                out.push(ObservedToast {
                    order_id,
                    primary_id,
                    header_title,
                    sender,
                    body,
                    arrival_unix_secs: filetime_to_unix_secs(arrival_ft),
                });
            }
        }
        out
    }

    /// Multi-signal zero-injection detector for ALL enabled `WatchedAppSource` apps
    /// (Feishu, WeChat 4.x, QQ, DingTalk, WeCom, Teams, Slack, Discord, and custom apps):
    /// 1. Real-time `HSHELL_FLASH` (taskbar flash) & `EVENT_OBJECT_SHOW` hook events
    /// 2. DPI-normalized self-drawn corner popup scanner + UIA text scrape
    /// 3. Main window unread counter increases (`(3) 飞书` -> `(4) 飞书`)
    /// 4. Read-only Windows UI Automation on WeChat 4.x `会话` list (real sender + real preview!)
    pub fn poll_self_drawn_popups(
        &mut self,
        sources: &[WatchedAppSource],
    ) -> Vec<ObservedPopupAlert> {
        #[cfg(windows)]
        {
            let enabled: Vec<&WatchedAppSource> = sources.iter().filter(|s| s.enabled).collect();
            if enabled.is_empty() {
                if let Some(rx) = &self.hook_rx {
                    while rx.try_recv().is_ok() {}
                }
                return Vec::new();
            }

            let now = Instant::now();
            let mut alerts: Vec<ObservedPopupAlert> = Vec::new();
            let snap = win_popup::scan_im_windows(sources);
            let wechat_visible = snap.wechat_main_hwnd.is_some();
            if let Some(fg_id) = snap.fg_app_id.as_deref() {
                self.last_fg_seen.insert(fg_id.to_string(), now);
            }

            let wechat_src = enabled.iter().copied().find(|s| s.id == "wechat");

            // Drain real-time Win32 hook signals first so WeChat flashes can trigger an immediate UIA read!
            let mut hook_signals = Vec::new();
            if let Some(rx) = &self.hook_rx {
                while let Ok(sig) = rx.try_recv() {
                    hook_signals.push(sig);
                }
            }
            let wx_hook_triggered = wechat_src.is_some_and(|ws| {
                hook_signals.iter().any(|sig| match sig {
                    HookSignal::TaskbarFlash { proc_name, .. }
                    | HookSignal::PopupShown { proc_name, .. } => ws.matches_process(proc_name),
                })
            });

            // A. Read-only UI Automation for WeChat 4.x `会话` list (rich sender + message body!)
            let uia_elapsed = now.duration_since(self.last_uia_poll);
            let uia_due = uia_elapsed >= Duration::from_millis(1350)
                || (wx_hook_triggered && uia_elapsed >= Duration::from_millis(250));
            if let Some(ws) = wechat_src {
                if uia_due {
                    self.last_uia_poll = now;
                    if let (Some(uia), Some(wx_hwnd)) = (self.uia.as_ref(), snap.wechat_main_hwnd) {
                        let sessions = uia.read_wechat_unread_sessions(wx_hwnd);
                        let wx_active = self.is_app_recently_active(
                            "wechat",
                            snap.fg_app_id.as_deref(),
                            now,
                        );
                        if !self.wechat_uia_seeded {
                            for (sender, cnt, body) in sessions {
                                self.wechat_uia_seen.insert(sender, (cnt, body));
                            }
                            self.wechat_uia_seeded = true;
                        } else {
                            let mut live_senders = HashSet::new();
                            for (sender, cnt, body) in sessions {
                                live_senders.insert(sender.clone());
                                let changed = match self.wechat_uia_seen.get(&sender) {
                                    None => true,
                                    Some((prev_cnt, prev_body)) => {
                                        cnt > *prev_cnt || (!body.is_empty() && body != *prev_body)
                                    }
                                };
                                self.wechat_uia_seen.insert(sender.clone(), (cnt, body.clone()));
                                if changed && !wx_active {
                                    self.rich_recent.insert("wechat".into(), now);
                                    self.apps_with_rich_signal.insert("wechat".into());
                                    self.popup_cooldown.insert("wechat".into(), now);
                                    alerts.push(ObservedPopupAlert {
                                        app_id: ws.id.clone(),
                                        app_kind: MsgAppKind::WeChat,
                                        app_name: ws.name.clone(),
                                        process_hints: ws.process_hints.clone(),
                                        accent_hex: ws.effective_accent_hex().to_string(),
                                        sender,
                                        body,
                                        is_fallback_flash: false,
                                    });
                                }
                            }
                            self.wechat_uia_seen.retain(|k, _| live_senders.contains(k));
                        }
                    }
                }
            }

            // B. Process real-time Win32 hook signals (`HSHELL_FLASH` + `EVENT_OBJECT_SHOW`)
            for sig in hook_signals {
                match sig {
                    HookSignal::PopupShown {
                        hwnd,
                        proc_name,
                        title_hint,
                    } => {
                        let Some(src) = enabled.iter().copied().find(|s| s.matches_process(&proc_name)) else {
                            continue;
                        };
                        if self.is_app_recently_active(&src.id, snap.fg_app_id.as_deref(), now) {
                            continue;
                        }
                        if self.is_rich_suppressed(&src.id, now) || self.is_popup_cooled(&src.id, now) {
                            continue;
                        }
                        let kind = src.app_kind();
                        let (sender, body, is_rich) = self.extract_popup_text(hwnd, kind, &title_hint);
                        if !is_rich && self.should_suppress_generic_fallback(&src.id, wechat_visible) {
                            continue;
                        }
                        self.popup_cooldown.insert(src.id.clone(), now);
                        if is_rich {
                            self.rich_recent.insert(src.id.clone(), now);
                            self.apps_with_rich_signal.insert(src.id.clone());
                        }
                        alerts.push(ObservedPopupAlert {
                            app_id: src.id.clone(),
                            app_kind: kind,
                            app_name: src.name.clone(),
                            process_hints: src.process_hints.clone(),
                            accent_hex: src.effective_accent_hex().to_string(),
                            sender,
                            body,
                            is_fallback_flash: !is_rich,
                        });
                    }
                    HookSignal::TaskbarFlash {
                        proc_name,
                        title_hint,
                    } => {
                        let Some(src) = enabled.iter().copied().find(|s| s.matches_process(&proc_name)) else {
                            continue;
                        };
                        if self.is_app_recently_active(&src.id, snap.fg_app_id.as_deref(), now)
                            || self.should_suppress_generic_fallback(&src.id, wechat_visible)
                        {
                            continue;
                        }
                        if self.is_rich_suppressed(&src.id, now) || self.is_popup_cooled(&src.id, now) {
                            continue;
                        }
                        self.popup_cooldown.insert(src.id.clone(), now);
                        alerts.push(ObservedPopupAlert {
                            app_id: src.id.clone(),
                            app_kind: src.app_kind(),
                            app_name: src.name.clone(),
                            process_hints: src.process_hints.clone(),
                            accent_hex: src.effective_accent_hex().to_string(),
                            sender: title_hint,
                            body: "收到新消息".into(),
                            is_fallback_flash: true,
                        });
                    }
                }
            }

            // C. DPI-normalized self-drawn popup scanner (fires on brand-new HWND or real title change, NEVER resize/fade-out!)
            let live_set: HashSet<isize> = snap.popups.iter().map(|p| p.hwnd).collect();
            self.seen_popups.retain(|h, _| live_set.contains(h));

            for p in snap.popups {
                let is_new_or_updated = match self.seen_popups.get(&p.hwnd) {
                    None => true,
                    Some(prev_title) => !p.title_hint.is_empty() && *prev_title != p.title_hint,
                };
                self.seen_popups.insert(p.hwnd, p.title_hint.clone());
                if !is_new_or_updated {
                    continue;
                }
                if self.is_app_recently_active(&p.app_id, snap.fg_app_id.as_deref(), now) {
                    continue;
                }
                if self.is_rich_suppressed(&p.app_id, now) || self.is_popup_cooled(&p.app_id, now) {
                    continue;
                }
                let (sender, body, is_rich) = self.extract_popup_text(p.hwnd, p.kind, &p.title_hint);
                if !is_rich && self.should_suppress_generic_fallback(&p.app_id, wechat_visible) {
                    continue;
                }
                self.popup_cooldown.insert(p.app_id.clone(), now);
                if is_rich {
                    self.rich_recent.insert(p.app_id.clone(), now);
                    self.apps_with_rich_signal.insert(p.app_id.clone());
                }
                alerts.push(ObservedPopupAlert {
                    app_id: p.app_id,
                    app_kind: p.kind,
                    app_name: p.app_name,
                    process_hints: p.process_hints,
                    accent_hex: p.accent_hex,
                    sender,
                    body,
                    is_fallback_flash: !is_rich,
                });
            }

            // D. Main window unread counter increase detector (only when no rich signal is active for this app!)
            let mut live_titles = HashSet::new();
            for (app_id, kind, app_name, process_hints, accent_hex, hwnd, cnt) in snap.title_unreads {
                live_titles.insert((app_id.clone(), hwnd));
                let prev = self.title_unreads.insert((app_id.clone(), hwnd), cnt);
                if let Some(old_cnt) = prev {
                    if cnt > old_cnt
                        && !self.is_app_recently_active(&app_id, snap.fg_app_id.as_deref(), now)
                        && !self.should_suppress_generic_fallback(&app_id, wechat_visible)
                        && !self.is_rich_suppressed(&app_id, now)
                        && !self.is_popup_cooled(&app_id, now)
                    {
                        self.popup_cooldown.insert(app_id.clone(), now);
                        alerts.push(ObservedPopupAlert {
                            app_id,
                            app_kind: kind,
                            app_name,
                            process_hints,
                            accent_hex,
                            sender: format!("{} 条未读", cnt),
                            body: "收到新消息".into(),
                            is_fallback_flash: true,
                        });
                    }
                }
            }
            self.title_unreads.retain(|k, _| live_titles.contains(k));

            alerts
        }
        #[cfg(not(windows))]
        {
            let _ = sources;
            Vec::new()
        }
    }

    #[cfg(windows)]
    fn is_rich_suppressed(&self, app_id: &str, now: Instant) -> bool {
        self.rich_recent
            .get(app_id)
            .map(|&t| now.duration_since(t) < Duration::from_secs(4))
            .unwrap_or(false)
    }

    #[cfg(windows)]
    fn is_popup_cooled(&self, app_id: &str, now: Instant) -> bool {
        self.popup_cooldown
            .get(app_id)
            .map(|&t| now.duration_since(t) < Duration::from_millis(2400))
            .unwrap_or(false)
    }

    #[cfg(windows)]
    fn should_suppress_generic_fallback(&self, app_id: &str, wechat_visible: bool) -> bool {
        if !self.apps_with_rich_signal.contains(app_id) {
            return false;
        }
        // For WeChat, if its main window is minimized/hidden to tray, UIA cannot see sessions,
        // so allow taskbar flash fallback while hidden. Once visible again, rich UIA takes over!
        if app_id == "wechat" && !wechat_visible {
            return false;
        }
        true
    }

    #[cfg(windows)]
    fn is_app_recently_active(
        &self,
        app_id: &str,
        fg_app_id: Option<&str>,
        now: Instant,
    ) -> bool {
        if fg_app_id == Some(app_id) {
            return true;
        }
        self.last_fg_seen
            .get(app_id)
            .map(|&t| now.duration_since(t) < Duration::from_millis(2200))
            .unwrap_or(false)
    }

    #[cfg(windows)]
    fn extract_popup_text(
        &self,
        hwnd: isize,
        kind: MsgAppKind,
        title_hint: &str,
    ) -> (String, String, bool) {
        if let Some(uia) = self.uia.as_ref() {
            if let Some((s, b)) = uia.read_popup_text(hwnd, kind) {
                return (s, b, true);
            }
        }
        let sender = if !title_hint.is_empty() {
            title_hint.to_string()
        } else {
            String::new()
        };
        (sender, "收到新消息".into(), false)
    }
}

/// Returns names of currently running enabled watched apps (zero injection).
pub fn probe_running_watched_sources(sources: &[WatchedAppSource]) -> Vec<String> {
    #[cfg(windows)]
    {
        win_popup::probe_running_watched_sources(sources)
    }
    #[cfg(not(windows))]
    {
        let _ = sources;
        Vec::new()
    }
}

/// Inspects running desktop processes matching `process_hints` and extracts their live OS
/// `AppUserModelId` and MSIX `PackageFamilyName` (handles apps like `ChatGPT.exe` inside
/// `OpenAI.Codex_...!App`, `olk.exe` inside `Microsoft.OutlookForWindows_...`, etc.).
pub fn discover_aumid_hints_for_processes(process_hints: &[String]) -> Vec<String> {
    #[cfg(windows)]
    {
        win_popup::discover_aumid_hints_for_processes(process_hints)
    }
    #[cfg(not(windows))]
    {
        let _ = process_hints;
        Vec::new()
    }
}

#[cfg(windows)]
fn clean_title_hint(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty()
        || t.eq_ignore_ascii_case("feishu")
        || t.eq_ignore_ascii_case("lark")
        || t == "飞书"
        || t == "微信"
        || t.eq_ignore_ascii_case("wechat")
        || t.eq_ignore_ascii_case("weixin")
        || t.eq_ignore_ascii_case("qq")
        || t == "钉钉"
        || t.eq_ignore_ascii_case("dingtalk")
        || t == "企业微信"
        || t == "新消息"
    {
        String::new()
    } else {
        t.to_string()
    }
}

#[cfg(windows)]
mod win_hooks {
    use super::{clean_title_hint, HookSignal};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::OnceLock;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow, GetMessageW,
        GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW, TranslateMessage,
        EVENT_OBJECT_SHOW, GWL_EXSTYLE, MSG, OBJID_WINDOW, WINDOW_EX_STYLE, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    const HSHELL_FLASH: usize = 0x8006; // HSHELL_REDRAW (6) | HSHELL_HIGHBIT (0x8000)
    const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
    const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

    static HOOK_TX: OnceLock<Sender<HookSignal>> = OnceLock::new();
    static SHELLHOOK_MSG: OnceLock<u32> = OnceLock::new();

    unsafe extern "system" fn shell_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(&sh_msg) = SHELLHOOK_MSG.get() {
            if msg == sh_msg && wparam.0 == HSHELL_FLASH {
                let target = HWND(lparam.0 as *mut core::ffi::c_void);
                let fg = GetForegroundWindow();
                if !target.is_invalid() && target != fg {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(target, Some(&mut pid));
                    if pid != 0 && pid != std::process::id() {
                        if let Some(pname) = crate::clipboard::process_name_by_pid(pid) {
                            let same_fg_proc = super::win_popup::foreground_process_name_of(fg)
                                .map(|fp| fp.eq_ignore_ascii_case(&pname))
                                .unwrap_or(false);
                            if !same_fg_proc {
                                let mut tbuf = [0u16; 128];
                                let tlen = GetWindowTextW(target, &mut tbuf) as usize;
                                let raw = String::from_utf16_lossy(&tbuf[..tlen]);
                                if let Some(tx) = HOOK_TX.get() {
                                    let _ = tx.send(HookSignal::TaskbarFlash {
                                        proc_name: pname,
                                        title_hint: clean_title_hint(&raw),
                                    });
                                }
                            }
                        }
                    }
                }
                return LRESULT(0);
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe extern "system" fn win_event_cb(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        if event != EVENT_OBJECT_SHOW || id_object != OBJID_WINDOW.0 || id_child != 0 {
            return;
        }
        let fg = GetForegroundWindow();
        if hwnd.is_invalid() || hwnd == fg || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return;
        }
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd);
        let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
        let lw = ((wr.right - wr.left) as f64 / scale).round() as i32;
        let lh = ((wr.bottom - wr.top) as f64 / scale).round() as i32;
        if !(140..=580).contains(&lw) || !(40..=360).contains(&lh) {
            return;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let is_popup_style = (ex & (WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0;
        if !is_popup_style || !super::win_popup::is_in_notification_corner(hwnd, &wr) {
            return;
        }
        let Some(pname) = crate::clipboard::process_name_by_pid(pid) else {
            return;
        };
        // CRITICAL: Never treat in-app reply/emoji/@mention/tooltip popovers of the active foreground app as new messages!
        if super::win_popup::foreground_process_name_of(fg)
            .map(|fp| fp.eq_ignore_ascii_case(&pname))
            .unwrap_or(false)
        {
            return;
        }
        let mut tbuf = [0u16; 128];
        let tlen = GetWindowTextW(hwnd, &mut tbuf) as usize;
        let raw = String::from_utf16_lossy(&tbuf[..tlen]);
        if let Some(tx) = HOOK_TX.get() {
            let _ = tx.send(HookSignal::PopupShown {
                hwnd: hwnd.0 as isize,
                proc_name: pname,
                title_hint: clean_title_hint(&raw),
            });
        }
    }

    pub fn spawn_shell_and_popup_hooks() -> Option<Receiver<HookSignal>> {
        let (tx, rx) = mpsc::channel();
        if HOOK_TX.set(tx).is_err() {
            return None;
        }
        let _ = std::thread::Builder::new()
            .name("ledge-notif-hooks".into())
            .spawn(move || unsafe {
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                let cls_name: Vec<u16> = "LedgeShellHookWnd\0".encode_utf16().collect();
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(shell_wnd_proc),
                    hInstance: hinst.into(),
                    lpszClassName: PCWSTR(cls_name.as_ptr()),
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);

                let hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(cls_name.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    hinst,
                    None,
                );
                if let Ok(h) = hwnd {
                    let sh_name: Vec<u16> = "SHELLHOOK\0".encode_utf16().collect();
                    let sh_msg = RegisterWindowMessageW(PCWSTR(sh_name.as_ptr()));
                    let _ = SHELLHOOK_MSG.set(sh_msg);
                    let _ = RegisterShellHookWindow(h);
                }

                let ev_hook = SetWinEventHook(
                    EVENT_OBJECT_SHOW,
                    EVENT_OBJECT_SHOW,
                    None,
                    Some(win_event_cb),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                );

                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if !ev_hook.is_invalid() {
                    let _ = UnhookWinEvent(ev_hook);
                }
            });
        Some(rx)
    }
}

#[cfg(windows)]
mod win_popup {
    use super::{clean_title_hint, extract_msix_package_family_from_path, extract_title_unread_count};
    use ledge_core::{MsgAppKind, WatchedAppSource};
    use std::collections::HashSet;
    use windows::core::{PCSTR, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    pub struct ScannedPopup {
        pub hwnd: isize,
        pub app_id: String,
        pub kind: MsgAppKind,
        pub app_name: String,
        pub process_hints: Vec<String>,
        pub accent_hex: String,
        pub title_hint: String,
    }

    pub struct ImWindowSnapshot {
        pub popups: Vec<ScannedPopup>,
        pub title_unreads: Vec<(String, MsgAppKind, String, Vec<String>, String, isize, u32)>,
        pub wechat_main_hwnd: Option<isize>,
        pub fg_app_id: Option<String>,
    }

    pub unsafe fn foreground_process_name_of(fg: HWND) -> Option<String> {
        if fg.is_invalid() {
            return None;
        }
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == 0 {
            return None;
        }
        crate::clipboard::process_name_by_pid(fg_pid)
    }

    pub unsafe fn is_in_notification_corner(hwnd: HWND, wr: &RECT) -> bool {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        let mw = (m.right - m.left).max(1);
        let mh = (m.bottom - m.top).max(1);
        let cx = (wr.left + wr.right) / 2;
        let cy = (wr.top + wr.bottom) / 2;
        let on_right_edge = cx >= m.left + (mw * 62) / 100;
        let in_bottom_or_top_corner =
            cy >= m.top + (mh * 60) / 100 || cy <= m.top + (mh * 28) / 100;
        on_right_edge && in_bottom_or_top_corner
    }

    pub fn probe_running_watched_sources(sources: &[WatchedAppSource]) -> Vec<String> {
        struct Ctx<'a> {
            sources: &'a [WatchedAppSource],
            found: Vec<String>,
        }
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut Ctx);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 {
                if let Some(p) = crate::clipboard::process_name_by_pid(pid) {
                    for s in ctx.sources {
                        if s.enabled && s.matches_process(&p) && !ctx.found.contains(&s.name) {
                            ctx.found.push(s.name.clone());
                        }
                    }
                }
            }
            BOOL(1)
        }
        let mut ctx = Ctx {
            sources,
            found: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
        }
        ctx.found
    }

    pub fn discover_aumid_hints_for_processes(process_hints: &[String]) -> Vec<String> {
        let norm_hints: Vec<String> = process_hints
            .iter()
            .map(|h| {
                h.trim()
                    .trim_end_matches(".exe")
                    .trim_end_matches(".EXE")
                    .to_ascii_lowercase()
            })
            .filter(|h| !h.is_empty())
            .collect();
        if norm_hints.is_empty() {
            return Vec::new();
        }

        type GetAumidFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u16) -> u32;
        let get_aumid_fn: Option<GetAumidFn> = unsafe {
            let k32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
            GetModuleHandleW(PCWSTR(k32.as_ptr()))
                .ok()
                .and_then(|hmod| {
                    GetProcAddress(hmod, PCSTR(b"GetApplicationUserModelId\0".as_ptr()))
                })
                .map(|p| std::mem::transmute::<_, GetAumidFn>(p))
        };

        struct Ctx<'a> {
            hints: &'a [String],
            seen_pids: HashSet<u32>,
            out: Vec<String>,
            get_aumid: Option<GetAumidFn>,
        }

        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut Ctx<'_>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || !ctx.seen_pids.insert(pid) {
                return BOOL(1);
            }
            let Some(pname) = crate::clipboard::process_name_by_pid(pid) else {
                return BOOL(1);
            };
            let pl = pname.to_ascii_lowercase();
            if !ctx.hints.iter().any(|h| h == &pl) {
                return BOOL(1);
            }
            let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return BOOL(1);
            };
            let mut push_unique = |val: String| {
                let v = val.trim().to_ascii_lowercase();
                if !v.is_empty() && !ctx.out.iter().any(|x| x == &v) {
                    ctx.out.push(v);
                }
            };
            // 1. Live OS AppUserModelId (exact match for MSIX/Store/packaged apps like OpenAI.Codex_...!App)
            if let Some(f) = ctx.get_aumid {
                let mut len: u32 = 260;
                let mut buf = [0u16; 260];
                if f(hproc, &mut len, buf.as_mut_ptr()) == 0 && len > 1 {
                    let s = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1)]);
                    if let Some((family, _)) = s.split_once('!') {
                        push_unique(family.to_string());
                    }
                    push_unique(s);
                }
            }
            // 2. Fallback: extract PackageFamilyName directly from WindowsApps\ executable path
            let mut pbuf = [0u16; 520];
            let mut plen = pbuf.len() as u32;
            if QueryFullProcessImageNameW(
                hproc,
                PROCESS_NAME_FORMAT(0),
                PWSTR(pbuf.as_mut_ptr()),
                &mut plen,
            )
            .is_ok()
                && plen > 0
            {
                let full_path = String::from_utf16_lossy(&pbuf[..plen as usize]);
                if let Some(fam) = extract_msix_package_family_from_path(&full_path) {
                    push_unique(fam);
                }
            }
            let _ = CloseHandle(hproc);
            BOOL(1)
        }

        let mut ctx = Ctx {
            hints: &norm_hints,
            seen_pids: HashSet::new(),
            out: Vec::new(),
            get_aumid: get_aumid_fn,
        };
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx<'_> as isize));
        }
        ctx.out
    }

    pub fn scan_im_windows(sources: &[WatchedAppSource]) -> ImWindowSnapshot {
        struct Ctx<'a> {
            fg: HWND,
            fg_app_id: Option<String>,
            sources: &'a [WatchedAppSource],
            popups: Vec<ScannedPopup>,
            title_unreads: Vec<(String, MsgAppKind, String, Vec<String>, String, isize, u32)>,
            wechat_main: Option<(isize, i64)>,
        }

        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = &mut *(lparam.0 as *mut Ctx);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return BOOL(1);
            }
            let Some(proc_name) = crate::clipboard::process_name_by_pid(pid) else {
                return BOOL(1);
            };
            let Some(src) = ctx
                .sources
                .iter()
                .find(|s| s.enabled && s.matches_process(&proc_name))
            else {
                return BOOL(1);
            };

            let kind = src.app_kind();
            let same_fg_app =
                hwnd == ctx.fg || ctx.fg_app_id.as_deref() == Some(src.id.as_str());

            let mut tbuf = [0u16; 128];
            let tlen = GetWindowTextW(hwnd, &mut tbuf) as usize;
            let raw_title = String::from_utf16_lossy(&tbuf[..tlen]);

            // Track main-window unread count changes only when the app is in background
            if !same_fg_app {
                if let Some(cnt) = extract_title_unread_count(&raw_title) {
                    ctx.title_unreads.push((
                        src.id.clone(),
                        kind,
                        src.name.clone(),
                        src.process_hints.clone(),
                        src.effective_accent_hex().to_string(),
                        hwnd.0 as isize,
                        cnt,
                    ));
                }
            }

            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }

            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                return BOOL(1);
            }
            let dpi = GetDpiForWindow(hwnd);
            let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
            let lw = ((wr.right - wr.left) as f64 / scale).round() as i32;
            let lh = ((wr.bottom - wr.top) as f64 / scale).round() as i32;

            // Identify largest visible non-minimized WeChat 4.x main window for read-only UIA session diff
            if src.id == "wechat" && lw >= 380 && lh >= 280 {
                let area = lw as i64 * lh as i64;
                let replace = ctx.wechat_main.map(|(_, a)| area > a).unwrap_or(true);
                if replace {
                    ctx.wechat_main = Some((hwnd.0 as isize, area));
                }
            }

            // Never classify ANY popup owned by the currently active foreground watched app as a new incoming notification!
            if same_fg_app {
                return BOOL(1);
            }

            // DPI-normalized self-drawn notification card bounds (works on 100%..200% scaling!)
            if !(140..=580).contains(&lw) || !(40..=360).contains(&lh) {
                return BOOL(1);
            }

            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let has_toast_ex =
                (ex & (WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0;
            if !has_toast_ex || !is_in_notification_corner(hwnd, &wr) {
                return BOOL(1);
            }

            ctx.popups.push(ScannedPopup {
                hwnd: hwnd.0 as isize,
                app_id: src.id.clone(),
                kind,
                app_name: src.name.clone(),
                process_hints: src.process_hints.clone(),
                accent_hex: src.effective_accent_hex().to_string(),
                title_hint: clean_title_hint(&raw_title),
            });
            BOOL(1)
        }

        let fg = unsafe { GetForegroundWindow() };
        let fg_app_id = unsafe {
            foreground_process_name_of(fg).and_then(|pname| {
                sources
                    .iter()
                    .find(|s| s.enabled && s.matches_process(&pname))
                    .map(|s| s.id.clone())
            })
        };
        let mut ctx = Ctx {
            fg,
            fg_app_id: fg_app_id.clone(),
            sources,
            popups: Vec::new(),
            title_unreads: Vec::new(),
            wechat_main: None,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut Ctx as isize));
        }
        ImWindowSnapshot {
            popups: ctx.popups,
            title_unreads: ctx.title_unreads,
            wechat_main_hwnd: ctx.wechat_main.map(|(h, _)| h),
            fg_app_id,
        }
    }
}

#[cfg(windows)]
mod win_uia {
    use super::{clean_title_hint, parse_wechat_uia_session_name};
    use ledge_core::MsgAppKind;
    use windows::core::{BSTR, VARIANT};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationElementArray,
        TreeScope_Descendants, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
        UIA_ListControlTypeId, UIA_ListItemControlTypeId, UIA_TextControlTypeId,
    };

    pub struct UiaReader {
        uia: IUIAutomation,
    }

    impl UiaReader {
        pub fn new() -> Option<Self> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
                Some(Self { uia })
            }
        }

        unsafe fn find_wechat_session_items(
            &self,
            root: &IUIAutomationElement,
        ) -> Option<IUIAutomationElementArray> {
            // 1. Direct WeChat 4.x `mmui::ChatSessionCell` lookup across descendants (bypasses Qt scroll-viewport wrappers!)
            if let Ok(cls_cond) = self.uia.CreatePropertyCondition(
                UIA_ClassNamePropertyId,
                &VARIANT::from(BSTR::from("mmui::ChatSessionCell")),
            ) {
                if let Ok(arr) = root.FindAll(TreeScope_Descendants, &cls_cond) {
                    if arr.Length().unwrap_or(0) > 0 {
                        return Some(arr);
                    }
                }
            }

            // 2. Fallback: find `ListControl` named "会话" / "Session" (or the best non-"消息" list)
            let list_cond = self
                .uia
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_ListControlTypeId.0),
                )
                .ok()?;
            let item_cond = self
                .uia
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_ListItemControlTypeId.0),
                )
                .ok()?;
            let lists = root.FindAll(TreeScope_Descendants, &list_cond).ok()?;
            let n_lists = lists.Length().unwrap_or(0).min(10);
            let mut best_fallback: Option<(i32, IUIAutomationElementArray)> = None;
            for i in 0..n_lists {
                if let Ok(list) = lists.GetElement(i) {
                    let name = list
                        .CurrentName()
                        .map(|b| b.to_string())
                        .unwrap_or_default();
                    if name.contains("会话") || name.eq_ignore_ascii_case("session") {
                        if let Ok(items) = list.FindAll(TreeScope_Descendants, &item_cond) {
                            if items.Length().unwrap_or(0) > 0 {
                                return Some(items);
                            }
                        }
                    }
                    // Avoid mistaking the chat message history list for the session list
                    if name.contains("消息") || name.eq_ignore_ascii_case("messages") {
                        continue;
                    }
                    if let Ok(items) = list.FindAll(TreeScope_Descendants, &item_cond) {
                        let len = items.Length().unwrap_or(0);
                        if len > 0
                            && best_fallback
                                .as_ref()
                                .map(|(best_n, _)| len > *best_n)
                                .unwrap_or(true)
                        {
                            best_fallback = Some((len, items));
                        }
                    }
                }
            }
            best_fallback.map(|(_, arr)| arr)
        }

        unsafe fn element_text_or_children(&self, item: &IUIAutomationElement) -> String {
            if let Ok(bstr) = item.CurrentName() {
                let s = bstr.to_string();
                if !s.trim().is_empty() {
                    return s;
                }
            }
            if let Ok(tc) = self.uia.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_TextControlTypeId.0),
            ) {
                if let Ok(arr) = item.FindAll(TreeScope_Descendants, &tc) {
                    let n = arr.Length().unwrap_or(0).min(8);
                    let mut parts = Vec::new();
                    for i in 0..n {
                        if let Ok(el) = arr.GetElement(i) {
                            if let Ok(b) = el.CurrentName() {
                                let t = b.to_string();
                                let trimmed = t.trim();
                                if !trimmed.is_empty() {
                                    parts.push(trimmed.to_string());
                                }
                            }
                        }
                    }
                    if !parts.is_empty() {
                        return parts.join(", ");
                    }
                }
            }
            String::new()
        }

        /// Reads visible unread session rows from WeChat 4.x (`Weixin.exe`) `会话` list
        /// using 100% read-only official Windows UI Automation.
        pub fn read_wechat_unread_sessions(&self, hwnd_raw: isize) -> Vec<(String, u32, String)> {
            let mut out = Vec::new();
            unsafe {
                let root = match self
                    .uia
                    .ElementFromHandle(HWND(hwnd_raw as *mut core::ffi::c_void))
                {
                    Ok(el) => el,
                    Err(_) => return out,
                };
                let Some(items) = self.find_wechat_session_items(&root) else {
                    return out;
                };
                let count = items.Length().unwrap_or(0).min(20);
                for i in 0..count {
                    if let Ok(item) = items.GetElement(i) {
                        let raw = self.element_text_or_children(&item);
                        if let Some(parsed) = parse_wechat_uia_session_name(&raw) {
                            out.push(parsed);
                        }
                    }
                }
            }
            out
        }

        /// Reads up to 12 `TextControl` elements from a compact self-drawn Feishu / WeChat
        /// notification popup window to extract sender + body cleanly.
        pub fn read_popup_text(&self, hwnd_raw: isize, kind: MsgAppKind) -> Option<(String, String)> {
            unsafe {
                let root = self
                    .uia
                    .ElementFromHandle(HWND(hwnd_raw as *mut core::ffi::c_void))
                    .ok()?;
                let text_cond = self
                    .uia
                    .CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &VARIANT::from(UIA_TextControlTypeId.0),
                    )
                    .ok()?;
                let arr = root.FindAll(TreeScope_Descendants, &text_cond).ok()?;
                let n = arr.Length().unwrap_or(0).min(12);
                let mut parts: Vec<String> = Vec::new();
                for i in 0..n {
                    if let Ok(el) = arr.GetElement(i) {
                        if let Ok(bstr) = el.CurrentName() {
                            let clean = clean_title_hint(&bstr.to_string());
                            if !clean.is_empty()
                                && clean != "关闭"
                                && clean != "忽略"
                                && clean != "回复"
                                && !parts.contains(&clean)
                            {
                                parts.push(clean);
                            }
                        }
                    }
                }
                if parts.is_empty() {
                    let root_name = root
                        .CurrentName()
                        .map(|b| clean_title_hint(&b.to_string()))
                        .unwrap_or_default();
                    if kind == MsgAppKind::WeChat {
                        if let Some((s, _, b)) = parse_wechat_uia_session_name(&root_name) {
                            return Some((s, b));
                        }
                    }
                    return None;
                }
                let sender = parts[0].clone();
                let body = if parts.len() > 1 {
                    parts[1..].join(" · ")
                } else {
                    "收到新消息".into()
                };
                Some((sender, body))
            }
        }
    }
}
