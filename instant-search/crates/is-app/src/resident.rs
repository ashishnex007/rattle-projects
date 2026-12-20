//! Staying in the background (Windows): the tray icon and its menu, the
//! global hotkey, and starting with Windows.
//!
//! Every handler here only records what was asked and wakes the window; the
//! window acts on [`Requests`] in `App::logic`, which runs even while it is
//! hidden.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// What the tray, the hotkey or another launch asked for since the last look.
#[derive(Default)]
pub struct Requests {
    pub show: AtomicBool,
    pub toggle: AtomicBool,
    pub quit: AtomicBool,
    pub autostart_clicked: AtomicBool,
    /// When the latest show or toggle was asked for, to time the response.
    pub asked_at: Mutex<Option<Instant>>,
}

impl Requests {
    /// Reads and clears one request.
    pub fn take(flag: &AtomicBool) -> bool {
        flag.swap(false, Ordering::AcqRel)
    }

    /// Records `flag` with the time it was asked for.
    pub fn ask(&self, flag: &AtomicBool) {
        if let Ok(mut at) = self.asked_at.lock() {
            *at = Some(Instant::now());
        }
        flag.store(true, Ordering::Release);
    }
}

/// Hotkeys tried in order: the usual launcher key, then a fallback for when
/// another program (PowerToys Run, Flow Launcher, ...) already holds it.
const HOTKEYS: [(Modifiers, &str); 2] = [
    (Modifiers::ALT, "Alt+Space"),
    (Modifiers::CONTROL.union(Modifiers::ALT), "Ctrl+Alt+Space"),
];

pub struct Resident {
    _tray: TrayIcon,
    _hotkeys: GlobalHotKeyManager,
    autostart: CheckMenuItem,
    /// The hotkey that was registered, if any ("Alt+Space").
    pub hotkey: Option<&'static str>,
    pub requests: Arc<Requests>,
}

impl Resident {
    /// Creates the tray icon and registers the hotkey. Must run on the
    /// window's (main) thread, whose message loop serves both.
    pub fn start(ctx: &egui::Context) -> Result<Resident, String> {
        let requests = Arc::new(Requests::default());

        let hotkeys = GlobalHotKeyManager::new().map_err(|e| format!("hotkeys: {e}"))?;
        let mut registered = None;
        for (mods, name) in HOTKEYS {
            let key = HotKey::new(Some(mods), Code::Space);
            if hotkeys.register(key).is_ok() {
                registered = Some((key.id(), name));
                break;
            }
        }
        if let Some((id, _)) = registered {
            let (r, ctx) = (requests.clone(), ctx.clone());
            GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                if e.id == id && e.state == HotKeyState::Pressed {
                    r.ask(&r.toggle);
                    ctx.request_repaint();
                }
            }));
        }
        let hotkey = registered.map(|(_, name)| name);

        let show = MenuItem::new(
            match hotkey {
                Some(k) => format!("Show InstantSearch\t{k}"),
                None => "Show InstantSearch".into(),
            },
            true,
            None,
        );
        let autostart =
            CheckMenuItem::new("Start with Windows", true, autostart::is_enabled(), None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        for item in [
            &show as &dyn tray_icon::menu::IsMenuItem,
            &autostart,
            &PredefinedMenuItem::separator(),
            &quit,
        ] {
            menu.append(item).map_err(|e| format!("tray menu: {e}"))?;
        }
        let (show_id, autostart_id, quit_id) =
            (show.id().clone(), autostart.id().clone(), quit.id().clone());
        let (r, c) = (requests.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            let flag = if e.id == show_id {
                &r.show
            } else if e.id == autostart_id {
                &r.autostart_clicked
            } else if e.id == quit_id {
                &r.quit
            } else {
                return;
            };
            flag.store(true, Ordering::Release);
            c.request_repaint();
        })));
        let (r, c) = (requests.clone(), ctx.clone());
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                r.ask(&r.show);
                c.request_repaint();
            }
        }));

        let tooltip = match hotkey {
            Some(k) => format!("InstantSearch ({k})"),
            None => "InstantSearch (no hotkey: Alt+Space and Ctrl+Alt+Space are taken)".into(),
        };
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(tooltip)
            .with_icon(icon())
            .build()
            .map_err(|e| format!("tray icon: {e}"))?;

        Ok(Resident {
            _tray: tray,
            _hotkeys: hotkeys,
            autostart,
            hotkey,
            requests,
        })
    }

    /// Makes the registry follow the "Start with Windows" tick (the menu
    /// toggles the tick itself). Reverts the tick if the registry refuses.
    pub fn apply_autostart(&self) -> Result<(), String> {
        let want = self.autostart.is_checked();
        autostart::set(want).inspect_err(|_| self.autostart.set_checked(!want))
    }
}

/// A 32×32 magnifier, drawn rather than loaded: a ring and a handle, in a
/// blue that reads on light and dark taskbars.
fn icon() -> Icon {
    const N: u32 = 32;
    let mut rgba = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let ring = ((fx - 13.0).hypot(fy - 13.0) - 8.5).abs() < 2.4;
            // Distance to the handle's segment from (19, 19) to (28, 28).
            let t = (((fx - 19.0) + (fy - 19.0)) / 18.0).clamp(0.0, 1.0);
            let handle = (fx - (19.0 + 9.0 * t)).hypot(fy - (19.0 + 9.0 * t)) < 2.6;
            let on = ring || handle;
            rgba.extend_from_slice(if on {
                &[0x3B, 0x82, 0xF6, 0xFF]
            } else {
                &[0, 0, 0, 0]
            });
        }
    }
    Icon::from_rgba(rgba, N, N).expect("a 32x32 RGBA buffer is a valid icon")
}

/// Starting with Windows: a value under the current user's Run key, written
/// with `reg.exe` (no console window), only when the user ticks the menu.
mod autostart {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "InstantSearch";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
        Command::new("reg.exe")
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    }

    pub fn is_enabled() -> bool {
        reg(&["query", RUN_KEY, "/v", VALUE]).is_ok_and(|o| o.status.success())
    }

    pub fn set(enabled: bool) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = format!("\"{}\" --background", exe.display());
        set_value(VALUE, enabled.then_some(command.as_str()))
    }

    /// Writes `command` under `name` in the Run key, or removes `name`.
    fn set_value(name: &str, command: Option<&str>) -> Result<(), String> {
        let out = match command {
            Some(command) => reg(&[
                "add", RUN_KEY, "/v", name, "/t", "REG_SZ", "/d", command, "/f",
            ]),
            None => reg(&["delete", RUN_KEY, "/v", name, "/f"]),
        }
        .map_err(|e| format!("reg.exe: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("reg.exe failed ({})", out.status))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Writes a throwaway value under the current user's Run key, reads
        /// it back, and deletes it. Ignored so CI never touches a registry:
        /// run with `cargo test -p is-app -- --ignored`.
        #[test]
        #[ignore]
        fn a_command_with_quotes_and_spaces_survives_the_registry() {
            let name = format!("InstantSearchTest-{}", std::process::id());
            let command = r#""C:\Program Files\Instant Search\instantsearch.exe" --background"#;
            set_value(&name, Some(command)).unwrap();
            let out = reg(&["query", RUN_KEY, "/v", &name]).unwrap();
            set_value(&name, None).unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                text.lines().any(|l| l.trim_end().ends_with(command)),
                "{text}"
            );
            assert!(
                !reg(&["query", RUN_KEY, "/v", &name])
                    .unwrap()
                    .status
                    .success(),
                "test value left behind"
            );
        }
    }
}
