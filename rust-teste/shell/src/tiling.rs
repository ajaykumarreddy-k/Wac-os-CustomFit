//! Scrolling Tape Tiling (PaperWM / Niri-style) for WacOS CustomFit (wacos-akr).
//! Inspired by Akr-Dots-Linux: new windows append to an infinite horizontal tape per monitor,
//! default to 85% width (15% peek of the adjacent column), and scroll into view when opened or focused.
#![allow(dead_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{apps, log, mesa, shell};

const PRESETS: [f32; 7] = [0.25, 0.33, 0.50, 0.66, 0.75, 0.85, 1.0];
const DEFAULT_WIDTH: f32 = 0.85;
const GAP: i32 = 8;

#[derive(Clone, Copy)]
struct Col {
    hwnd: isize,
    width_frac: f32,
}

struct State {
    ev_fg: HWINEVENTHOOK,
    ev_show: HWINEVENTHOOK,
    ev_destroy: HWINEVENTHOOK,
    tapes: HashMap<isize, Vec<Col>>,
    active: HashMap<isize, isize>,
    applying: bool,
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static ST: Global<Option<State>> = Global::new(None);

fn s() -> &'static mut State {
    ST.get().get_or_insert_with(|| State {
        ev_fg: HWINEVENTHOOK::default(),
        ev_show: HWINEVENTHOOK::default(),
        ev_destroy: HWINEVENTHOOK::default(),
        tapes: HashMap::new(),
        active: HashMap::new(),
        applying: false,
    })
}

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

fn setting_on() -> bool {
    shell::setting("tiling_scrolling", "0") == "1"
}

pub fn toggle() {
    let next = !setting_on();
    shell::set_setting("tiling_scrolling", if next { "1" } else { "0" });
    reload();
    log!("tiling: scrolling tape {}", if next { "on" } else { "off" });
}

unsafe fn is_tileable(h: HWND) -> bool {
    if h.0.is_null() || !IsWindow(h).as_bool() || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
        return false;
    }
    if GetAncestor(h, GA_ROOT) != h || apps::is_shell_window(h) {
        return false;
    }
    if !GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() {
        return false;
    }
    let style = GetWindowLongW(h, GWL_STYLE) as u32;
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    if style & WS_THICKFRAME.0 == 0 || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
        return false;
    }
    let mut cloak = 0u32;
    let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut c_void, 4);
    if cloak != 0 {
        return false;
    }
    let cls = shell::class_name(h);
    if mesa::is_desk_class(&cls)
        || matches!(
            cls.as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "XamlExplorerHostIslandWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "NotifyIconOverflowWindow"
                | "ControlCenterWindow"
                | "TaskListThumbnailWnd"
                | "#32768"
                | "tooltips_class32"
        )
    {
        return false;
    }
    let mut r = RECT::default();
    GetWindowRect(h, &mut r).is_ok() && (r.right - r.left) >= 120 && (r.bottom - r.top) >= 80
}

unsafe fn monitor_of(h: HWND) -> HMONITOR {
    MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)
}

unsafe fn work_area(hm: HMONITOR) -> RECT {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(hm, &mut mi);
    mi.rcWork
}

unsafe fn prune_tape(tape: &mut Vec<Col>) {
    tape.retain(|c| {
        let h = HWND(c.hwnd as *mut c_void);
        IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool()
    });
}

