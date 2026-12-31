use std::path::PathBuf;
use windows::core::{w, Interface, Result, PCWSTR, VARIANT};
use windows::Win32::{Foundation::HWND, System::Com::*, UI::Shell::*, UI::WindowsAndMessaging::*};

fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n as usize])
}

/// Solo capturamos Espacio en la lista de archivos (no al renombrar ni buscar)
pub fn file_list_focus(fg: HWND) -> Option<HWND> {
    if !matches!(class(fg).as_str(), "CabinetWClass" | "Progman" | "WorkerW") { return None; }
    let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let ok = unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(fg, None), &mut info).is_ok() };
    if ok && matches!(class(info.hwndFocus).as_str(), "DirectUIHWND" | "SysListView32") {
        Some(info.hwndFocus)
    } else {
        None
    }
}

pub fn file_list_focused(fg: HWND) -> bool {
    file_list_focus(fg).is_some()
}

pub fn selected_file() -> Option<PathBuf> {
    unsafe { query().ok().flatten() }
}

unsafe fn query() -> Result<Option<PathBuf>> {
    let fg = GetForegroundWindow();
    let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    if class(fg) != "CabinetWClass" { // escritorio
        let mut h = 0;
        let item = shell.FindWindowSW(&VARIANT::from(0i32), &VARIANT::default(), SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?;
        return selection(&browser_of(&item)?);
    }
    // pestaña activa del Explorador de Windows 11
    let tab = FindWindowExW(fg, HWND::default(), w!("ShellTabWindowClass"), PCWSTR::null())?;
    for i in 0..shell.Count()? {
        let Ok(item) = shell.Item(&VARIANT::from(i)) else { continue };
        let Ok(browser) = browser_of(&item) else { continue };
        if browser.GetWindow()? == tab { return selection(&browser); }
    }
    Ok(None)
}

unsafe fn browser_of(d: &IDispatch) -> Result<IShellBrowser> {
    d.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)
}

unsafe fn selection(b: &IShellBrowser) -> Result<Option<PathBuf>> {
    let view: IFolderView2 = b.QueryActiveShellView()?.cast()?;
    let name = view.GetSelection(false)?.GetItemAt(0)?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = name.to_string().ok().map(PathBuf::from);
    CoTaskMemFree(Some(name.0 as _));
    Ok(path)
}
