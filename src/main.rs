#![windows_subsystem = "windows"]
mod explorer;
mod previews;

use previews::{bar::{self, Action, Item}, View};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use windows::core::{w, Result};
use windows::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::AttachThreadInput},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

const TOGGLE: u32 = WM_APP; // wparam: 1 abrir, 0 cerrar
const MIDDLE_START: u32 = WM_APP + 1;
const MIDDLE_END: u32 = WM_APP + 2;
static VISIBLE: AtomicBool = AtomicBool::new(false);
static HELD: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static MIDDLE_PENDING: AtomicBool = AtomicBool::new(false);
static MIDDLE_START_X: AtomicIsize = AtomicIsize::new(0);
static MIDDLE_START_Y: AtomicIsize = AtomicIsize::new(0);
thread_local! {
    static VIEW: RefCell<Option<Box<dyn View>>> = RefCell::new(None);
    static PREVIOUS: Cell<isize> = Cell::new(0);
    static PREVIOUS_FOCUS: Cell<isize> = Cell::new(0);
    static NATURAL: Cell<(i32, i32)> = Cell::new((0, 0));
    static SHAPE: Cell<(i32, i32)> = Cell::new((1, 1)); // proporción al redimensionar
    static FULL: Cell<Option<RECT>> = Cell::new(None);
    static HOVER: Cell<(i32, i32)> = Cell::new((-1, -1));
    static SLIDING: Cell<Option<bool>> = Cell::new(None);
    static MIDDLE_DRAG: Cell<Option<(POINT, POINT)>> = Cell::new(None);
}

fn with<R>(f: impl FnOnce(&mut Box<dyn View>) -> R) -> Option<R> {
    VIEW.with(|v| v.try_borrow_mut().ok()?.as_mut().map(f))
}
unsafe fn dp(hwnd: HWND, n: i32) -> i32 { n * GetDpiForWindow(hwnd) as i32 / 96 }
unsafe fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = GetClientRect(hwnd, &mut r);
    r
}
unsafe fn bar_rect(hwnd: HWND) -> RECT {
    let mut r = client(hwnd);
    r.top = r.bottom - dp(hwnd, 44);
    r
}
unsafe fn monitor(hwnd: HWND) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
    mi
}
unsafe fn redraw(hwnd: HWND) { let _ = InvalidateRect(hwnd, None, false); }

// controles de la vista + pantalla completa
unsafe fn items() -> Vec<Item> {
    let mut list = with(|v| v.controls()).unwrap_or_default();
    if NATURAL.get().1 > 0 {
        let icon = if FULL.get().is_some() { "\u{E73F}" } else { "\u{E740}" };
        list.push(Item::Button(icon, Action::Full));
    }
    list
}

unsafe fn relayout(hwnd: HWND) {
    let mut area = client(hwnd);
    area.bottom = bar_rect(hwnd).top;
    with(|v| v.layout(area));
    redraw(hwnd);
}

unsafe fn move_to(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
}

unsafe fn place(hwnd: HWND, from: HWND) {
    let Some((w, h)) = with(|v| v.size()) else { return };
    NATURAL.set((w, h));
    let r = monitor(from).rcWork;
    let kw = (r.right - r.left) as f32 * 0.75 / w.max(1) as f32;
    let kh = if h > 0 { (r.bottom - r.top) as f32 * 0.75 / h as f32 } else { 1.0 };
    let k = kw.min(kh).min(1.0);
    let cw = ((w as f32 * k) as i32).max(dp(hwnd, 360));
    let ch = if h > 0 { ((h as f32 * k) as i32).max(dp(hwnd, 200)) } else { 0 };
    SHAPE.set((cw, ch));
    let total = ch + dp(hwnd, 44);
    let (x, y) = if from == hwnd {
        let mut current = RECT::default();
        if GetWindowRect(hwnd, &mut current).is_ok() {
            (
                current.left.clamp(r.left, (r.right - cw).max(r.left)),
                current.top.clamp(r.top, (r.bottom - total).max(r.top)),
            )
        } else {
            ((r.left + r.right - cw) / 2, (r.top + r.bottom - total) / 2)
        }
    } else {
        ((r.left + r.right - cw) / 2, (r.top + r.bottom - total) / 2)
    };
    move_to(hwnd, x, y, cw, total);
}