unsafe fn layout_monitor(hm: HMONITOR, focus_hwnd: Option<HWND>) {
    let st = s();
    if st.applying || !is_enabled() {
        return;
    }
    let key = hm.0 as isize;
    let Some(tape) = st.tapes.get_mut(&key) else {
        return;
    };
    prune_tape(tape);
    if tape.is_empty() {
        st.active.remove(&key);
        return;
    }
    let active_idx = focus_hwnd
        .and_then(|fh| tape.iter().position(|c| c.hwnd == fh.0 as isize))
        .or_else(|| {
            st.active
                .get(&key)
                .and_then(|&ah| tape.iter().position(|c| c.hwnd == ah))
        })
        .unwrap_or(tape.len() - 1);
    st.active.insert(key, tape[active_idx].hwnd);

    let area = work_area(hm);
    let avail_w = (area.right - area.left - GAP * 2).max(200);
    let avail_h = (area.bottom - area.top - GAP * 2).max(160);

    // Compute tape-local X coordinates for each column
    let mut widths = Vec::with_capacity(tape.len());
    let mut xs = Vec::with_capacity(tape.len());
    let mut cur_x = 0i32;
    for col in tape.iter() {
        let w = ((avail_w as f32) * col.width_frac).round() as i32;
        let w = w.clamp(200, avail_w);
        xs.push(cur_x);
        widths.push(w);
        cur_x += w + GAP;
    }

    // PaperWM / Niri scrolling placement:
    // - If active column has a right neighbor, align active left edge to area.left + GAP (right neighbor peeks at ~15%).
    // - If active column is the last one and has a left neighbor, align its right edge to area.right - GAP (left neighbor peeks).
    // - Single column: fullscreen_on_one_column = false -> stays at DEFAULT_WIDTH (85%) at area.left + GAP.
    let active_x = xs[active_idx];
    let active_w = widths[active_idx];
    let scroll_x = if active_idx + 1 < tape.len() || tape.len() == 1 || active_w >= avail_w {
        active_x
    } else {
        active_x + active_w - avail_w
    };

    st.applying = true;
    if let Ok(mut dwp) = BeginDeferWindowPos(tape.len() as i32) {
        for (i, col) in tape.iter().enumerate() {
            let h = HWND(col.hwnd as *mut c_void);
            if IsZoomed(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            let x = area.left + GAP + xs[i] - scroll_x;
            let y = area.top + GAP;
            let w = widths[i];
            if let Ok(next) = DeferWindowPos(dwp, h, None, x, y, w, avail_h, SWP_NOZORDER | SWP_NOACTIVATE) {
                dwp = next;
            }
        }
        let _ = EndDeferWindowPos(dwp);
    }
    st.applying = false;
}

unsafe fn ensure_window(h: HWND) {
    if !is_enabled() || !is_tileable(h) {
        return;
    }
    let hm = monitor_of(h);
    let key = hm.0 as isize;
    let hwnd_val = h.0 as isize;
    let st = s();
    // Remove from any other monitor tape if moved across monitors
    for (&mk, tape) in st.tapes.iter_mut() {
        if mk != key {
            tape.retain(|c| c.hwnd != hwnd_val);
        }
    }
    let tape = st.tapes.entry(key).or_default();
    if !tape.iter().any(|c| c.hwnd == hwnd_val) {
        let insert_at = st
            .active
            .get(&key)
            .and_then(|&ah| tape.iter().position(|c| c.hwnd == ah))
            .map(|i| i + 1)
            .unwrap_or(tape.len());
        tape.insert(insert_at, Col { hwnd: hwnd_val, width_frac: DEFAULT_WIDTH });
    }
    layout_monitor(hm, Some(h));
}

pub fn cycle_width() {
    if !is_enabled() {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return;
        }
        let root = GetAncestor(fg, GA_ROOT);
        if root.0.is_null() || !is_tileable(root) {
            return;
        }
        let hm = monitor_of(root);
        let key = hm.0 as isize;
        let hwnd_val = root.0 as isize;
        let st = s();
        let Some(tape) = st.tapes.get_mut(&key) else {
            return;
        };
        let Some(col) = tape.iter_mut().find(|c| c.hwnd == hwnd_val) else {
            return;
        };
        let closest = PRESETS
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| ((**a - col.width_frac).abs()).total_cmp(&((**b - col.width_frac).abs())))
            .map(|(i, _)| i)
            .unwrap_or(5);
        col.width_frac = PRESETS[(closest + 1) % PRESETS.len()];
        layout_monitor(hm, Some(root));
    }
}

pub fn focus_step(right: bool) {
    if !is_enabled() {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        let root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOT) };
        let hm = if root.0.is_null() {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        } else {
            monitor_of(root)
        };
        let key = hm.0 as isize;
        let st = s();
        let Some(tape) = st.tapes.get_mut(&key) else {
            return;
        };
        prune_tape(tape);
        if tape.is_empty() {
            return;
        }
        let cur = tape
            .iter()
            .position(|c| c.hwnd == root.0 as isize)
            .or_else(|| st.active.get(&key).and_then(|&ah| tape.iter().position(|c| c.hwnd == ah)))
            .unwrap_or(0);
        let next = if right {
            (cur + 1).min(tape.len() - 1)
        } else {
            cur.saturating_sub(1)
        };
        let target = HWND(tape[next].hwnd as *mut c_void);
        layout_monitor(hm, Some(target));
        let _ = SetForegroundWindow(target);
    }
}

