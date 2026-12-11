//! macOS capture for the self-test.
//!
//! Capturing window contents needs the Screen Recording permission, which
//! macOS grants per app after a prompt. The self-test must never cause that
//! prompt, so it first asks `CGPreflightScreenCaptureAccess`, which only
//! reports the current state and never prompts. Only when access is already
//! granted (or `--self-test-capture` asks for an attempt anyway) does it
//! capture this app's own window with `CGWindowListCreateImage`. Otherwise
//! the test is "unavailable" and the layout is assumed from platform facts.
//!
//! `CGWindowListCreateImage` is deprecated in favour of ScreenCaptureKit,
//! which needs the same permission and an asynchronous session; for one
//! still frame of our own window the older call is enough while it exists.
//! No `unsafe` is needed: the objc2 crates wrap these calls safely.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSWindow};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
#[allow(deprecated)]
use objc2_core_graphics::CGWindowListCreateImage;
use objc2_core_graphics::{
    CGDataProvider, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
    CGPreflightScreenCaptureAccess, CGWindowImageOption, CGWindowListOption,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{Capture, CaptureError, CapturePolicy, PixelLayout, to_rgba};

/// The `NSWindow` whose content view is the view Tauri hands out as the
/// window's raw handle.
fn ns_window(window: &tauri::Window<tauri::Wry>) -> Result<Retained<NSWindow>, CaptureError> {
    let handle = window
        .window_handle()
        .map_err(|e| CaptureError::Failed(format!("no window handle: {e}")))?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return Err(CaptureError::Unavailable("not an AppKit window".to_owned()));
    };
    let view = appkit.ns_view.as_ptr();
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| CaptureError::Failed("capture must run on the main thread".to_owned()))?;
    NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .find(|w| {
            w.contentView()
                .is_some_and(|v| Retained::as_ptr(&v).cast::<std::ffi::c_void>() == view.cast())
        })
        .ok_or_else(|| CaptureError::Failed("the window's NSWindow was not found".to_owned()))
}

/// Never prompts: only reads whether access was granted before.
pub fn precheck(policy: CapturePolicy) -> Result<(), String> {
    if CGPreflightScreenCaptureAccess() || policy.allow_prompt {
        Ok(())
    } else {
        Err(
            "screen recording is not permitted for this app, and asking would show a prompt"
                .to_owned(),
        )
    }
}

/// Captures the whole window (title bar included, shadow excluded) at its
/// backing resolution.
pub fn capture(
    window: &tauri::Window<tauri::Wry>,
    policy: CapturePolicy,
) -> Result<Capture, CaptureError> {
    precheck(policy).map_err(CaptureError::Unavailable)?;
    let number = ns_window(window)?.windowNumber();
    let id = u32::try_from(number)
        .map_err(|_| CaptureError::Failed(format!("bad window number {number}")))?;
    // CGRectNull: the bounds of the listed window.
    let null = CGRect::new(
        CGPoint::new(f64::INFINITY, f64::INFINITY),
        CGSize::new(0.0, 0.0),
    );
    #[allow(deprecated)]
    let image = CGWindowListCreateImage(
        null,
        CGWindowListOption::OptionIncludingWindow,
        id,
        CGWindowImageOption::BoundsIgnoreFraming | CGWindowImageOption::BestResolution,
    )
    .ok_or_else(|| CaptureError::Failed("CGWindowListCreateImage returned nothing".to_owned()))?;
    let image = Some(&*image);
    let (width, height) = (CGImage::width(image), CGImage::height(image));
    if CGImage::bits_per_pixel(image) != 32 {
        return Err(CaptureError::Failed(format!(
            "unexpected {} bits per pixel",
            CGImage::bits_per_pixel(image)
        )));
    }
    // kCGImageByteOrderMask (0x7000): the byte-order bits of the info. The
    // named constant is deprecated in the bindings, the value is not.
    let order = CGImage::bitmap_info(image).0 & 0x7000;
    let little = order == CGImageByteOrderInfo::Order32Little.0;
    let alpha = CGImage::alpha_info(image);
    let alpha_first = alpha == CGImageAlphaInfo::PremultipliedFirst
        || alpha == CGImageAlphaInfo::First
        || alpha == CGImageAlphaInfo::NoneSkipFirst;
    let layout = match (little, alpha_first) {
        (true, true) => PixelLayout::Bgra,
        (true, false) => PixelLayout::Abgr,
        (false, true) => PixelLayout::Argb,
        (false, false) => PixelLayout::Rgba,
    };
    let bytes = CGImage::data_provider(image)
        .and_then(|p| CGDataProvider::data(Some(&p)))
        .ok_or_else(|| CaptureError::Failed("the image has no data".to_owned()))?
        .to_vec();
    let (w, h) = (
        u32::try_from(width).unwrap_or(0),
        u32::try_from(height).unwrap_or(0),
    );
    to_rgba(&bytes, w, h, CGImage::bytes_per_row(image), layout)
        .ok_or_else(|| CaptureError::Failed("the image data is too short".to_owned()))
}
