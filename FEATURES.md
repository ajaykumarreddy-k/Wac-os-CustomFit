# Features — WacOS CustomFit (`wacos-akr`)

**CustomFit User / Maintainer:** [ajaykumarreddy-k](https://github.com/ajaykumarreddy-k)  
**Upstream Source:** [renzyxreal/WacOS](https://github.com/renzyxreal/WacOS)  
**CustomFit Repository:** [ajaykumarreddy-k/Wac-os-CustomFit](https://github.com/ajaykumarreddy-k/Wac-os-CustomFit)

---

## Scrolling Tape Tiling (PaperWM / Niri) — `build-71`

Ported from **[ajaykumarreddy-k/Akr-Dots-Linux](https://github.com/ajaykumarreddy-k/Akr-Dots-Linux)** (`features.md` / `settings.lua` / `window_actions.lua`):

- **System Settings Toggle:**
  - **System Settings → Desktop & Dock → Tiling** (`tiling_scrolling`, off by default) in `rust-teste/apps/ajustes/src/paginas3.rs`.
- **Horizontal Scrolling Tape Engine (`rust-teste/shell/src/tiling.rs`):**
  - New eligible windows append to the active monitor's horizontal tape at **85% (`0.85`) width**, leaving **15%** visible for the adjacent column (`fullscreen_on_one_column = false`).
  - Automatically scrolls the tape when a new window opens or gains focus (`EVENT_SYSTEM_FOREGROUND`, `EVENT_OBJECT_SHOW`, `EVENT_OBJECT_DESTROY`).
- **Keybinds (`rust-teste/shell/src/principal.rs`):**
  - `Win+Alt+3` — Toggle Scrolling Tape Tiling on/off
  - `Win+Alt+R` — Cycle active column width (`0.25`, `0.33`, `0.50`, `0.66`, `0.75`, `0.85`, `1.0`)
  - `Win+Alt+H` / `L` or `Win+Alt+Left` / `Right` — Focus left / right column on the tape
  - `Win+Alt+Shift+Left` / `Right` (or `,` / `.`) — Move/swap column left / right on the tape
