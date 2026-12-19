//! Native color picker: the Windows common color dialog (ChooseColorW).
//!
//! The dialog is modal on the calling thread, so callers run it on a thread
//! of its own while the LSP loop keeps serving requests.

/// Test hook: `ZED_COLOR_LSP_FAKE_PICK=r,g,b` answers without showing a dialog.
fn fake_pick() -> Option<(u8, u8, u8)> {
    let v = std::env::var("ZED_COLOR_LSP_FAKE_PICK").ok()?;
    let mut it = v.split(',').map(|s| s.trim().parse::<u8>().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

/// Show the picker preselected to `initial`; `None` if cancelled (or on a
/// platform without a picker).
#[cfg(windows)]
pub fn pick(initial: (u8, u8, u8), title: &str) -> Option<(u8, u8, u8)> {
    if let Some(rgb) = fake_pick() {
        return Some(rgb);
    }
    use std::mem::{size_of, zeroed};
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        ChooseColorW, CC_ANYCOLOR, CC_ENABLEHOOK, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, SetForegroundWindow, SetProcessDPIAware, SetWindowPos,
        SetWindowTextW, HWND_TOPMOST, SWP_NOSIZE, WM_INITDIALOG,
    };

    // The dialog's 16 "custom colors" slots, kept while the server runs.
    static CUSTOM: Mutex<[u32; 16]> = Mutex::new([0x00FF_FFFF; 16]);

    /// Sets the title, places the dialog next to the mouse (where the user
    /// just clicked the code action) and brings it to the front: the server
    /// is a background process, so without this it could open behind Zed.
    unsafe extern "system" fn hook(hwnd: HWND, msg: u32, _w: WPARAM, l: LPARAM) -> usize {
        if msg == WM_INITDIALOG {
            let cc = &*(l as *const CHOOSECOLORW);
            if cc.lCustData != 0 {
                SetWindowTextW(hwnd, cc.lCustData as *const u16);
            }
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let mut r: RECT = zeroed();
            GetWindowRect(hwnd, &mut r);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let (mut x, mut y) = (pt.x + 16, pt.y + 16);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                let wa = mi.rcWork;
                x = x.min(wa.right - w).max(wa.left);
                y = y.min(wa.bottom - h).max(wa.top);
            }
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE);
            SetForegroundWindow(hwnd);
        }
        0
    }

    let colorref = |(r, g, b): (u8, u8, u8)| r as u32 | (g as u32) << 8 | (b as u32) << 16;
    let title_w: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut custom = *CUSTOM.lock().unwrap();
    unsafe {
        SetProcessDPIAware();
        let mut cc: CHOOSECOLORW = zeroed();
        cc.lStructSize = size_of::<CHOOSECOLORW>() as u32;
        cc.rgbResult = colorref(initial);
        cc.lpCustColors = custom.as_mut_ptr();
        cc.Flags = CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR | CC_ENABLEHOOK;
        cc.lCustData = title_w.as_ptr() as isize;
        cc.lpfnHook = Some(hook);
        let ok = ChooseColorW(&mut cc) != 0;
        *CUSTOM.lock().unwrap() = custom;
        let v = cc.rgbResult;
        ok.then(|| ((v & 0xFF) as u8, (v >> 8 & 0xFF) as u8, (v >> 16 & 0xFF) as u8))
    }
}

#[cfg(not(windows))]
pub fn pick(_initial: (u8, u8, u8), _title: &str) -> Option<(u8, u8, u8)> {
    None
}

/// Whether `pick` can show anything on this platform.
pub const AVAILABLE: bool = cfg!(windows);
