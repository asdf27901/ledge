use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

pub struct HotkeyController {
    manager: Option<GlobalHotKeyManager>,
    current: Option<(String, HotKey)>,
    queue_copy_hk: Option<(String, HotKey)>,
    queue_hk: Option<(String, HotKey)>,
    suspended: bool,
}

impl HotkeyController {
    pub fn new() -> Self {
        Self {
            manager: GlobalHotKeyManager::new().ok(),
            current: None,
            queue_copy_hk: None,
            queue_hk: None,
            suspended: false,
        }
    }

    pub fn sync_queue_copy_hotkey(&mut self, enabled: bool, shortcut: &str) -> Result<(), String> {
        let trimmed = shortcut.trim();
        let prev = self.queue_copy_hk.take();
        if let (Some(mgr), Some((_, old_hk))) = (&self.manager, &prev) {
            if !self.suspended {
                let _ = mgr.unregister(*old_hk);
            }
        }
        if !enabled || trimmed.is_empty() {
            return Ok(());
        }
        let hk = parse_shortcut(trimmed)
            .ok_or_else(|| format!("不支持的入队热键格式 '{}'", trimmed))?;
        let collides_toggle = self.current.as_ref().is_some_and(|(_, h)| h.id() == hk.id());
        let collides_paste = self.queue_hk.as_ref().is_some_and(|(_, h)| h.id() == hk.id());
        if collides_toggle || collides_paste {
            if let (Some(mgr), Some((old_str, old_hk))) = (&self.manager, prev) {
                if !self.suspended {
                    let _ = mgr.register(old_hk);
                }
                self.queue_copy_hk = Some((old_str, old_hk));
            }
            return Err("入队热键不能与其他全局热键重复".into());
        }
        let Some(mgr) = &self.manager else {
            return Err("无法初始化系统全局快捷键管理器".into());
        };
        if !self.suspended {
            if let Err(e) = mgr.register(hk) {
                if let Some((old_str, old_hk)) = prev {
                    let _ = mgr.register(old_hk);
                    self.queue_copy_hk = Some((old_str, old_hk));
                }
                return Err(format!("入队热键 '{}' 注册失败，可能已被占用: {}", trimmed, e));
            }
        }
        self.queue_copy_hk = Some((trimmed.to_string(), hk));
        Ok(())
    }

    pub fn sync_queue_hotkey(&mut self, enabled: bool, shortcut: &str) -> Result<(), String> {
        let trimmed = shortcut.trim();
        let prev = self.queue_hk.take();
        if let (Some(mgr), Some((_, old_hk))) = (&self.manager, &prev) {
            if !self.suspended {
                let _ = mgr.unregister(*old_hk);
            }
        }
        if !enabled || trimmed.is_empty() {
            return Ok(());
        }
        let hk = parse_shortcut(trimmed)
            .ok_or_else(|| format!("不支持的队列热键格式 '{}'", trimmed))?;
        let collides_toggle = self.current.as_ref().is_some_and(|(_, h)| h.id() == hk.id());
        let collides_copy = self
            .queue_copy_hk
            .as_ref()
            .is_some_and(|(_, h)| h.id() == hk.id());
        if collides_toggle || collides_copy {
            if let (Some(mgr), Some((old_str, old_hk))) = (&self.manager, prev) {
                if !self.suspended {
                    let _ = mgr.register(old_hk);
                }
                self.queue_hk = Some((old_str, old_hk));
            }
            return Err("队列粘贴热键不能与其他全局热键重复".into());
        }
        let Some(mgr) = &self.manager else {
            return Err("无法初始化系统全局快捷键管理器".into());
        };
        if !self.suspended {
            if let Err(e) = mgr.register(hk) {
                if let Some((old_str, old_hk)) = prev {
                    let _ = mgr.register(old_hk);
                    self.queue_hk = Some((old_str, old_hk));
                }
                return Err(format!("队列热键 '{}' 注册失败，可能已被占用: {}", trimmed, e));
            }
        }
        self.queue_hk = Some((trimmed.to_string(), hk));
        Ok(())
    }