pub fn move_step(right: bool) {
    if !is_enabled() {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return;
        }
        let root = GetAncestor(fg, GA_ROOT);
        if root.0.is_null() {
            return;
        }
        let hm = monitor_of(root);
        let key = hm.0 as isize;
        let st = s();
        let Some(tape) = st.tapes.get_mut(&key) else {
            return;
        };
        prune_tape(tape);
        let Some(cur) = tape.iter().position(|c| c.hwnd == root.0 as isize) else {
            return;
        };
        let next = if right {
            (cur + 1).min(tape.len() - 1)
        } else {
            cur.saturating_sub(1)
        };
        if cur != next {
            tape.swap(cur, next);
            layout_monitor(hm, Some(root));
        }
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != 0 || h.0.is_null() || !is_enabled() {
        return;
    }
    if ev == EVENT_OBJECT_DESTROY {
        let hwnd_val = h.0 as isize;
        let st = s();
        let mut changed_mon = None;
        for (&mk, tape) in st.tapes.iter_mut() {
            if let Some(pos) = tape.iter().position(|c| c.hwnd == hwnd_val) {
                tape.remove(pos);
                changed_mon = Some(HMONITOR(mk as *mut c_void));
                break;
            }
        }
        if let Some(hm) = changed_mon {
            layout_monitor(hm, None);
        }
        return;
    }
    ensure_window(h);
}

unsafe fn scan_initial() {
    unsafe extern "system" fn enum_cb(h: HWND, _: LPARAM) -> BOOL {
        if is_tileable(h) {
            let hm = monitor_of(h);
            let key = hm.0 as isize;
            let st = s();
            let tape = st.tapes.entry(key).or_default();
            let hwnd_val = h.0 as isize;
            if !tape.iter().any(|c| c.hwnd == hwnd_val) {
                tape.push(Col { hwnd: hwnd_val, width_frac: DEFAULT_WIDTH });
            }
        }
        TRUE
    }
    let _ = EnumWindows(Some(enum_cb), LPARAM(0));
    let fg = GetForegroundWindow();
    let fg_root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOT) };
    let keys: Vec<isize> = s().tapes.keys().copied().collect();
    for k in keys {
        let hm = HMONITOR(k as *mut c_void);
        let focus = (!fg_root.0.is_null() && monitor_of(fg_root).0 as isize == k).then_some(fg_root);
        layout_monitor(hm, focus);
    }
}

pub fn start() {
    if shell::foto() {
        return;
    }
    let on = setting_on();
    ENABLED.store(on, Ordering::Relaxed);
    if !on {
        return;
    }
    let st = s();
    unsafe {
        let flags = WINEVENT_OUTOFCONTEXT | shell::sem_proprio();
        if st.ev_fg.is_invalid() {
            st.ev_fg = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_event), 0, 0, flags);
        }
        if st.ev_show.is_invalid() {
            st.ev_show = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_event), 0, 0, flags);
        }
        if st.ev_destroy.is_invalid() {
            st.ev_destroy = SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY, None, Some(on_event), 0, 0, flags);
        }
        scan_initial();
    }
    log!("tiling: scrolling tape enabled (85% width)");
}

pub fn stop() {
    ENABLED.store(false, Ordering::Relaxed);
    let st = s();
    unsafe {
        if !st.ev_fg.is_invalid() {
            let _ = UnhookWinEvent(st.ev_fg);
            st.ev_fg = HWINEVENTHOOK::default();
        }
        if !st.ev_show.is_invalid() {
            let _ = UnhookWinEvent(st.ev_show);
            st.ev_show = HWINEVENTHOOK::default();
        }
        if !st.ev_destroy.is_invalid() {
            let _ = UnhookWinEvent(st.ev_destroy);
            st.ev_destroy = HWINEVENTHOOK::default();
        }
    }
    st.tapes.clear();
    st.active.clear();
}

pub fn reload() {
    let want = setting_on();
    let was = is_enabled();
    if want && !was {
        start();
    } else if !want && was {
        stop();
    }
}