unsafe fn toggle_full(hwnd: HWND) {
    let (r, saved) = match FULL.take() {
        Some(r) => (r, None),
        None => {
            let mut old = RECT::default();
            let _ = GetWindowRect(hwnd, &mut old);
            (monitor(hwnd).rcMonitor, Some(old))
        }
    };
    FULL.set(saved);
    FULLSCREEN.store(saved.is_some(), SeqCst);
    move_to(hwnd, r.left, r.top, r.right - r.left, r.bottom - r.top);
}

unsafe fn act(hwnd: HWND, a: Action) {
    if matches!(a, Action::Full) { toggle_full(hwnd) } else { with(|v| v.action(a)); }
    redraw(hwnd);
}

// Los bordes redimensionan; el resto de la ventana queda disponible para sus controles.
unsafe fn hit_test(hwnd: HWND, l: LPARAM) -> u32 {
    let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
    let _ = ScreenToClient(hwnd, &mut p);
    let c = client(hwnd);
    if FULL.get().is_none() {
        let (m, tall) = (dp(hwnd, 7), SHAPE.get().1 > 0);
        let (left, right) = (p.x < m, p.x >= c.right - m);
        let (top, bottom) = (tall && p.y < m, tall && p.y >= c.bottom - m);
        let code = match (left, right, top, bottom) {
            (true, _, true, _) => HTTOPLEFT, (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT,
            (true, ..) => HTLEFT, (_, true, ..) => HTRIGHT,
            (_, _, true, _) => HTTOP, (_, _, _, true) => HTBOTTOM,
            _ => 0,
        };
        if code != 0 { return code; }
    }
    HTCLIENT
}

// mantiene la proporción al arrastrar un borde
unsafe fn sizing(hwnd: HWND, edge: usize, r: &mut RECT) {
    let (cw, ch) = SHAPE.get();
    let bar = dp(hwnd, 44);
    let mut width = r.right - r.left;
    if (edge == 3 || edge == 6) && ch > 0 { width = (r.bottom - r.top - bar) * cw / ch; }
    width = width.max(dp(hwnd, 360));
    let height = width * ch / cw.max(1) + bar;
    if [1, 4, 7].contains(&edge) { r.left = r.right - width } else { r.right = r.left + width }
    if [3, 4, 5].contains(&edge) { r.top = r.bottom - height } else { r.bottom = r.top + height }
}

unsafe fn mouse(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) {
    let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
    let (r, list) = (bar_rect(hwnd), items());
    match msg {
        WM_LBUTTONDOWN => {
            SetCapture(hwnd);
            if y < r.top {
                with(|v| v.event(msg, w, l));
            } else if let Some(a) = bar::hit(&list, r, x, y) {
                SLIDING.set(match a { Action::Seek(_) => Some(false), Action::Volume(_) => Some(true), _ => None });
                act(hwnd, a);
            }
        }
        WM_MOUSEMOVE => {
            HOVER.set((x, y));
            if GetCapture() == hwnd {
                if let Some(volume) = SLIDING.get() {
                    if let Some(a) = bar::slide(&list, r, x, volume) { act(hwnd, a); }
                } else {
                    with(|v| v.event(msg, w, l));
                }
            }
        }
        _ => {
            SLIDING.set(None);
            with(|v| v.event(msg, w, l));
            let _ = ReleaseCapture();
        }
    }
    redraw(hwnd);
}

// doble búfer: sin parpadeos
unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    let c = client(hwnd);
    let mem = CreateCompatibleDC(dc);
    let bitmap = CreateCompatibleBitmap(dc, c.right, c.bottom);
    let old = SelectObject(mem, bitmap);
    bar::fill(mem, c, bar::BG);
    let list = items();
    with(|v| v.paint(mem));
    let (x, y) = HOVER.get();
    bar::draw(mem, bar_rect(hwnd), &list, POINT { x, y });
    let _ = BitBlt(dc, 0, 0, c.right, c.bottom, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    let _ = DeleteObject(bitmap);
    let _ = DeleteDC(mem);
    let _ = EndPaint(hwnd, &ps);
}

unsafe fn key_action(vk: u16) -> Option<bool> {
    let mods = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN];
    if mods.iter().any(|m| GetAsyncKeyState(m.0 as i32) < 0) { return None; }
    let fg = GetForegroundWindow();
    let files = explorer::file_list_focused(fg);
    let ours = fg.0 as isize == WINDOW.load(SeqCst);
    if VISIBLE.load(SeqCst) && (ours || files) { Some(false) }
    else if vk == VK_SPACE.0 && files { Some(true) }
    else { None }
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let vk = (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode as u16;
        if vk == VK_SPACE.0 || vk == VK_ESCAPE.0 {
            if w.0 as u32 == WM_KEYUP {
                if HELD.swap(false, SeqCst) { return LRESULT(1); }
            } else if HELD.load(SeqCst) {
                return LRESULT(1);
            } else if let Some(open) = key_action(vk) {
                HELD.store(true, SeqCst);
                let _ = PostMessageW(HWND(WINDOW.load(SeqCst) as _), TOGGLE, WPARAM(open as usize), LPARAM(0));
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, w, l)
}

unsafe extern "system" fn mouse_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        match w.0 as u32 {
            WM_MBUTTONDOWN if VISIBLE.load(SeqCst) && !FULLSCREEN.load(SeqCst) => {
                let data = &*(l.0 as *const MSLLHOOKSTRUCT);
                let hwnd = HWND(WINDOW.load(SeqCst) as _);
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_ok()
                    && data.pt.x >= r.left && data.pt.x < r.right
                    && data.pt.y >= r.top && data.pt.y < r.bottom
                {
                    let target = WindowFromPoint(data.pt);
                    if (target == hwnd || IsChild(hwnd, target).as_bool())
                        && MIDDLE_PENDING.compare_exchange(false, true, SeqCst, SeqCst).is_ok()
                    {
                        MIDDLE_START_X.store(data.pt.x as isize, SeqCst);
                        MIDDLE_START_Y.store(data.pt.y as isize, SeqCst);
                        if PostMessageW(hwnd, MIDDLE_START, WPARAM(0), LPARAM(0)).is_ok() {
                            return LRESULT(1);
                        }
                        MIDDLE_PENDING.store(false, SeqCst);
                    }
                }
            }
            WM_MBUTTONUP => {
                if MIDDLE_PENDING.load(SeqCst) {
                    let hwnd = HWND(WINDOW.load(SeqCst) as _);
                    let _ = PostMessageW(hwnd, MIDDLE_END, WPARAM(0), LPARAM(0));
                    return LRESULT(1);
                }
            }
            _ => {}
        }
    }
    CallNextHookEx(HHOOK::default(), code, w, l)
}

