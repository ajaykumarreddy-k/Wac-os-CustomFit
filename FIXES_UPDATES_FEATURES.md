# Fixes, Updates & Features — WacOS CustomFit (`wacos-akr`)

**CustomFit User / Maintainer:** [ajaykumarreddy-k](https://github.com/ajaykumarreddy-k)  
**Upstream Source:** [renzyxreal/WacOS](https://github.com/renzyxreal/WacOS) (synced up to `build-69`)  
**CustomFit Repository:** [ajaykumarreddy-k/Wac-os-CustomFit](https://github.com/ajaykumarreddy-k/Wac-os-CustomFit) (starting at `build-70`)

This document tracks all custom fixes and updates built on top of WacOS.

---

## `build-74` (`wacos-akr`) — RAM Optimization, Baked-In CustomFit Defaults & Release Binaries

- **RAM Optimization (`rust-teste/shell/src/memoria.rs`):**
  - Lowered `memoria_reservada` default from `200 MB` to `64 MB` (`48 MB` on 8 GB systems, `0 MB` on 4 GB systems).
  - Lowered `soltar_tick` GPU/private release threshold from `24 MB` to `16 MB`.
  - Reduced `HELPERS_EVERY` from `300 s` to `60 s` and added periodic `SetProcessWorkingSetSize` idle cold-page trimming on `WacOSShell`.
- **Baked-In CustomFit Defaults (`rust-teste/comum/src/ajustes.rs`, `rust-teste/shell/src/shell.rs`):**
  - Added `customfit_defaults()` so `WacOSShell.exe`, `WacOSSettings.exe`, and all workspace apps automatically inherit `ajaykumarreddy-k`'s active setup (Golden Gate, Dynamic Island notch, 3-finger gestures, Tiling & `Win+D` Mission Control, Chennai weather, Mumbai/London clocks, etc.) on any fresh install.
- **Release Binaries:** Built `WacOSShell.exe` and `WacOSSettings.exe` (`WACOS_EDICAO_UNICA=1`) included in `releases/build-74/`.

---

## `build-70` (`wacos-akr`) — Windows Key / Taskbar / Start & Search Collision Fix

### 1. Windows 11 Taskbar & Shell Flyout `Win` Key Guard
- **Problem:** When the Windows 11 taskbar or a shell flyout was open/focused, pressing `Win` passed `VK_LWIN`/`VK_RWIN` down to Windows while WacOS also triggered on release, opening both WacOS and Windows 11 Start Menu.
- **Fix:** Added `is_win_shell_fg` in `rust-teste/shell/src/principal.rs` (`L317-L340`, `L512-L539`) to extend `win_segurado` beyond desktop windows (`mesa::is_desk_window`) to Windows taskbar and shell flyout root classes:
  - `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`
  - `NotifyIconOverflowWindow`, `TopLevelWindowForOverflowXamlIsland`
  - `ControlCenterWindow`, `XamlExplorerHostIslandWindow`
  - `TaskListThumbnailWnd`, `Windows.UI.Core.CoreWindow`
- Standalone `Win` presses on these windows are held by `key_hook` and never reach Windows, while `Win+<key>` shortcuts still pass through cleanly.

### 2. Elevated Foreground Apps (Task Manager) & UIPI Bypass
- **Problem:** When an elevated app like Task Manager (`Taskmgr.exe`) was in focus, Windows UIPI blocked both `WH_KEYBOARD_LL` (`key_hook`) and `--teclado-vigia` (`RIDEV_INPUTSINK`), so `ULTIMO_WIN` was never updated and `iniciar_evento` exited early without closing Windows Start/Search.
- **Fix in `rust-teste/shell/src/principal.rs` (`L986-L1026`, `L1254-L1263`):**
  - `trata_tecla_crua` now records `ULTIMO_WIN` on both `Win` key-down and key-up (and clears it on combo keys) to eliminate the Raw Input race condition.
  - `iniciar_evento` hooks both `EVENT_SYSTEM_FOREGROUND` and `EVENT_OBJECT_UNCLOAKED` (`0x8018`) and unconditionally intercepts `startmenuexperiencehost.exe`, `searchhost.exe`, and `searchapp.exe` whenever `FULL_HOOK` is active.
  - Replaced the 400 ms skip debounce with spam-safe handling: rapid `Win` presses within 120 ms still invoke `fecha_iniciar_windows()` so spamming `Win` cannot leak Windows Search/Start.

### 3. Instant Windows Start & Search Dismissal
- **Problem:** Sending `VK_ESCAPE` alone to `GetForegroundWindow()` failed when Start/Search lost focus or ignored `Esc`, and the previous 1.5 s timeout still opened WacOS Launchpad/Spotlight while Windows Start Menu remained open (causing Launchpad to close after 0.2 s).
- **Fix in `rust-teste/shell/src/spotlight.rs` (`L4864-L4966`):**
  - Added `janelas_iniciar_windows()` to enumerate all visible, uncloaked Start/Search windows (`DWMWA_CLOAKED == 0`).
  - Updated `fecha_iniciar_windows_e` to immediately focus/escape, light-dismiss via `SetForegroundWindow(GetShellWindow())`, hide via `ShowWindowAsync(..., SW_HIDE)`, and terminate stubborn Start/Search processes (`OpenProcess(PROCESS_TERMINATE)` + `TerminateProcess`) on the first check (`0 ms` initial delay), polling every `15 ms`.
  - WacOS Launchpad/Spotlight (`depois()`) is only triggered once Windows Start/Search is confirmed gone (`fora == 1`).

### 4. Self-Hosted Updates, Versioning & Repo Cleanup
- **Sequential versioning:** Bumped `atualizacao.json` and release tags from upstream `build-69` to **`build-70`**.
- **Self-hosted update endpoints:** Updated `rust-teste/apps/ajustes/src/paginas.rs`, `rust-teste/apps/setup/src/main.rs`, `rust-teste/apps/troca/src/main.rs`, and `tools/versao.ps1` to pull releases and `atualizacao.json` from `ajaykumarreddy-k/Wac-os-CustomFit`.
- **Repo updates:** Removed `CONTRIBUTING.md`, updated `README.md` with `ajaykumarreddy-k` as CustomFit user and `renzyxreal/WacOS` as upstream source, and built/installed `WacOSShell.exe` with `WACOS_EDICAO_UNICA=1`.
