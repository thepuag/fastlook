#![windows_subsystem = "windows"]
mod explorer;
mod previews;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use windows::core::{w, Result};
use windows::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, System::{Com::*, LibraryLoader::GetModuleHandleW},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

const TOGGLE: u32 = WM_APP; // wparam: 1 abrir, 0 cerrar
static VISIBLE: AtomicBool = AtomicBool::new(false);
static HELD: AtomicBool = AtomicBool::new(false);
static WINDOW: AtomicIsize = AtomicIsize::new(0);
thread_local! {
    static VIEW: RefCell<Option<Box<dyn previews::View>>> = RefCell::new(None);
    static PREVIOUS: Cell<isize> = Cell::new(0);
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

unsafe fn open(hwnd: HWND) {
    if VISIBLE.load(SeqCst) { return; }
    let previous = GetForegroundWindow();
    let Some(path) = explorer::selected_file() else { return };
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(MonitorFromWindow(previous, MONITOR_DEFAULTTONEAREST), &mut mi);
    let r = mi.rcWork;
    let max = ((r.right - r.left) * 3 / 4, (r.bottom - r.top) * 3 / 4);
    let Ok(mut view) = previews::open(hwnd, &path, max) else { return };
    let (w, h) = view.size();
    let (x, y) = ((r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2);
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
    view.layout(w, h);
    PREVIOUS.set(previous.0 as isize);
    VIEW.with(|v| *v.borrow_mut() = Some(view));
    VISIBLE.store(true, SeqCst);
    // una pulsación de Alt permite tomar el foco
    keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
    keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = InvalidateRect(hwnd, None, true);
}

unsafe fn close(hwnd: HWND) {
    if !VISIBLE.swap(false, SeqCst) { return; }
    if GetForegroundWindow() == hwnd { let _ = SetForegroundWindow(HWND(PREVIOUS.get() as _)); }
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
            VIEW.with(|v| if let Ok(v) = v.try_borrow() { if let Some(v) = v.as_ref() { v.paint(dc) } });
            let _ = EndPaint(hwnd, &ps);
        }
        WM_CTLCOLORSTATIC => {
            let dc = HDC(w.0 as _);
            SetTextColor(dc, COLORREF(0x00DDDDDD));
            SetBkColor(dc, COLORREF(0x001E1E1E));
            SetDCBrushColor(dc, COLORREF(0x001E1E1E));
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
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
        // esquinas redondeadas y sin animación: aparece al instante
        let (round, off) = (2u32, BOOL(1));
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as _, 4);
        // el teclado va en su propio hilo para que nunca espere a una carga
        std::thread::spawn(|| {
            let _ = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), HINSTANCE::default(), 0);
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
