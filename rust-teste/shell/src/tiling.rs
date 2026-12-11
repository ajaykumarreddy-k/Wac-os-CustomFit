//! Scrolling Tape Tiling (PaperWM / Niri-style) for WacOS CustomFit (wacos-akr).
//! Ported from Akr-Dots-Linux: new windows append to an infinite horizontal tape per monitor,
//! default to 85% width (15% peek of the adjacent column), animate smoothly at ~120 Hz (timeBeginPeriod(1)),
//! and support 3-finger horizontal touchpad swipe + Win+Tab / Win+Arrows / Win+F / Win+Up.
#![allow(dead_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, log, mesa, shell};

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uPeriod: u32) -> u32;
    fn timeEndPeriod(uPeriod: u32) -> u32;
}

const DEFAULT_WIDTH: f32 = 0.85;
const GAP: i32 = 8;
const T_ANIM: usize = 0x5441;

#[derive(Clone, Copy)]
struct Col {
    hwnd: isize,
    width_frac: f32,
    width_cur: f32,
    last_x: i32,
    last_w: i32,
    last_h: i32,
}

struct State {
    ev_fg: HWINEVENTHOOK,
    ev_show: HWINEVENTHOOK,
    ev_destroy: HWINEVENTHOOK,
    ev_move: HWINEVENTHOOK,
    msg_wnd: HWND,
    tapes: HashMap<isize, Vec<Col>>,
    active: HashMap<isize, isize>,
    scroll_cur: HashMap<isize, f64>,
    scroll_tgt: HashMap<isize, f64>,
    last_tick: f64,
    animating: bool,
    applying: bool,
    dragging: bool,
    hi_res_timer: bool,
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static ST: Global<Option<State>> = Global::new(None);

fn s() -> &'static mut State {
    ST.get().get_or_insert_with(|| State {
        ev_fg: HWINEVENTHOOK::default(),
        ev_show: HWINEVENTHOOK::default(),
        ev_destroy: HWINEVENTHOOK::default(),
        ev_move: HWINEVENTHOOK::default(),
        msg_wnd: HWND::default(),
        tapes: HashMap::new(),
        active: HashMap::new(),
        scroll_cur: HashMap::new(),
        scroll_tgt: HashMap::new(),
        last_tick: 0.0,
        animating: false,
        applying: false,
        dragging: false,
        hi_res_timer: false,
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

unsafe fn compute_target(hm: HMONITOR, focus_hwnd: Option<HWND>) -> Option<(f64, i32)> {
    let st = s();
    let key = hm.0 as isize;
    let tape = st.tapes.get_mut(&key)?;
    prune_tape(tape);
    if tape.is_empty() {
        st.active.remove(&key);
        st.scroll_cur.remove(&key);
        st.scroll_tgt.remove(&key);
        return None;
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
    let mut cur_x = 0i32;
    let mut active_x = 0i32;
    let mut active_w = avail_w;
    for (i, col) in tape.iter().enumerate() {
        let w = ((avail_w as f32) * col.width_frac).round() as i32;
        let w = w.clamp(200, avail_w);
        if i == active_idx {
            active_x = cur_x;
            active_w = w;
        }
        cur_x += w + GAP;
    }
    let total_w = (cur_x - GAP).max(avail_w);
    let max_scroll = (total_w - avail_w).max(0);
    let tgt = if active_idx + 1 < tape.len() || tape.len() == 1 || active_w >= avail_w {
        active_x
    } else {
        active_x + active_w - avail_w
    }
    .clamp(0, max_scroll) as f64;
    Some((tgt, max_scroll))
}

unsafe fn apply_monitor(hm: HMONITOR) {
    let st = s();
    if st.applying || st.dragging || !is_enabled() {
        return;
    }
    let key = hm.0 as isize;
    let Some(tape) = st.tapes.get_mut(&key) else {
        return;
    };
    prune_tape(tape);
    if tape.is_empty() {
        return;
    }

    let area = work_area(hm);
    let avail_w = (area.right - area.left - GAP * 2).max(200);
    let avail_h = (area.bottom - area.top - GAP * 2).max(160);
    let scroll = st.scroll_cur.get(&key).copied().unwrap_or(0.0);

    let mut xs = Vec::with_capacity(tape.len());
    let mut widths = Vec::with_capacity(tape.len());
    let mut cur_x = 0.0f64;
    for col in tape.iter() {
        let w = ((avail_w as f32) * col.width_cur).round().clamp(200.0, avail_w as f32);
        xs.push(cur_x);
        widths.push(w as i32);
        cur_x += w as f64 + GAP as f64;
    }

    st.applying = true;
    // First synchronously un-maximize any zoomed window so DeferWindowPos succeeds cleanly
    for col in tape.iter() {
        let h = HWND(col.hwnd as *mut c_void);
        if IsZoomed(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
    }
    if let Ok(mut dwp) = BeginDeferWindowPos(tape.len() as i32) {
        for (i, col) in tape.iter_mut().enumerate() {
            let h = HWND(col.hwnd as *mut c_void);
            let x = area.left + GAP + (xs[i] - scroll).round() as i32;
            let y = area.top + GAP;
            let w = widths[i];
            if col.last_x == x && col.last_w == w && col.last_h == avail_h {
                continue;
            }
            // Skip moving windows that are already parked off-screen while animating
            let was_offscreen = col.last_x != i32::MIN && (col.last_x + col.last_w < area.left - 32 || col.last_x > area.right + 32);
            let now_offscreen = x + w < area.left - 32 || x > area.right + 32;
            if st.animating && was_offscreen && now_offscreen {
                continue;
            }
            let same_size = col.last_w == w && col.last_h == avail_h;
            col.last_x = x;
            col.last_w = w;
            col.last_h = avail_h;
            let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_ASYNCWINDOWPOS;
            if same_size {
                flags |= SWP_NOSIZE;
            }
            if let Ok(next) = DeferWindowPos(dwp, h, None, x, y, w, avail_h, flags) {
                dwp = next;
            }
        }
        let _ = EndDeferWindowPos(dwp);
    }
    st.applying = false;
}

unsafe fn start_anim() {
    let st = s();
    if st.msg_wnd.0.is_null() {
        return;
    }
    if !st.animating {
        st.animating = true;
        st.last_tick = anim::now();
        SetTimer(st.msg_wnd, T_ANIM, 16, None);
    }
}

unsafe fn layout_monitor(hm: HMONITOR, focus_hwnd: Option<HWND>, animate: bool) {
    if !is_enabled() {
        return;
    }
    let Some((tgt, _)) = compute_target(hm, focus_hwnd) else {
        return;
    };
    let key = hm.0 as isize;
    let st = s();
    st.scroll_tgt.insert(key, tgt);
    if !animate || anim::reduce_motion() {
        st.scroll_cur.insert(key, tgt);
        if let Some(tape) = st.tapes.get_mut(&key) {
            for col in tape.iter_mut() {
                col.width_cur = col.width_frac;
            }
        }
        apply_monitor(hm);
        return;
    }
    st.scroll_cur.entry(key).or_insert(tgt);
    start_anim();
}

unsafe fn tick_anim() {
    let st = s();
    if !is_enabled() {
        if !st.msg_wnd.0.is_null() {
            let _ = KillTimer(st.msg_wnd, T_ANIM);
        }
        st.animating = false;
        return;
    }
    let now = anim::now();
    let dt = (now - st.last_tick).clamp(1.0, 40.0);
    st.last_tick = now;
    let speed = anim::velocidade() as f64;
    let tau = 48.0 * speed;
    let alpha = 1.0 - (-dt / tau).exp();

    let keys: Vec<isize> = st.tapes.keys().copied().collect();
    let mut still_moving = false;
    for key in keys {
        let tgt = st.scroll_tgt.get(&key).copied().unwrap_or(0.0);
        let cur = st.scroll_cur.get(&key).copied().unwrap_or(tgt);
        let next = if (tgt - cur).abs() < 0.5 {
            tgt
        } else {
            still_moving = true;
            cur + (tgt - cur) * alpha
        };
        st.scroll_cur.insert(key, next);

        if let Some(tape) = st.tapes.get_mut(&key) {
            for col in tape.iter_mut() {
                let dw = (col.width_frac - col.width_cur).abs();
                if dw < 0.001 {
                    col.width_cur = col.width_frac;
                } else {
                    still_moving = true;
                    col.width_cur += (col.width_frac - col.width_cur) * alpha as f32;
                }
            }
        }
        apply_monitor(HMONITOR(key as *mut c_void));
    }
    if !still_moving {
        if !st.msg_wnd.0.is_null() {
            let _ = KillTimer(st.msg_wnd, T_ANIM);
        }
        st.animating = false;
        // Final pass to park any off-screen columns cleanly
        let keys_final: Vec<isize> = st.tapes.keys().copied().collect();
        for key in keys_final {
            apply_monitor(HMONITOR(key as *mut c_void));
        }
    }
}

unsafe extern "system" fn msg_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_TIMER && w.0 == T_ANIM {
        tick_anim();
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}

unsafe fn ensure_window(h: HWND) {
    if !is_enabled() || !is_tileable(h) {
        return;
    }
    let hm = monitor_of(h);
    let key = hm.0 as isize;
    let hwnd_val = h.0 as isize;
    let st = s();
    for (&mk, tape) in st.tapes.iter_mut() {
        if mk != key {
            tape.retain(|c| c.hwnd != hwnd_val);
        }
    }
    let tape = st.tapes.entry(key).or_default();
    let is_new = !tape.iter().any(|c| c.hwnd == hwnd_val);
    if is_new {
        // Always append new windows at the end of the tape
        tape.push(Col {
            hwnd: hwnd_val,
            width_frac: DEFAULT_WIDTH,
            width_cur: DEFAULT_WIDTH,
            last_x: i32::MIN,
            last_w: 0,
            last_h: 0,
        });
        // Immediately size the new window to 85% and park it at current scroll_cur
        // so it never flashes full-screen or overlaps before sliding into view.
        if !st.scroll_cur.contains_key(&key) {
            st.scroll_cur.insert(key, 0.0);
        }
        apply_monitor(hm);
    }
    layout_monitor(hm, Some(h), true);
}

pub fn set_fullscreen(full: bool) {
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
        col.width_frac = if full { 1.0 } else { DEFAULT_WIDTH };
        layout_monitor(hm, Some(root), true);
    }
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
        col.width_frac = if col.width_frac < 0.95 { 1.0 } else { DEFAULT_WIDTH };
        layout_monitor(hm, Some(root), true);
    }
}

pub fn focus_step(right: bool) {
    focus_move(right, false);
}

pub fn focus_cycle(right: bool) {
    focus_move(right, true);
}

fn focus_move(right: bool, wrap: bool) {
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
        let next = if wrap {
            if right {
                (cur + 1) % tape.len()
            } else if cur == 0 {
                tape.len() - 1
            } else {
                cur - 1
            }
        } else if right {
            (cur + 1).min(tape.len() - 1)
        } else {
            cur.saturating_sub(1)
        };
        let target = HWND(tape[next].hwnd as *mut c_void);
        layout_monitor(hm, Some(target), true);
        s().applying = true;
        let _ = SetForegroundWindow(target);
        s().applying = false;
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
            layout_monitor(hm, Some(root), true);
        }
    }
}

unsafe fn on_drag_end(h: HWND) {
    if !is_enabled() || !is_tileable(h) {
        return;
    }
    let hm = monitor_of(h);
    let key = hm.0 as isize;
    let hwnd_val = h.0 as isize;
    let mut r = RECT::default();
    if GetWindowRect(h, &mut r).is_err() {
        return;
    }
    let area = work_area(hm);
    let avail_w = (area.right - area.left - GAP * 2).max(200);
    let st = s();
    let scroll = st.scroll_cur.get(&key).copied().unwrap_or(0.0);

    for (&mk, tape) in st.tapes.iter_mut() {
        if mk != key {
            tape.retain(|c| c.hwnd != hwnd_val);
        }
    }
    let tape = st.tapes.entry(key).or_default();
    prune_tape(tape);
    let cur_pos = tape.iter().position(|c| c.hwnd == hwnd_val);
    let mut col = match cur_pos {
        Some(idx) => tape.remove(idx),
        None => Col {
            hwnd: hwnd_val,
            width_frac: DEFAULT_WIDTH,
            width_cur: DEFAULT_WIDTH,
            last_x: i32::MIN,
            last_w: 0,
            last_h: 0,
        },
    };
    // Lock width to Default (0.85) or Full (1.0) — no freeform resize
    if col.width_frac < 0.95 {
        col.width_frac = DEFAULT_WIDTH;
        col.width_cur = DEFAULT_WIDTH;
    } else {
        col.width_frac = 1.0;
        col.width_cur = 1.0;
    }
    col.last_x = i32::MIN;

    let new_idx = if r.left <= area.left + avail_w / 3 {
        col.width_frac = DEFAULT_WIDTH;
        col.width_cur = DEFAULT_WIDTH;
        0
    } else {
        let drop_cx = ((r.left + r.right) as f64 * 0.5) - (area.left + GAP) as f64 + scroll;
        let mut cur_x = 0.0f64;
        let mut idx = tape.len();
        for (i, c) in tape.iter().enumerate() {
            let w = ((avail_w as f32) * c.width_frac).round().clamp(200.0, avail_w as f32) as f64;
            if drop_cx < cur_x + w * 0.5 {
                idx = i;
                break;
            }
            cur_x += w + GAP as f64;
        }
        idx
    };
    tape.insert(new_idx.min(tape.len()), col);
    layout_monitor(hm, Some(h), true);
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != 0 || h.0.is_null() || !is_enabled() || s().applying {
        return;
    }
    if ev == EVENT_SYSTEM_MOVESIZESTART {
        if is_tileable(h) {
            s().dragging = true;
        }
        return;
    }
    if ev == EVENT_SYSTEM_MOVESIZEEND {
        s().dragging = false;
        on_drag_end(h);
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
            layout_monitor(hm, None, true);
        }
        return;
    }
    if ev == EVENT_OBJECT_SHOW {
        let hwnd_val = h.0 as isize;
        if s().tapes.values().any(|t| t.iter().any(|c| c.hwnd == hwnd_val)) {
            return;
        }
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
                tape.push(Col {
                    hwnd: hwnd_val,
                    width_frac: DEFAULT_WIDTH,
                    width_cur: DEFAULT_WIDTH,
                    last_x: i32::MIN,
                    last_w: 0,
                    last_h: 0,
                });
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
        layout_monitor(hm, focus, false);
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
        if !st.hi_res_timer {
            timeBeginPeriod(1);
            st.hi_res_timer = true;
        }
        if st.msg_wnd.0.is_null() {
            let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(msg_proc), hInstance: hi, lpszClassName: w!("ShellTilingMsg"), ..Default::default() });
            st.msg_wnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("ShellTilingMsg"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hi, None).unwrap_or_default();
        }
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
        if st.ev_move.is_invalid() {
            st.ev_move = SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, None, Some(on_event), 0, 0, flags);
        }
        scan_initial();
    }
    shell::na_interface(Box::new(crate::gestos::sync));
    log!("tiling: scrolling tape enabled (85% width, 120Hz smooth + 3-finger swipe)");
}

pub fn stop() {
    ENABLED.store(false, Ordering::Relaxed);
    let st = s();
    unsafe {
        if !st.msg_wnd.0.is_null() {
            let _ = KillTimer(st.msg_wnd, T_ANIM);
        }
        st.animating = false;
        if st.hi_res_timer {
            timeEndPeriod(1);
            st.hi_res_timer = false;
        }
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
        if !st.ev_move.is_invalid() {
            let _ = UnhookWinEvent(st.ev_move);
            st.ev_move = HWINEVENTHOOK::default();
        }
        st.dragging = false;
    }
    st.tapes.clear();
    st.active.clear();
    st.scroll_cur.clear();
    st.scroll_tgt.clear();
    shell::na_interface(Box::new(crate::gestos::sync));
}

pub fn on_foreground_now() {
    if !is_enabled() {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let root = GetAncestor(fg, GA_ROOT);
            if !root.0.is_null() {
                ensure_window(root);
            }
        }
    }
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
