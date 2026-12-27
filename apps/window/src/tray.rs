//! The icon in the notification area, there while the window is hidden.

use std::sync::Arc;

use tao::event_loop::EventLoopProxy;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::pages::TITLE;
use crate::window::Message;

const OPEN: &str = "open";
const STOP: &str = "stop";
const CLOSE: &str = "close";

#[derive(Debug, Clone, Copy)]
pub(crate) enum TrayCommand {
    Open,
    Stop,
    /// Ends the window program only.
    Close,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TrayError {
    #[error(transparent)]
    Icon(#[from] tray_icon::BadIcon),
    #[error(transparent)]
    Menu(#[from] tray_icon::menu::Error),
    #[error(transparent)]
    Tray(#[from] tray_icon::Error),
}

/// Forwards what the user does with the icon to the window's loop. Once per program.
pub(crate) fn watch(proxy: EventLoopProxy<Message>) {
    let menu = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let command = match event.id.as_ref() {
            OPEN => TrayCommand::Open,
            STOP => TrayCommand::Stop,
            CLOSE => TrayCommand::Close,
            _ => return,
        };
        // Fails only while the program is ending.
        let _ = menu.send_event(Message::Tray(command));
    })));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            // Fails only while the program is ending.
            let _ = proxy.send_event(Message::Tray(TrayCommand::Open));
        }
    }));
}

/// The icon is there until the returned value is dropped.
pub(crate) fn show(icon_resource: u16) -> Result<TrayIcon, TrayError> {
    let item = |id, label| MenuItem::with_id(id, label, true, None);
    let menu = Menu::with_items(&[
        &item(OPEN, "Open Sanctuary"),
        &item(STOP, "Stop Sanctuary"),
        &item(CLOSE, "Close"),
    ])?;
    let icon = TrayIconBuilder::new()
        .with_icon(Icon::from_resource(icon_resource, None)?)
        .with_tooltip(TITLE)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;
    Ok(icon)
}