unsafe fn begin_middle_drag(hwnd: HWND) {
    if !VISIBLE.load(SeqCst) || FULLSCREEN.load(SeqCst) { return; }
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() { return; }
    let start = POINT {
        x: MIDDLE_START_X.load(SeqCst) as i32,
        y: MIDDLE_START_Y.load(SeqCst) as i32,
    };
    MIDDLE_DRAG.with(|drag| drag.set(Some((start, POINT { x: r.left, y: r.top }))));
    SetCapture(hwnd);
}

unsafe fn move_middle_drag(hwnd: HWND, l: LPARAM) {
    let Some((start, origin)) = MIDDLE_DRAG.with(|drag| drag.get()) else { return };
    let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
    let _ = ClientToScreen(hwnd, &mut p);
    let _ = SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        origin.x + p.x - start.x,
        origin.y + p.y - start.y,
        0,
        0,
        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
    );
}

unsafe fn end_middle_drag(hwnd: HWND) {
    MIDDLE_PENDING.store(false, SeqCst);
    MIDDLE_DRAG.with(|drag| drag.set(None));
    if GetCapture() == hwnd { let _ = ReleaseCapture(); }
}

unsafe fn open(hwnd: HWND) {
    if VISIBLE.load(SeqCst) { return; }
    let previous = GetForegroundWindow();
    let previous_focus = explorer::file_list_focus(previous);
    let Some(path) = explorer::selected_file() else { return };
    let m = monitor(previous).rcMonitor;
    let Ok(view) = previews::open(hwnd, &path, (m.right - m.left, m.bottom - m.top)) else { return };
    PREVIOUS.set(previous.0 as isize);
    PREVIOUS_FOCUS.set(previous_focus.map_or(0, |focus| focus.0 as isize));
    VIEW.with(|v| *v.borrow_mut() = Some(view));
    place(hwnd, previous);
    relayout(hwnd);
    VISIBLE.store(true, SeqCst);
    // una pulsación de Alt permite tomar el foco
    keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
    keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
}

