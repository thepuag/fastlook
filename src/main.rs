#![windows_subsystem = "windows"]
mod controls;
mod explorer;
mod previews;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering::SeqCst};
use windows::core::{w, Result};
use windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{Com::*, LibraryLoader::GetModuleHandleW, Threading::AttachThreadInput},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const TOGGLE: u32 = WM_APP; // wparam: 1 abrir, 0 cerrar
static VISIBLE: AtomicBool = AtomicBool::new(false);
static HELD: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static CONTROL_KIND: AtomicIsize = AtomicIsize::new(0); // 0 genérico, 1 medios, 2 imagen, 3 páginas

// El hook de ratón se ejecuta en el hilo del hook, independientemente de los controles hijos.
static POINTER_MODE: AtomicIsize = AtomicIsize::new(0); // 0 ninguno, 1 mover, 2 redimensionar
static POINTER_EDGES: AtomicIsize = AtomicIsize::new(0); // izquierda=1, derecha=2, arriba=4, abajo=8
static POINTER_X: AtomicIsize = AtomicIsize::new(0);
static POINTER_Y: AtomicIsize = AtomicIsize::new(0);
static ORIGIN_LEFT: AtomicIsize = AtomicIsize::new(0);
static ORIGIN_TOP: AtomicIsize = AtomicIsize::new(0);
static ORIGIN_RIGHT: AtomicIsize = AtomicIsize::new(0);
static ORIGIN_BOTTOM: AtomicIsize = AtomicIsize::new(0);
static POINTER_RATIO: AtomicU64 = AtomicU64::new(1.0f64.to_bits());

thread_local! {
    static VIEW: RefCell<Option<Box<dyn previews::View>>> = RefCell::new(None);
    static PREVIOUS: Cell<isize> = Cell::new(0);
    static PREVIOUS_FOCUS: Cell<isize> = Cell::new(0);
    static WINDOWED_RECT: Cell<Option<RECT>> = Cell::new(None);
    static CONTROL_CAPTURE: Cell<bool> = Cell::new(false);
}

unsafe fn action(vk: u16) -> Option<bool> {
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
            } else if let Some(open) = action(vk) {
                HELD.store(true, SeqCst);
                let _ = PostMessageW(HWND(WINDOW.load(SeqCst) as _), TOGGLE, WPARAM(open as usize), LPARAM(0));
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, w, l)
}

fn control_hit_model() -> controls::Model {
    match CONTROL_KIND.load(SeqCst) {
        1 => controls::Model::Media { playing: false, position: 0.0, volume: 0.0 },
        2 => controls::Model::Image,
        3 => controls::Model::Pages { page: 1, total: 1 },
        _ => controls::Model::Generic,
    }
}

unsafe fn is_vertical_scrollbar_at(hwnd: HWND, p: POINT) -> bool {
    let mut target = WindowFromPoint(p);
    while target != hwnd && !target.0.is_null() && IsChild(hwnd, target).as_bool() {
        let mut info = SCROLLBARINFO {
            cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32,
            ..Default::default()
        };
        if GetScrollBarInfo(target, OBJID_VSCROLL, &mut info).is_ok() {
            let r = info.rcScrollBar;
            if p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom {
                return true;
            }
        }
        let Ok(parent) = GetParent(target) else { break };
        target = parent;
    }
    false
}

