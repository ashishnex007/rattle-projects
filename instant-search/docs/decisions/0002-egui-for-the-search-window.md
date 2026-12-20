# 0002: Rust and egui for the search window

Date: 2026-12-20. Status: accepted.

## Context

ASSESSMENT.md §6 left the UI open between WinUI 3 (C#) and Rust + egui, to
be settled by a measured prototype, with WinUI 3 as the default for its
native look and easy access to Explorer previews and context menus.

Since then every piece the window needs is Rust: goz's client (`is-goz`),
apps and settings (`is-providers`), the matcher (`is-core`). WinUI 3 would
add a second language, the .NET SDK and Windows App SDK (neither installed
here), and a bridge (FFI or a pipe) to that Rust code.

## Decision

- The search window is Rust, built on `eframe`/`egui` 0.38 with the `glow`
  (OpenGL) backend, which starts faster and holds less memory than `wgpu`.
  It calls our crates in process: no bridge.
- It uses Windows' own UI font (Segoe UI) when present, follows the system
  light or dark theme, and is keyboard-first.
- The assessment's pass criteria still apply, now measured on this window:
  hotkey (or launch) to first frame ≤ 100 ms once resident, idle working set
  ≤ 100 MB, and typing never waits for goz (files arrive in the background).

## Consequences

- The window looks clean but not exactly like Windows 11: no Mica backdrop,
  egui's own controls. Acceptable for a launcher; revisit if users object.
- Explorer previews (preview handlers) and the Explorer context menu need
  Win32 work in `is-winfs` later; WinUI would have made those easier.
- If the measured criteria fail, the fallback is a hand-written Win32 window
  (Heimdall's approach), not WinUI.

## Measured (2026-12-20, release build, Ryzen 5 5600H)

| Criterion | Target | Measured |
|---|---|---|
| Hotkey or second launch to first frame, resident | ≤ 100 ms | 100.6–101.1 ms |
| Cold start to first frame | (none) | 250–415 ms |
| Memory, idle | ≤ 100 MB working set | 97 MB private, 111–117 MB working set |

The ~100 ms is a floor set by eframe, not by our code: on Windows a hidden
window gets no redraw events, so eframe repaints hidden windows at most
every 100 ms (`INVISIBLE_WINDOW_REPAINT_INTERVAL`, egui issue 7776). Ways
under it, not yet tried: keep the window shown but off-screen and out of the
taskbar instead of hidden, or show it with Win32 from the hotkey thread.
The working set is over target; not yet profiled.