unsafe fn close(hwnd: HWND) {
    if !VISIBLE.swap(false, SeqCst) { return; }
    MIDDLE_PENDING.store(false, SeqCst);
    end_middle_drag(hwnd);
    if GetForegroundWindow() == hwnd {
        let previous = HWND(PREVIOUS.get() as _);
        let previous_focus = HWND(PREVIOUS_FOCUS.get() as _);
        if IsWindow(previous).as_bool() {
            let current_thread = GetWindowThreadProcessId(hwnd, None);
            let previous_thread = GetWindowThreadProcessId(previous, None);
            let can_restore_focus = !previous_focus.0.is_null() && IsWindow(previous_focus).as_bool();
            let same_thread = current_thread != 0 && current_thread == previous_thread;
            let attached = can_restore_focus && current_thread != 0 && previous_thread != 0
                && !same_thread
                && AttachThreadInput(current_thread, previous_thread, BOOL(1)).as_bool();
            let _ = SetForegroundWindow(previous);
            if can_restore_focus && (same_thread || attached) {
                let _ = SetFocus(previous_focus);
            }
            if attached {
                let _ = AttachThreadInput(current_thread, previous_thread, BOOL(0));
            }
        }
    }
    let _ = ShowWindow(hwnd, SW_HIDE);
    FULL.set(None);
    FULLSCREEN.store(false, SeqCst);
    SLIDING.set(None);
    HOVER.set((-1, -1));
    let old = VIEW.with(|v| v.borrow_mut().take());
    drop(old); // libera memoria, reproductor y controles
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        TOGGLE if w.0 == 1 => open(hwnd),
        TOGGLE => close(hwnd),
        MIDDLE_START => begin_middle_drag(hwnd),
        MIDDLE_END => end_middle_drag(hwnd),
        WM_NCCALCSIZE if w.0 != 0 => {} // sin marco
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => relayout(hwnd),
        WM_PAINT => paint(hwnd),
        WM_NCHITTEST => return LRESULT(hit_test(hwnd, l) as isize),
        WM_SIZING => {
            sizing(hwnd, w.0, &mut *(l.0 as *mut RECT));
            return LRESULT(1);
        }
        WM_MOUSEMOVE if MIDDLE_DRAG.with(|drag| drag.get().is_some()) => move_middle_drag(hwnd, l),
        WM_CAPTURECHANGED => MIDDLE_DRAG.with(|drag| drag.set(None)),
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => mouse(hwnd, msg, w, l),
        WM_NCMOUSEMOVE => {
            if HOVER.replace((-1, -1)) != (-1, -1) { redraw(hwnd); }
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_CTLCOLORSTATIC => {
            let dc = HDC(w.0 as _);
            SetTextColor(dc, COLORREF(0x00DDDDDD));
            SetBkColor(dc, bar::BG);
            SetDCBrushColor(dc, bar::BG);
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        WM_TIMER => {
            with(|v| v.event(msg, w, l));
            let size = with(|v| v.size());
            if FULL.get().is_none() && size.is_some_and(|s| s != NATURAL.get()) { place(hwnd, hwnd); }
            redraw(hwnd);
        }
        WM_COMMAND | WM_SETFOCUS | WM_NOTIFY | WM_KEYDOWN | WM_MOUSEWHEEL => {
            with(|v| v.event(msg, w, l));
            if msg == WM_KEYDOWN || msg == WM_MOUSEWHEEL { redraw(hwnd); }
        }
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: 8, dwICC: ICC_LISTVIEW_CLASSES });
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc), hInstance: instance, lpszClassName: w!("FastLook"),
            hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, class.lpszClassName, w!(""),
            WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN, 0, 0, 0, 0, None, None, instance, None)?;
        WINDOW.store(hwnd.0 as isize, SeqCst);
        let (round, off) = (2u32, BOOL(1));
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as _, 4);
        // el teclado va en su propio hilo para que nunca espere a una carga
        std::thread::spawn(|| {
            let _ = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), HINSTANCE::default(), 0);
            let _ = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), HINSTANCE::default(), 0);
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {}
        });
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    Ok(())
}
