//! Windows capture for the self-test: `PrintWindow` with
//! `PW_CLIENTONLY | PW_RENDERFULLCONTENT` copies the window's client area as
//! the desktop window manager composed it (DirectComposition and DirectX
//! content included), into a 32-bit top-down DIB. It needs no permission,
//! shows no prompt and works while the window is partly covered.
//!
//! This is the only module of the crate that calls Win32 directly, so the
//! `unsafe` it needs is allowed here and nowhere else.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::mem::size_of;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP, HDC, HGDIOBJ, ReleaseDC,
    SelectObject,
};
use windows_sys::Win32::Storage::Xps::{PW_CLIENTONLY, PrintWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, PW_RENDERFULLCONTENT};

use super::{Capture, CaptureError};

fn hwnd(window: &tauri::Window<tauri::Wry>) -> Result<HWND, CaptureError> {
    let handle = window
        .window_handle()
        .map_err(|e| CaptureError::Failed(format!("no window handle: {e}")))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Ok(h.hwnd.get() as HWND),
        other => Err(CaptureError::Unavailable(format!(
            "not a Win32 window: {other:?}"
        ))),
    }
}

/// Releases the GDI objects of one capture in reverse order, whatever path
/// the capture leaves by.
struct Gdi {
    hwnd: HWND,
    screen: HDC,
    memory: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Drop for Gdi {
    fn drop(&mut self) {
        // SAFETY: each handle was created by this capture on this thread and
        // is released exactly once; null handles are skipped.
        unsafe {
            if !self.memory.is_null() {
                if !self.previous.is_null() {
                    SelectObject(self.memory, self.previous);
                }
                DeleteDC(self.memory);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap as HGDIOBJ);
            }
            if !self.screen.is_null() {
                ReleaseDC(self.hwnd, self.screen);
            }
        }
    }
}

/// Captures the client area of `window`. Call on the main thread.
pub fn capture(window: &tauri::Window<tauri::Wry>) -> Result<Capture, CaptureError> {
    let hwnd = hwnd(window)?;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `hwnd` is this process's live window; `rect` is a valid
    // out-pointer for the call.
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return Err(CaptureError::Failed("GetClientRect failed".to_owned()));
    }
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return Err(CaptureError::Failed(format!(
            "client area is {width}x{height}"
        )));
    }

    let mut gdi = Gdi {
        hwnd,
        screen: std::ptr::null_mut(),
        memory: std::ptr::null_mut(),
        bitmap: std::ptr::null_mut(),
        previous: std::ptr::null_mut(),
    };
    // SAFETY: plain GDI calls on handles owned by `gdi`, checked for null
    // before use and released by its `Drop`.
    unsafe {
        gdi.screen = GetDC(hwnd);
        if gdi.screen.is_null() {
            return Err(CaptureError::Failed("GetDC failed".to_owned()));
        }
        gdi.memory = CreateCompatibleDC(gdi.screen);
        gdi.bitmap = CreateCompatibleBitmap(gdi.screen, width, height);
        if gdi.memory.is_null() || gdi.bitmap.is_null() {
            return Err(CaptureError::Failed("could not create a bitmap".to_owned()));
        }
        gdi.previous = SelectObject(gdi.memory, gdi.bitmap as HGDIOBJ);
        if PrintWindow(hwnd, gdi.memory, PW_CLIENTONLY | PW_RENDERFULLCONTENT) == 0 {
            return Err(CaptureError::Failed("PrintWindow failed".to_owned()));
        }
    }

    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        // Negative: rows top first.
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    let mut info = BITMAPINFO {
        bmiHeader: header,
        bmiColors: [Default::default()],
    };
    let (w, h) = (width as u32, height as u32);
    let mut bgra = vec![0u8; w as usize * h as usize * 4];
    // SAFETY: the bitmap is no longer selected into a DC that is drawing;
    // `bgra` holds exactly `height` rows of `width` 32-bit pixels, which is
    // what `info` describes.
    let lines = unsafe {
        SelectObject(gdi.memory, gdi.previous);
        gdi.previous = std::ptr::null_mut();
        GetDIBits(
            gdi.memory,
            gdi.bitmap,
            0,
            h,
            bgra.as_mut_ptr().cast::<c_void>(),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    drop(gdi);
    if lines != height {
        return Err(CaptureError::Failed(format!(
            "GetDIBits copied {lines} of {height} rows"
        )));
    }
    // BGRA to RGBA; the alpha byte from GDI is undefined, so set it opaque.
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        px[3] = 255;
    }
    Ok(Capture {
        width: w,
        height: h,
        rgba: bgra,
    })
}

/// Gives the window itself keyboard focus, taking it from a child webview,
/// so keys reach the map after a click on it in docked layout. Clicking the
/// parent window's client area does not move focus on Windows by itself.
pub fn focus_window(window: &tauri::Window<tauri::Wry>) {
    if let Ok(hwnd) = hwnd(window) {
        // SAFETY: `hwnd` is this thread's live window.
        unsafe {
            SetFocus(hwnd);
        }
    }
}