    pub fn reregister(&mut self, next: &str) -> Result<(), String> {
        let trimmed = next.trim();
        let prev = self.current.take();
        if let (Some(mgr), Some((_, old_hk))) = (&self.manager, &prev) {
            if !self.suspended {
                let _ = mgr.unregister(*old_hk);
            }
        }
        if trimmed.is_empty() {
            return Ok(());
        }
        let hk = parse_shortcut(trimmed)
            .ok_or_else(|| format!("不支持的快捷键格式 '{}'", trimmed))?;
        let collides_paste = self.queue_hk.as_ref().is_some_and(|(_, h)| h.id() == hk.id());
        let collides_copy = self
            .queue_copy_hk
            .as_ref()
            .is_some_and(|(_, h)| h.id() == hk.id());
        if collides_paste || collides_copy {
            if let (Some(mgr), Some((old_str, old_hk))) = (&self.manager, prev) {
                if !self.suspended {
                    let _ = mgr.register(old_hk);
                }
                self.current = Some((old_str, old_hk));
            }
            return Err("全局唤出热键不能与队列热键重复".into());
        }
        let Some(mgr) = &self.manager else {
            return Err("无法初始化系统全局快捷键管理器".into());
        };
        if !self.suspended {
            if let Err(e) = mgr.register(hk) {
                if let Some((old_str, old_hk)) = prev {
                    let _ = mgr.register(old_hk);
                    self.current = Some((old_str, old_hk));
                }
                return Err(format!("快捷键 '{}' 注册失败，可能已被占用: {}", trimmed, e));
            }
        }
        self.current = Some((trimmed.to_string(), hk));
        Ok(())
    }

    pub fn set_suspended(&mut self, suspended: bool) {
        if self.suspended == suspended {
            return;
        }
        self.suspended = suspended;
        if let Some(mgr) = &self.manager {
            for slot in [&self.current, &self.queue_copy_hk, &self.queue_hk] {
                if let Some((_, hk)) = slot {
                    if suspended {
                        let _ = mgr.unregister(*hk);
                    } else {
                        let _ = mgr.register(*hk);
                    }
                }
            }
        }
    }

    pub fn poll_events(&self) -> (bool, bool, bool) {
        let mut toggle = false;
        let mut queue_copy = false;
        let mut queue_next = false;
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state == HotKeyState::Pressed {
                if let Some((_, hk)) = &self.current {
                    if ev.id == hk.id() {
                        toggle = true;
                    }
                }
                if let Some((_, qchk)) = &self.queue_copy_hk {
                    if ev.id == qchk.id() {
                        queue_copy = true;
                    }
                }
                if let Some((_, qhk)) = &self.queue_hk {
                    if ev.id == qhk.id() {
                        queue_next = true;
                    }
                }
            }
        }
        (toggle, queue_copy, queue_next)
    }
}

pub fn format_hotkey_display(hotkey: &str) -> String {
    let t = hotkey.trim();
    if t.is_empty() {
        return "未设置".to_string();
    }
    t.replace('`', "~").replace('+', " + ")
}

/// Maps a Slint key-pressed event into a canonical shortcut string (e.g. `"Ctrl+`"` or `"Alt+Space"`).
/// Returns `Ok(None)` when the key is a bare modifier or cancelled via Escape (handled by caller).
pub fn slint_key_to_combo(
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Result<Option<String>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let ch = text.chars().next().unwrap();
    // Slint private-use special keys (F1..F12, arrows, Return, Backspace, etc.)
    let key_name: Option<String> = match ch {
        '\u{001b}' => return Ok(None), // Escape handled by caller
        ' ' => Some("Space".into()),
        '\t' => Some("Tab".into()),
        '\n' | '\r' => Some("Enter".into()),
        '`' | '~' => Some("`".into()),
        '-' | '_' => Some("Minus".into()),
        '=' | '+' => Some("Equal".into()),
        '[' | '{' => Some("BracketLeft".into()),
        ']' | '}' => Some("BracketRight".into()),
        '\\' | '|' => Some("Backslash".into()),
        ';' | ':' => Some("Semicolon".into()),
        '\'' | '"' => Some("Quote".into()),
        ',' | '<' => Some("Comma".into()),
        '.' | '>' => Some("Period".into()),
        '/' | '?' => Some("Slash".into()),
        'a'..='z' | 'A'..='Z' => Some(ch.to_ascii_uppercase().to_string()),
        '0'..='9' => Some(ch.to_string()),
        // Slint Key.F1 .. Key.F12 live at U+F704 .. U+F70F
        '\u{f704}'..='\u{f70f}' => {
            let n = (ch as u32) - 0xf704 + 1;
            Some(format!("F{}", n))
        }
        '\u{f700}' => Some("Up".into()),
        '\u{f701}' => Some("Down".into()),
        '\u{f702}' => Some("Left".into()),
        '\u{f703}' => Some("Right".into()),
        '\u{f727}' => Some("Insert".into()),
        '\u{f728}' => Some("Delete".into()),
        '\u{f729}' => Some("Home".into()),
        '\u{f72b}' => Some("End".into()),
        '\u{f72c}' => Some("PageUp".into()),
        '\u{f72d}' => Some("PageDown".into()),
        // Ctrl+A..Z on Windows sometimes arrives as ASCII control char 0x01..0x1A
        '\u{0001}'..='\u{001a}' if ctrl => {
            let letter = (b'A' + (ch as u8) - 1) as char;
            Some(letter.to_string())
        }
        _ => None,
    };

    let Some(key) = key_name else {
        return Err("不支持该按键，请改用字母、数字、空格、~ 或 F1–F12".into());
    };

    let mut mods = Vec::new();
    if ctrl {
        mods.push("Ctrl");
    }
    if alt {
        mods.push("Alt");
    }
    if shift {
        mods.push("Shift");
    }
    if meta {
        mods.push("Super");
    }

    let is_fn = key.starts_with('F') && key.len() >= 2 && key[1..].chars().all(|c| c.is_ascii_digit());
    if mods.is_empty() && !is_fn {
        return Err("全局热键请搭配 Ctrl / Alt / Shift / Win 组合键，或使用 F1–F12".into());
    }
    mods.push(&key);
    Ok(Some(mods.join("+")))
}

