# Features — WacOS CustomFit (`wacos-akr`)

**CustomFit User / Maintainer:** [ajaykumarreddy-k](https://github.com/ajaykumarreddy-k)  
**Upstream Source:** [renzyxreal/WacOS](https://github.com/renzyxreal/WacOS)  
**CustomFit Repository:** [ajaykumarreddy-k/Wac-os-CustomFit](https://github.com/ajaykumarreddy-k/Wac-os-CustomFit)

---

## Scrolling Tape Tiling (PaperWM / Niri) — `build-71` / `build-72`

Ported from **[ajaykumarreddy-k/Akr-Dots-Linux](https://github.com/ajaykumarreddy-k/Akr-Dots-Linux)** (`features.md` / `settings.lua` / `window_actions.lua`):

- **System Settings Page:**
  - Dedicated **Tiling** page in the System Settings sidebar (`rust-teste/apps/ajustes/src/paginas3.rs`) with the **Scrolling Tape Tiling (PaperWM / Niri)** on/off toggle (`tiling_scrolling`) and **Win+D opens Mission Control** on/off toggle (`tiling_win_d_mission`).
- **Horizontal Scrolling Tape Engine (`rust-teste/shell/src/tiling.rs`):**
  - New eligible windows append to the end of the active monitor's horizontal tape at **Default (`85%`) width**, leaving **15%** visible for the adjacent column (`fullscreen_on_one_column = false`), and immediately size to `85%` before sliding smoothly into view (no full-screen flash or overlap).
  - Locked non-overlapping tiles: widths are locked to **Default (`85%`)** or **Full (`100%`)** only; dragging a window to the front/left third reorders it to **Tab #1** at Default (`85%`) size.
  - Smooth 60 fps DWM-batched animation (`BeginDeferWindowPos` + `SWP_ASYNCWINDOWPOS` + `timeBeginPeriod(1)`).
  - Preserves each tab's `100%` full-screen or `85%` default width when scrolling away with `Win+Tab` or `Alt+Tab`.
  - Full compatibility with `Win+Space` (Spotlight) and `Win+D` (Show Desktop).
- **Keybinds & Gestures (`rust-teste/shell/src/principal.rs`, `rust-teste/shell/src/gestos.rs`):**
  - `Win+Alt+3` — Toggle Scrolling Tape Tiling on/off
  - **3-finger horizontal touchpad swipe** — Switch to previous / next tile (while keeping 2-finger scroll normal inside apps/browsers)
  - `Win+Tab` / `Win+Shift+Tab` — Smoothly scroll forward / backward through all tiles (wrapping around)
  - `Win+Left` / `Right` (or `Win+Alt+H` / `L`, `Win+Alt+Left` / `Right`) — Focus left / right tile
  - `Win+F` or `Win+Up` — Set tile to Full (`100%`) width
  - `Win+Down` — Restore tile to Default (`85%`) width
  - `Win+Alt+R` — Toggle Default (`85%`) / Full (`100%`) width
  - `Win+Alt+Shift+Left` / `Right` (or `,` / `.`) — Move/swap tile left / right on the tape