unsafe fn begin_pointer(hwnd: HWND, p: POINT) {
    if !VISIBLE.load(SeqCst) || FULLSCREEN.load(SeqCst) { return; }
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() { return; }
    if p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom { return; }
    if is_vertical_scrollbar_at(hwnd, p) {
        POINTER_MODE.store(0, SeqCst);
        return;
    }

    let border = (GetDpiForWindow(hwnd).max(96) as i32 * 8 / 96).max(7);
    let left = p.x - r.left < border;
    let right = r.right - p.x <= border;
    let top = p.y - r.top < border;
    let bottom = r.bottom - p.y <= border;
    let edges = (if left { 1 } else { 0 }) | (if right { 2 } else { 0 })
        | (if top { 4 } else { 0 }) | (if bottom { 8 } else { 0 });

    // La barra de controles queda reservada para sus acciones, no para arrastrar.
    if edges == 0 && p.y >= r.bottom - controls::bar_height(hwnd) {
        POINTER_MODE.store(0, SeqCst);
        return;
    }

    POINTER_X.store(p.x as isize, SeqCst);
    POINTER_Y.store(p.y as isize, SeqCst);
    ORIGIN_LEFT.store(r.left as isize, SeqCst);
    ORIGIN_TOP.store(r.top as isize, SeqCst);
    ORIGIN_RIGHT.store(r.right as isize, SeqCst);
    ORIGIN_BOTTOM.store(r.bottom as isize, SeqCst);
    let ratio = (r.right - r.left) as f64 / (r.bottom - r.top).max(1) as f64;
    POINTER_RATIO.store(ratio.to_bits(), SeqCst);
    POINTER_EDGES.store(edges as isize, SeqCst);
    POINTER_MODE.store(if edges == 0 { 1 } else { 2 }, SeqCst);
}

unsafe fn move_or_resize(hwnd: HWND, p: POINT) {
    let mode = POINTER_MODE.load(SeqCst);
    if mode == 0 || !VISIBLE.load(SeqCst) { return; }
    let dx = p.x - POINTER_X.load(SeqCst) as i32;
    let dy = p.y - POINTER_Y.load(SeqCst) as i32;
    if dx.abs() < 2 && dy.abs() < 2 { return; }

    let left0 = ORIGIN_LEFT.load(SeqCst) as i32;
    let top0 = ORIGIN_TOP.load(SeqCst) as i32;
    let right0 = ORIGIN_RIGHT.load(SeqCst) as i32;
    let bottom0 = ORIGIN_BOTTOM.load(SeqCst) as i32;
    let ow = right0 - left0;
    let oh = bottom0 - top0;

    if mode == 1 {
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, left0 + dx, top0 + dy, ow, oh,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        return;
    }

    let edges = POINTER_EDGES.load(SeqCst) as i32;
    let hor = edges & 3 != 0;
    let ver = edges & 12 != 0;
    let ratio = f64::from_bits(POINTER_RATIO.load(SeqCst)).clamp(0.1, 10.0);
    let mut nw = ow as f64;
    let mut nh = oh as f64;
    let candidate_w = if edges & 1 != 0 { ow - dx } else if edges & 2 != 0 { ow + dx } else { ow };
    let candidate_h = if edges & 4 != 0 { oh - dy } else if edges & 8 != 0 { oh + dy } else { oh };

    if hor && ver {
        let changed_w = (candidate_w - ow).abs() as f64;
        let changed_h = (candidate_h - oh).abs() as f64 * ratio;
        if changed_w >= changed_h {
            nw = candidate_w.max(100) as f64;
            nh = nw / ratio;
        } else {
            nh = candidate_h.max(100) as f64;
            nw = nh * ratio;
        }
    } else if hor {
        nw = candidate_w.max(100) as f64;
        nh = nw / ratio;
    } else if ver {
        nh = candidate_h.max(100) as f64;
        nw = nh * ratio;
    }

    // Conserva una proporción exacta, también al alcanzar el tamaño mínimo.
    let min_scale = (240.0 / nw).max((controls::bar_height(hwnd) as f64 + 8.0) / nh).max(1.0);
    nw *= min_scale;
    nh *= min_scale;
    let nw = nw.round() as i32;
    let nh = nh.round() as i32;
    let left = if edges & 1 != 0 { right0 - nw }
        else if edges & 2 != 0 { left0 }
        else { left0 + (ow - nw) / 2 };
    let top = if edges & 4 != 0 { bottom0 - nh }
        else if edges & 8 != 0 { top0 }
        else { top0 + (oh - nh) / 2 };
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, left, top, nw, nh, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
}

