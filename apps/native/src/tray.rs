use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const ICON_32_PNG: &[u8] = include_bytes!("../icons/icon_32.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleExpand,
    OpenSettings,
    Quit,
}

pub struct TrayController {
    _tray: Option<TrayIcon>,
    id_toggle: MenuId,
    id_settings: MenuId,
    id_quit: MenuId,
}

impl TrayController {
    pub fn new() -> Self {
        let toggle = MenuItem::with_id("toggle", "展开 / 收起工作台", true, None);
        let settings = MenuItem::with_id("settings", "偏好设置", true, None);
        let sep = PredefinedMenuItem::separator();
        let quit = MenuItem::with_id("quit", "退出 Ledge", true, None);

        let id_toggle = toggle.id().clone();
        let id_settings = settings.id().clone();
        let id_quit = quit.id().clone();

        let menu = Menu::new();
        let _ = menu.append(&toggle);
        let _ = menu.append(&settings);
        let _ = menu.append(&sep);
        let _ = menu.append(&quit);

        let icon = load_embedded_icon();
        let mut builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Ledge · 顶岛个人工作台（纯原生轻量版）");
        if let Some(ic) = icon {
            builder = builder.with_icon(ic);
        }

        Self {
            _tray: builder.build().ok(),
            id_toggle,
            id_settings,
            id_quit,
        }
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut actions = Vec::new();
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.id_toggle {
                actions.push(TrayAction::ToggleExpand);
            } else if ev.id == self.id_settings {
                actions.push(TrayAction::OpenSettings);
            } else if ev.id == self.id_quit {
                actions.push(TrayAction::Quit);
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                actions.push(TrayAction::ToggleExpand);
            }
        }
        actions
    }
}

fn load_embedded_icon() -> Option<Icon> {
    let img = image::load_from_memory(ICON_32_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).ok()
}
