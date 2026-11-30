//! Native window frame in the app's colours: the system title bar and
//! buttons stay (moving, snapping, full screen work as everywhere), only
//! their colours follow the ink UI.
//!
//! * Windows 11: dark caption, caption #040404, text #F4F4F4, border
//!   #2A2A2A through DWM.
//! * Linux / X11: `_GTK_THEME_VARIANT = dark`, which window managers that
//!   follow GTK themes use for the decoration; others keep their default.
//! * macOS: a transparent title bar over the ink window (see `main`), with
//!   the system traffic lights.

use gpui::Window;
#[cfg(not(target_os = "linux"))]
use raw_window_handle::HasWindowHandle;
#[cfg(windows)]
use raw_window_handle::RawWindowHandle;

/// Apply the colours to `window`'s native frame (best effort).
pub(crate) fn apply(window: &Window) {
    // gpui 0.2's X11 window does not implement raw-window-handle (it
    // panics), so on Linux the window is found over our own connection.
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        if let Some(w) = x11_find_ours(true)
            && let Err(e) = x11_dark(w)
        {
            log::warn!("window colours: {e}");
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // gpui's own `window_handle` is something else: ask raw-window-handle.
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        #[allow(clippy::single_match)]
        match handle.as_raw() {
            #[cfg(windows)]
            RawWindowHandle::Win32(h) => windows(h.hwnd.get()),
            _ => {}
        }
    }
}

/// Our top-level X11 windows: by `_NET_WM_PID`, else by title.
#[cfg(target_os = "linux")]
pub(super) fn x11_find_ours(allow_title_fallback: bool) -> Option<u32> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen].root;
    let pid_atom = conn
        .intern_atom(false, b"_NET_WM_PID")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let tree = conn.query_tree(root).ok()?.reply().ok()?;
    let me = std::process::id();
    let mut by_title = None;
    for w in tree.children.into_iter().rev() {
        if let Ok(r) = conn
            .get_property(false, w, pid_atom, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            && r.value32().and_then(|mut v| v.next()) == Some(me)
        {
            return Some(w);
        }
        if allow_title_fallback
            && by_title.is_none()
            && let Ok(r) = conn
                .get_property(false, w, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 64)
                .ok()?
                .reply()
            && r.value.starts_with(b"VoxelBase")
        {
            by_title = Some(w);
        }
    }
    by_title
}

#[cfg(target_os = "linux")]
fn x11_dark(window: u32) -> Result<(), Box<dyn std::error::Error>> {
    // Window managers that follow GTK themes draw a dark decoration.
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, PropMode};
    use x11rb::wrapper::ConnectionExt as _;
    let (conn, _) = x11rb::connect(None)?;
    let atom = |name: &[u8]| -> Result<u32, Box<dyn std::error::Error>> {
        Ok(conn.intern_atom(false, name)?.reply()?.atom)
    };
    let variant = atom(b"_GTK_THEME_VARIANT")?;
    let utf8 = atom(b"UTF8_STRING")?;
    // Wait for the server (dropping the connection first can lose it).
    conn.change_property8(PropMode::REPLACE, window, variant, utf8, b"dark")?
        .check()?;
    conn.flush()?;
    Ok(())
}

#[cfg(windows)]
fn windows(hwnd: isize) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    // DWMWINDOWATTRIBUTE values (Windows 11).
    const USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const BORDER_COLOR: u32 = 34;
    const CAPTION_COLOR: u32 = 35;
    const TEXT_COLOR: u32 = 36;
    // COLORREF is 0x00BBGGRR.
    let set = |attr: u32, value: u32| unsafe {
        DwmSetWindowAttribute(hwnd as _, attr, &value as *const u32 as *const _, 4);
    };
    set(USE_IMMERSIVE_DARK_MODE, 1);
    set(CAPTION_COLOR, 0x0004_0404);
    set(TEXT_COLOR, 0x00F4_F4F4);
    set(BORDER_COLOR, 0x002A_2A2A);
}