unsafe extern "system" fn mouse_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = w.0 as u32;
        // WM_MOUSEMOVE es muy frecuente en todo el sistema. Fuera de un arrastre,
        // se pasa al siguiente hook sin leer estructuras ni consultar la ventana.
        if event == WM_MOUSEMOVE && POINTER_MODE.load(SeqCst) == 0 {
            return CallNextHookEx(HHOOK::default(), code, w, l);
        }
        let hwnd = HWND(WINDOW.load(SeqCst) as _);
        match event {
            WM_LBUTTONDOWN => {
                let data = &*(l.0 as *const MSLLHOOKSTRUCT);
                begin_pointer(hwnd, data.pt);
            }
            WM_MOUSEMOVE => {
                let data = &*(l.0 as *const MSLLHOOKSTRUCT);
                move_or_resize(hwnd, data.pt);
            }
            WM_LBUTTONUP => POINTER_MODE.store(0, SeqCst),
            _ => {}
        }
    }
    CallNextHookEx(HHOOK::default(), code, w, l)
}

unsafe fn toggle_fullscreen(hwnd: HWND) {
    if !FULLSCREEN.load(SeqCst) {
        let mut current = RECT::default();
        if GetWindowRect(hwnd, &mut current).is_err() { return; }
        WINDOWED_RECT.set(Some(current));
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { return; }
        let r = mi.rcMonitor;
        FULLSCREEN.store(true, SeqCst);
        POINTER_MODE.store(0, SeqCst);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    } else {
        let Some(r) = WINDOWED_RECT.get() else { return };
        FULLSCREEN.store(false, SeqCst);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
    let _ = InvalidateRect(hwnd, None, true);
}

unsafe fn apply_control(hwnd: HWND, action: controls::Action) {
    if matches!(action, controls::Action::Fullscreen) {
        toggle_fullscreen(hwnd);
    } else {
        VIEW.with(|v| {
            if let Ok(mut view) = v.try_borrow_mut() {
                if let Some(view) = view.as_mut() { view.control_action(action); }
            }
        });
        match action {
            controls::Action::ZoomIn | controls::Action::ZoomOut => {
                let _ = InvalidateRect(hwnd, None, false);
            }
            _ => controls::invalidate_bar(hwnd, false),
        }
    }
}

unsafe fn open(hwnd: HWND) {
    if VISIBLE.load(SeqCst) { return; }
    let previous = GetForegroundWindow();
    let previous_focus = explorer::file_list_focus(previous);
    let Some(path) = explorer::selected_file() else { return };
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromWindow(previous, MONITOR_DEFAULTTONEAREST), &mut mi);
    let r = mi.rcWork;
    let bar = controls::bar_height(hwnd);
    let max = (((r.right - r.left) * 3 / 4).max(240), ((r.bottom - r.top) * 3 / 4 - bar).max(100));
    let Ok(mut view) = previews::open(hwnd, &path, max) else { return };
    let (vw, vh) = view.size();
    let w = vw.max(240).min((r.right - r.left).max(240));
    let content_h = vh.max(1).min((r.bottom - r.top - bar).max(1));
    let h = content_h + bar;
    let (x, y) = ((r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2);
    FULLSCREEN.store(false, SeqCst);
    WINDOWED_RECT.set(None);
    CONTROL_CAPTURE.set(false);
    POINTER_MODE.store(0, SeqCst);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
    view.layout(w, content_h);
    PREVIOUS.set(previous.0 as isize);
    PREVIOUS_FOCUS.set(previous_focus.map_or(0, |focus| focus.0 as isize));
    CONTROL_KIND.store(match view.control_model() {
        controls::Model::Media { .. } => 1,
        controls::Model::Image => 2,
        controls::Model::Pages { .. } => 3,
        controls::Model::Generic => 0,
    }, SeqCst);
    VIEW.with(|v| *v.borrow_mut() = Some(view));
    VISIBLE.store(true, SeqCst);
    // Una pulsación de Alt permite tomar el foco sin cambiar la activación del primer SetWindowPos.
    keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
    keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = InvalidateRect(hwnd, None, true);
}

unsafe fn close(hwnd: HWND) {
    if !VISIBLE.swap(false, SeqCst) { return; }
    POINTER_MODE.store(0, SeqCst);
    CONTROL_KIND.store(0, SeqCst);
    CONTROL_CAPTURE.set(false);
    if GetCapture() == hwnd { let _ = ReleaseCapture(); }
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
    let old = VIEW.with(|v| v.borrow_mut().take());
    drop(old); // libera memoria, reproductor y controles
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        TOGGLE if w.0 == 1 => open(hwnd),
        TOGGLE => close(hwnd),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let background = CreateSolidBrush(COLORREF(0x001E1E1E));
            let _ = FillRect(dc, &client, background);
            let _ = DeleteObject(background);
            VIEW.with(|v| if let Ok(view) = v.try_borrow() {
                if let Some(view) = view.as_ref() {
                    view.paint(dc);
                    controls::paint(dc, hwnd, client.right - client.left, client.bottom - client.top, view.control_model());
                    let border = CreateSolidBrush(COLORREF(0x003D3D3D));
                    let _ = FrameRect(dc, &client, border);
                    let _ = DeleteObject(border);
                }
            });
            let _ = EndPaint(hwnd, &ps);
        }
        WM_SIZE => {
            if VISIBLE.load(SeqCst) {
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let width = client.right - client.left;
                let height = (client.bottom - client.top - controls::bar_height(hwnd)).max(1);
                VIEW.with(|v| if let Ok(mut view) = v.try_borrow_mut() {
                    if let Some(view) = view.as_mut() { view.layout(width, height); }
                });
                let _ = InvalidateRect(hwnd, None, true);
            }
        }
        WM_LBUTTONDOWN => {
            let x = l.0 as i16 as i32;
            let y = (l.0 >> 16) as i16 as i32;
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let width = client.right - client.left;
            let height = client.bottom - client.top;
            let bar = controls::bar_height(hwnd);
            if y >= height - bar {
                CONTROL_CAPTURE.set(true);
                let _ = SetCapture(hwnd);
                let model = control_hit_model();
                if let Some(a) = controls::action_at(x, y, width, height, bar, model) {
                    apply_control(hwnd, a);
                }
            }
        }
        WM_MOUSEMOVE if CONTROL_CAPTURE.get() => {
            let x = l.0 as i16 as i32;
            let y = (l.0 >> 16) as i16 as i32;
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let width = client.right - client.left;
            let height = client.bottom - client.top;
            let bar = controls::bar_height(hwnd);
            let model = control_hit_model();
            if let Some(a @ (controls::Action::Seek(_) | controls::Action::SetVolume(_))) =
                controls::action_at(x, y, width, height, bar, model) {
                apply_control(hwnd, a);
            }
        }
        WM_LBUTTONUP if CONTROL_CAPTURE.get() => {
            CONTROL_CAPTURE.set(false);
            let _ = ReleaseCapture();
        }
        WM_CTLCOLORSTATIC => {
            let dc = HDC(w.0 as _);
            SetTextColor(dc, COLORREF(0x00DDDDDD));
            SetBkColor(dc, COLORREF(0x001E1E1E));
            SetDCBrushColor(dc, COLORREF(0x001E1E1E));
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_COMMAND | WM_HSCROLL | WM_TIMER | WM_SETFOCUS | WM_NOTIFY | WM_KEYDOWN | WM_MOUSEWHEEL => VIEW.with(|v| {
            if let Ok(mut v) = v.try_borrow_mut() {
                if let Some(v) = v.as_mut() { v.event(msg, w, l) }
            }
        }),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    LRESULT(0)
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: 8, dwICC: ICC_BAR_CLASSES | ICC_LISTVIEW_CLASSES });
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc), hInstance: instance, lpszClassName: w!("FastLook"),
            hbrBackground: CreateSolidBrush(COLORREF(0x001E1E1E)), hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, class.lpszClassName, w!(""),
            WS_POPUP | WS_CLIPCHILDREN, 0, 0, 0, 0, None, None, instance, None)?;
        WINDOW.store(hwnd.0 as isize, SeqCst);
        // Esquinas redondeadas y sin animación: aparece al instante.
        let (round, off) = (2u32, BOOL(1));
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as _, 4);
        // Los hooks tienen su propio hilo para que la carga y el renderizado no retrasen el atajo.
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
