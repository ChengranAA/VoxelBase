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
    use core_graphics::{
        base::{kCGBitmapByteOrder32Big, kCGImageAlphaNoneSkipLast},
        color_space::CGColorSpace,
        context::CGContext,
        geometry::{CGPoint, CGRect, CGSize},
        window::{
            create_image, kCGWindowImageBoundsIgnoreFraming, kCGWindowImageNominalResolution,
            kCGWindowListOptionIncludingWindow,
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
        kCGWindowImageBoundsIgnoreFraming | kCGWindowImageNominalResolution,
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
        &CGColorSpace::create_device_rgb(),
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
