//! Global hotkeys, so the tool can be driven while the game window has focus.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::{Action, AppState, JumpTarget};

#[derive(Debug, Clone, Copy)]
enum Binding {
    Act(Action),
    /// Handled by the window: the name of the event to send it.
    Window(&'static str),
}

#[derive(Debug, Clone, Serialize)]
pub struct HotkeyInfo {
    pub keys: String,
    pub label: String,
    /// False if another program already holds the combination.
    pub registered: bool,
}

/// Every hotkey is Ctrl+Alt plus one of these.
const BINDINGS: [(Code, &str, &str, Binding); 15] = [
    (
        Code::KeyS,
        "S",
        "Sync: the replay is at the sync clock now",
        Binding::Act(Action::Sync),
    ),
    (
        Code::Space,
        "Space",
        "Mirror pause / resume",
        Binding::Act(Action::TogglePause),
    ),
    (
        Code::BracketLeft,
        "[",
        "Nudge clock back 0.25 s",
        Binding::Act(Action::Nudge { seconds: -0.25 }),
    ),
    (
        Code::BracketRight,
        "]",
        "Nudge clock forward 0.25 s",
        Binding::Act(Action::Nudge { seconds: 0.25 }),
    ),
    (
        Code::Minus,
        "-",
        "Mirror speed down",
        Binding::Act(Action::SpeedStep { up: false }),
    ),
    (
        Code::Equal,
        "=",
        "Mirror speed up",
        Binding::Act(Action::SpeedStep { up: true }),
    ),
    (
        Code::KeyJ,
        "J",
        "Jump to the primary moment",
        Binding::Act(Action::Jump {
            target: JumpTarget::Primary,
        }),
    ),
    (
        Code::ArrowRight,
        "→",
        "Jump to the next moment",
        Binding::Act(Action::Jump {
            target: JumpTarget::Next,
        }),
    ),
    (
        Code::ArrowLeft,
        "←",
        "Jump to the previous moment",
        Binding::Act(Action::Jump {
            target: JumpTarget::Previous,
        }),
    ),
    (
        Code::KeyP,
        "P",
        "Pin the primary card",
        Binding::Act(Action::Pin),
    ),
    (
        Code::KeyX,
        "X",
        "Dismiss the primary card",
        Binding::Act(Action::Dismiss),
    ),
    (
        Code::Comma,
        ",",
        "Warn 5 s later",
        Binding::Act(Action::Horizon { delta: -5.0 }),
    ),
    (
        Code::Period,
        ".",
        "Warn 5 s earlier",
        Binding::Act(Action::Horizon { delta: 5.0 }),
    ),
    (
        Code::KeyO,
        "O",
        "Toggle compact overlay",
        Binding::Window("toggle-compact"),
    ),
    (
        Code::KeyT,
        "T",
        "Toggle always on top",
        Binding::Window("toggle-on-top"),
    ),
];

fn modifiers() -> Modifiers {
    Modifiers::CONTROL | Modifiers::ALT
}

fn on_pressed(app: &AppHandle, key: Code) {
    let Some((_, _, _, binding)) = BINDINGS.iter().find(|(code, ..)| *code == key) else {
        return;
    };
    match binding {
        Binding::Act(action) => {
            if let Some(message) = crate::apply(app, *action) {
                crate::toast(app, message);
            }
        }
        Binding::Window(event) => {
            let _ = app.emit(event, ());
        }
    }
}

/// Register the plugin and every binding, recording which ones the OS accepted.
pub fn install(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.plugin(
        tauri_plugin_global_shortcut::Builder::new()
            .with_handler(|app, shortcut, event| {
                if event.state() == ShortcutState::Pressed {
                    on_pressed(app, shortcut.key);
                }
            })
            .build(),
    )?;
    let infos = BINDINGS
        .iter()
        .map(|(code, name, label, _)| HotkeyInfo {
            keys: format!("Ctrl+Alt+{name}"),
            label: (*label).to_string(),
            registered: app
                .global_shortcut()
                .register(Shortcut::new(Some(modifiers()), *code))
                .is_ok(),
        })
        .collect();
    if let Ok(mut hotkeys) = app.state::<AppState>().hotkeys.lock() {
        *hotkeys = infos;
    }
    Ok(())
}