pub fn parse_shortcut(s: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut key_code: Option<Code> = None;

    for raw in s.split('+') {
        let tok = raw.trim();
        if tok.is_empty() {
            continue;
        }
        match tok.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= Modifiers::CONTROL,
            "alt" => mods |= Modifiers::ALT,
            "shift" => mods |= Modifiers::SHIFT,
            "super" | "win" | "meta" => mods |= Modifiers::SUPER,
            other => {
                key_code = parse_code(other);
            }
        }
    }

    let code = key_code?;
    let opt_mods = if mods.is_empty() { None } else { Some(mods) };
    Some(HotKey::new(opt_mods, code))
}

fn parse_code(tok: &str) -> Option<Code> {
    match tok {
        "a" => Some(Code::KeyA),
        "b" => Some(Code::KeyB),
        "c" => Some(Code::KeyC),
        "d" => Some(Code::KeyD),
        "e" => Some(Code::KeyE),
        "f" => Some(Code::KeyF),
        "g" => Some(Code::KeyG),
        "h" => Some(Code::KeyH),
        "i" => Some(Code::KeyI),
        "j" => Some(Code::KeyJ),
        "k" => Some(Code::KeyK),
        "l" => Some(Code::KeyL),
        "m" => Some(Code::KeyM),
        "n" => Some(Code::KeyN),
        "o" => Some(Code::KeyO),
        "p" => Some(Code::KeyP),
        "q" => Some(Code::KeyQ),
        "r" => Some(Code::KeyR),
        "s" => Some(Code::KeyS),
        "t" => Some(Code::KeyT),
        "u" => Some(Code::KeyU),
        "v" => Some(Code::KeyV),
        "w" => Some(Code::KeyW),
        "x" => Some(Code::KeyX),
        "y" => Some(Code::KeyY),
        "z" => Some(Code::KeyZ),
        "0" => Some(Code::Digit0),
        "1" => Some(Code::Digit1),
        "2" => Some(Code::Digit2),
        "3" => Some(Code::Digit3),
        "4" => Some(Code::Digit4),
        "5" => Some(Code::Digit5),
        "6" => Some(Code::Digit6),
        "7" => Some(Code::Digit7),
        "8" => Some(Code::Digit8),
        "9" => Some(Code::Digit9),
        "f1" => Some(Code::F1),
        "f2" => Some(Code::F2),
        "f3" => Some(Code::F3),
        "f4" => Some(Code::F4),
        "f5" => Some(Code::F5),
        "f6" => Some(Code::F6),
        "f7" => Some(Code::F7),
        "f8" => Some(Code::F8),
        "f9" => Some(Code::F9),
        "f10" => Some(Code::F10),
        "f11" => Some(Code::F11),
        "f12" => Some(Code::F12),
        "space" => Some(Code::Space),
        "`" | "~" | "backquote" => Some(Code::Backquote),
        "minus" | "-" => Some(Code::Minus),
        "equal" | "=" => Some(Code::Equal),
        "bracketleft" | "[" => Some(Code::BracketLeft),
        "bracketright" | "]" => Some(Code::BracketRight),
        "backslash" | "\\" => Some(Code::Backslash),
        "semicolon" | ";" => Some(Code::Semicolon),
        "quote" | "'" => Some(Code::Quote),
        "comma" | "," => Some(Code::Comma),
        "period" | "." => Some(Code::Period),
        "slash" | "/" => Some(Code::Slash),
        "tab" => Some(Code::Tab),
        "enter" => Some(Code::Enter),
        "insert" => Some(Code::Insert),
        "delete" => Some(Code::Delete),
        "home" => Some(Code::Home),
        "end" => Some(Code::End),
        "pageup" => Some(Code::PageUp),
        "pagedown" => Some(Code::PageDown),
        "up" => Some(Code::ArrowUp),
        "down" => Some(Code::ArrowDown),
        "left" => Some(Code::ArrowLeft),
        "right" => Some(Code::ArrowRight),
        _ => None,
    }
}
