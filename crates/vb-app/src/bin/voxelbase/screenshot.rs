//! Capture only this process's GPUI window, using the platform compositor.

use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::Command;

#[cfg(target_os = "macos")]
pub(super) fn window_id(window: &gpui::Window) -> Result<u32, String> {
    use objc2::{msg_send, runtime::AnyObject};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).map_err(|e| e.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("expected an AppKit window".into());
    };
    // The raw handle guarantees the NSView is alive during this call.
    let view = handle.ns_view.cast::<AnyObject>();
    let native: Option<&AnyObject> = unsafe { msg_send![view.as_ref(), window] };
    let native = native.ok_or("the screenshot view is not attached to a window")?;
    let number: isize = unsafe { msg_send![native, windowNumber] };
    u32::try_from(number)
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| "the screenshot window has no compositor ID".into())
}

#[cfg(target_os = "linux")]
pub(super) fn window_id(_: &gpui::Window) -> Result<u32, String> {
    super::chrome::x11_find_ours(false)
        .ok_or_else(|| "the screenshot needs a mapped X11 window".into())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn window_id(_: &gpui::Window) -> Result<u32, String> {
    Err("start-screen screenshots are supported on macOS and X11".into())
}

#[cfg(target_os = "macos")]
pub(super) fn capture(id: u32, path: &Path) -> Result<(), String> {
    capture_at(id, path, false)
}

/// The window as the compositor holds it: in logical pixels, or (`device`)
/// in the display's own pixels, for comparing pixel for pixel.
#[cfg(target_os = "macos")]
pub(super) fn capture_at(id: u32, path: &Path, device: bool) -> Result<(), String> {
    use core_graphics::{
        base::{kCGBitmapByteOrder32Big, kCGImageAlphaNoneSkipLast},
        color_space::CGColorSpace,
        context::CGContext,
        geometry::{CGPoint, CGRect, CGSize},
        window::{
            create_image, kCGWindowImageBestResolution, kCGWindowImageBoundsIgnoreFraming,
            kCGWindowImageNominalResolution, kCGWindowListOptionIncludingWindow,
        },
    };
    unsafe extern "C" {
        static CGRectNull: CGRect;
    }
    // Capture our own window from this process, without asking a separate
    // capture utility to read another application's pixels.
    let image = create_image(
        unsafe { CGRectNull },
        kCGWindowListOptionIncludingWindow,
        id,
        kCGWindowImageBoundsIgnoreFraming
            | if device { kCGWindowImageBestResolution } else { kCGWindowImageNominalResolution },
    )
    .ok_or("could not capture the VoxelBase start window")?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        return Err("the start window screenshot was empty".into());
    }
    let mut context = CGContext::create_bitmap_context(
        None,
        w,
        h,
        8,
        w * 4,
        // In sRGB, as the app paints: the pixels come back as painted.
        &CGColorSpace::create_with_name(unsafe { core_graphics::color_space::kCGColorSpaceSRGB })
            .unwrap_or_else(CGColorSpace::create_device_rgb),
        kCGImageAlphaNoneSkipLast | kCGBitmapByteOrder32Big,
    );
    context.draw_image(
        CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(w as f64, h as f64)),
        &image,
    );
    let mut rgba = context.data().to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    vb_render::Image {
        width: w as u32,
        height: h as u32,
        rgba,
    }
    .save_png(path)
    .map_err(|e| e.to_string())
}

/// X11 windows are captured in device pixels either way.
#[cfg(not(target_os = "macos"))]
pub(super) fn capture_at(id: u32, path: &Path, _device: bool) -> Result<(), String> {
    capture(id, path)
}

#[cfg(target_os = "linux")]
pub(super) fn capture(id: u32, path: &Path) -> Result<(), String> {
    let result = Command::new("import")
        .args(["-window", &format!("0x{id:x}")])
        .arg(format!("png:{}", path.display()))
        .output()
        .map_err(|e| format!("could not run ImageMagick import: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "could not capture the start window: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn capture(_: u32, _: &Path) -> Result<(), String> {
    Err("start-screen screenshots are supported on macOS and X11".into())
}

/// A background window kept uncovered yet out of sight: on top,
/// click-through, in sRGB, and moved off the screen's right edge but for
/// one column of pixels. macOS stops drawing a window once it is wholly covered or off
/// screen, and its shots would show an old frame.
#[cfg(target_os = "macos")]
pub(super) fn unseen(native: usize) {
    use objc2::encode::{Encode, Encoding};
    use objc2::{msg_send, runtime::AnyObject};
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Point,
    }
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[Point::ENCODING, Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING])],
        );
    }
    // The NSWindow lives as long as the gpui window the caller just reached.
    let native = unsafe { &*(native as *const AnyObject) };
    let screen: Option<&AnyObject> = unsafe { msg_send![native, screen] };
    let Some(screen) = screen else {
        return;
    };
    let frame: Rect = unsafe { msg_send![screen, frame] };
    let edge = Point {
        x: frame.origin.x + frame.size.x - 1.0,
        y: frame.origin.y,
    };
    unsafe {
        // Kept in sRGB, as the app paints, so shots read back the very
        // pixels painted (not rounded through the display's colour space).
        if let Some(class) = objc2::runtime::AnyClass::get(c"NSColorSpace") {
            let srgb: *mut AnyObject = msg_send![class, sRGBColorSpace];
            if !srgb.is_null() {
                let _: () = msg_send![native, setColorSpace: srgb];
            }
        }
        let _: () = msg_send![native, setIgnoresMouseEvents: true];
        // NSFloatingWindowLevel.
        let _: () = msg_send![native, setLevel: 3isize];
        let _: () = msg_send![native, setFrameOrigin: edge];
        let _: () = msg_send![native, orderFrontRegardless];
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn unseen(_: usize) {}

/// The window's NSWindow, for `unseen`: moved outside any update of the
/// app, since gpui answers the move.
#[cfg(target_os = "macos")]
pub(super) fn native(window: &gpui::Window) -> Option<usize> {
    use objc2::{msg_send, runtime::AnyObject};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    let view = handle.ns_view.cast::<AnyObject>();
    let native: Option<&AnyObject> = unsafe { msg_send![view.as_ref(), window] };
    native.map(|n| n as *const AnyObject as usize)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn native(_: &gpui::Window) -> Option<usize> {
    None
}
