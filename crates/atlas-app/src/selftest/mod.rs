//! The compositing self-test (SDD 18.8): does the transparent web layer
//! really draw over the native map in this window?
//!
//! The wgpu surface cannot see the webview, so reading it back proves
//! nothing. Instead, while the test runs, the renderer clears the map to a
//! known colour [`MAP_COLOUR`] and the page shows one opaque patch of
//! [`PATCH_COLOUR`] in the middle of an otherwise transparent page. The
//! window's on-screen pixels are then captured through the operating system
//! and two points are read:
//!
//! - under the patch: [`PATCH_COLOUR`] when the web layer is on top;
//! - beside the patch: [`MAP_COLOUR`] when the page is really transparent.
//!
//! Classification is pure and unit-tested with synthetic captures. The
//! captures themselves are per system (`capture_*` modules).

use crate::layout::SelfTestOutcome;

#[cfg(target_os = "macos")]
mod platform_macos;
#[cfg(target_os = "windows")]
mod platform_windows;

/// The map's colour during the test, sRGB. A mid green: far from white,
/// black, the patch colour and the Night ground.
pub const MAP_COLOUR: [u8; 3] = [0x20, 0xC0, 0x60];
/// The patch colour, sRGB: magenta. Also hard-coded in `ui/src/styles.css`
/// (`.selftest-patch`); `tests/config.rs` checks they agree.
pub const PATCH_COLOUR: [u8; 3] = [0xFF, 0x00, 0xFF];
/// Side of the square patch, in CSS pixels. Also in `ui/src/styles.css`.
pub const PATCH_CSS_PX: f64 = 64.0;
/// Where the "beside" probe sits: this fraction of the content width to the
/// right of the centre (in the map, clear of the patch at any scale).
pub const BESIDE_OFFSET: f64 = 0.25;
/// Side of the square block of pixels whose per-channel median is one
/// sample, so a stray pixel or antialiased edge cannot decide the result.
pub const SAMPLE_SIDE: u32 = 5;
/// A sample within this RGB distance of a reference colour is called that
/// colour. Wide enough for display colour management (an sRGB colour
/// captured on a Display P3 screen moves by up to about 60), narrow enough
/// that the references stay apart (the closest pair, map and black, is
/// ~217 apart, so no sample can be within this distance of both).
pub const MATCH_DISTANCE: f64 = 90.0;

/// A captured image: tightly packed RGBA8 rows, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Capture {
    /// A capture filled with one colour.
    #[must_use]
    pub fn solid(width: u32, height: u32, rgb: [u8; 3]) -> Self {
        let px = [rgb[0], rgb[1], rgb[2], 255];
        Self {
            width,
            height,
            rgba: px.repeat(width as usize * height as usize),
        }
    }

    /// Fills a rectangle (clamped to the image) with one colour.
    pub fn fill(&mut self, x: u32, y: u32, w: u32, h: u32, rgb: [u8; 3]) {
        for row in y..(y.saturating_add(h)).min(self.height) {
            for col in x..(x.saturating_add(w)).min(self.width) {
                let i = (row as usize * self.width as usize + col as usize) * 4;
                self.rgba[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
    }

    fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }

    /// The per-channel median of the [`SAMPLE_SIDE`] square centred on
    /// (`x`, `y`), clamped to the image. `None` when the image is empty or
    /// its buffer is too short.
    #[must_use]
    pub fn sample(&self, x: f64, y: f64) -> Option<[u8; 3]> {
        let needed = self.width as usize * self.height as usize * 4;
        if self.width == 0 || self.height == 0 || self.rgba.len() < needed {
            return None;
        }
        if !(x.is_finite() && y.is_finite()) {
            return None;
        }
        let clamp = |v: f64, max: u32| (v.floor().max(0.0) as u32).min(max - 1);
        let (cx, cy) = (clamp(x, self.width), clamp(y, self.height));
        let half = SAMPLE_SIDE / 2;
        let mut channels: [Vec<u8>; 3] = Default::default();
        for row in cy.saturating_sub(half)..=(cy + half).min(self.height - 1) {
            for col in cx.saturating_sub(half)..=(cx + half).min(self.width - 1) {
                let p = self.pixel(col, row);
                for (c, v) in channels.iter_mut().zip(p) {
                    c.push(v);
                }
            }
        }
        Some(channels.map(|mut c| {
            c.sort_unstable();
            c[c.len() / 2]
        }))
    }
}

/// Byte order of 32-bit pixels in a platform capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelLayout {
    Rgba,
    Bgra,
    Argb,
    Abgr,
}

/// Repacks 32-bit pixels with rows of `stride` bytes into a [`Capture`].
/// `None` when the buffer is too short for the size given.
#[must_use]
pub fn to_rgba(
    bytes: &[u8],
    width: u32,
    height: u32,
    stride: usize,
    layout: PixelLayout,
) -> Option<Capture> {
    let row = width as usize * 4;
    if stride < row {
        return None;
    }
    let needed = if height == 0 {
        0
    } else {
        stride * (height as usize - 1) + row
    };
    if bytes.len() < needed {
        return None;
    }
    let (r, g, b) = match layout {
        PixelLayout::Rgba => (0, 1, 2),
        PixelLayout::Bgra => (2, 1, 0),
        PixelLayout::Argb => (1, 2, 3),
        PixelLayout::Abgr => (3, 2, 1),
    };
    let mut rgba = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        for px in bytes[y * stride..y * stride + row].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[r], px[g], px[b], 255]);
        }
    }
    Some(Capture {
        width,
        height,
        rgba,
    })
}

/// Where the window's client area (what the renderer and webview draw)
/// lies inside a capture, in capture pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentArea {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl ContentArea {
    /// Locates a client area of `content` physical pixels in a capture of
    /// `capture` pixels. The capture may be the client area itself
    /// (Windows, `PW_CLIENTONLY`) or the whole window with the title bar on
    /// top (macOS), and may be at a different scale (a nominal-resolution
    /// capture). The width decides the scale; the title bar is whatever is
    /// left above. `None` when the sizes cannot match.
    #[must_use]
    pub fn locate(capture: (u32, u32), content: (u32, u32)) -> Option<Self> {
        let (cw, ch) = (f64::from(capture.0), f64::from(capture.1));
        let (w, h) = (f64::from(content.0), f64::from(content.1));
        if cw < 1.0 || ch < 1.0 || w < 1.0 || h < 1.0 {
            return None;
        }
        let scale = cw / w;
        let height = h * scale;
        // Allow one pixel of rounding either way.
        if height > ch + 1.0 {
            return None;
        }
        Some(Self {
            x: 0.0,
            y: (ch - height).max(0.0),
            width: cw,
            height: height.min(ch),
        })
    }

    /// The point under the middle of the patch.
    #[must_use]
    pub fn patch_point(&self) -> (f64, f64) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    /// The point in the map beside the patch.
    #[must_use]
    pub fn beside_point(&self) -> (f64, f64) {
        (
            self.x + self.width * (0.5 + BESIDE_OFFSET),
            self.y + self.height * 0.5,
        )
    }
}

/// What one sampled point looked like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Map,
    Patch,
    White,
    Black,
    Other([u8; 3]),
}

impl Seen {
    #[must_use]
    pub fn of(rgb: [u8; 3]) -> Self {
        let refs = [
            (Self::Map, MAP_COLOUR),
            (Self::Patch, PATCH_COLOUR),
            (Self::White, [255, 255, 255]),
            (Self::Black, [0, 0, 0]),
        ];
        let mut best = (Self::Other(rgb), f64::INFINITY);
        for (seen, reference) in refs {
            let d = distance(rgb, reference);
            if d < best.1 {
                best = (seen, d);
            }
        }
        if best.1 <= MATCH_DISTANCE {
            best.0
        } else {
            Self::Other(rgb)
        }
    }

    fn describe(self) -> String {
        match self {
            Self::Map => "the map colour".to_owned(),
            Self::Patch => "the patch colour".to_owned(),
            Self::White => "white".to_owned(),
            Self::Black => "black".to_owned(),
            Self::Other([r, g, b]) => format!("#{r:02X}{g:02X}{b:02X}"),
        }
    }
}

fn distance(a: [u8; 3], b: [u8; 3]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(&x, y)| (f64::from(x) - f64::from(y)).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// The reading of one capture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// Patch on top, map beside it: the overlay composites.
    Composites,
    /// The patch is on top but the map does not show beside it (white or
    /// another colour: an opaque page).
    WebviewOpaque { beside: Seen },
    /// The patch is on top and the map area reads black. Either the page is
    /// opaque black, or the capture did not include the GPU layer (not every
    /// capture API sees a flip-model swap chain or a Metal layer), so this
    /// proves nothing either way.
    MapCapturedBlack,
    /// The map shows where the patch should be: the web layer is under the
    /// map, or not drawn at all.
    WebviewUnderneath { beside: Seen },
    /// Nothing of either layer: the window has not painted yet. Worth
    /// another capture.
    Blank { seen: Seen },
    /// Something else; the detail says what.
    Unclear(String),
}

impl Reading {
    /// Whether a later capture might read differently (the window may not
    /// have painted yet). Map colour everywhere is what a capture shows
    /// before the webview's first frame, so it is retried too and only the
    /// last capture makes it a failure.
    #[must_use]
    pub const fn worth_retrying(&self) -> bool {
        matches!(
            self,
            Self::Blank { .. }
                | Self::Unclear(_)
                | Self::MapCapturedBlack
                | Self::WebviewUnderneath { beside: Seen::Map }
        )
    }

    /// The final outcome when this is the last reading.
    #[must_use]
    pub fn outcome(&self) -> SelfTestOutcome {
        match self {
            Self::Composites => SelfTestOutcome::Passed,
            Self::WebviewOpaque { beside } => SelfTestOutcome::Failed(format!(
                "the webview is opaque: {} beside the patch instead of the map",
                beside.describe()
            )),
            Self::MapCapturedBlack => SelfTestOutcome::Inconclusive(
                "the map area captured black: an opaque black page or a capture without \
                 the GPU layer"
                    .to_owned(),
            ),
            Self::WebviewUnderneath { beside } => SelfTestOutcome::Failed(format!(
                "the web layer is not on top: the map shows where the patch should be \
                 ({} beside it)",
                beside.describe()
            )),
            Self::Blank { seen } => SelfTestOutcome::Inconclusive(format!(
                "the capture stayed blank ({})",
                seen.describe()
            )),
            Self::Unclear(detail) => SelfTestOutcome::Inconclusive(detail.clone()),
        }
    }
}

/// Reads a capture of the window whose client area is `content` physical
/// pixels.
#[must_use]
pub fn classify(capture: &Capture, content: (u32, u32)) -> Reading {
    let Some(area) = ContentArea::locate((capture.width, capture.height), content) else {
        return Reading::Unclear(format!(
            "capture of {}x{} does not fit a client area of {}x{}",
            capture.width, capture.height, content.0, content.1
        ));
    };
    let (px, py) = area.patch_point();
    let (bx, by) = area.beside_point();
    let (Some(patch), Some(beside)) = (capture.sample(px, py), capture.sample(bx, by)) else {
        return Reading::Unclear("the capture holds no pixels".to_owned());
    };
    let (patch, beside) = (Seen::of(patch), Seen::of(beside));
    match (patch, beside) {
        (Seen::Patch, Seen::Map) => Reading::Composites,
        (Seen::Patch, Seen::Black) => Reading::MapCapturedBlack,
        (Seen::Patch, beside) => Reading::WebviewOpaque { beside },
        (Seen::Map, beside) => Reading::WebviewUnderneath { beside },
        (seen, other) if seen == other => Reading::Blank { seen },
        (patch, beside) => Reading::Unclear(format!(
            "{} under the patch and {} beside it",
            patch.describe(),
            beside.describe()
        )),
    }
}

/// When the test captures, measured from the moment the page reported that
/// it finished loading. The first capture waits a little so the page has
/// painted; later ones catch a slow first paint.
pub const CAPTURE_DELAYS_MS: [u64; 4] = [100, 250, 500, 1000];

/// Why no capture could be taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// This system has no capture method that works without a prompt; the
    /// detail says why. The test is then "unavailable".
    Unavailable(String),
    /// The capture call failed; worth trying again later.
    Failed(String),
}

/// How the capture is allowed to behave.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CapturePolicy {
    /// Attempt a capture even when the system says it may ask the user for
    /// permission (macOS screen recording). Off by default: the self-test
    /// must never trigger a prompt on its own.
    pub allow_prompt: bool,
}

/// Captures the window's on-screen pixels through the operating system.
#[cfg(target_os = "windows")]
pub fn capture_window(
    window: &tauri::Window<tauri::Wry>,
    _policy: CapturePolicy,
) -> Result<Capture, CaptureError> {
    platform_windows::capture(window)
}

/// Captures the window's on-screen pixels through the operating system.
#[cfg(target_os = "macos")]
pub fn capture_window(
    window: &tauri::Window<tauri::Wry>,
    policy: CapturePolicy,
) -> Result<Capture, CaptureError> {
    platform_macos::capture(window, policy)
}

/// Captures the window's on-screen pixels through the operating system.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn capture_window(
    _window: &tauri::Window<tauri::Wry>,
    policy: CapturePolicy,
) -> Result<Capture, CaptureError> {
    precheck(policy).map_err(CaptureError::Unavailable)?;
    Err(CaptureError::Unavailable("no capture method".to_owned()))
}

/// Whether a capture can be attempted at all without asking the user for
/// anything. `Err` says why not; the self-test is then skipped (no test
/// colours are shown) and the layout is assumed from platform facts.
pub fn precheck(policy: CapturePolicy) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let _ = policy;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        platform_macos::precheck(policy)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = policy;
        Err(format!(
            "no window capture method on {} (X11 would need XGetImage, Wayland a portal that prompts)",
            std::env::consts::OS
        ))
    }
}

/// Gives the window itself keyboard focus after a click on the docked map,
/// where the platform does not do it on its own (Windows: a click on the
/// parent window's client area leaves focus in a child webview).
pub fn focus_window(window: &tauri::Window<tauri::Wry>) {
    #[cfg(target_os = "windows")]
    platform_windows::focus_window(window);
    // macOS moves the first responder to the clicked view itself; Linux is
    // out of scope (#11).
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

/// Name of the capture method on this system, for the log and the reports.
#[must_use]
pub const fn capture_method() -> &'static str {
    if cfg!(target_os = "windows") {
        "PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)"
    } else if cfg!(target_os = "macos") {
        "CGWindowListCreateImage(own window), only after CGPreflightScreenCaptureAccess"
    } else {
        "none"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 400;
    const H: u32 = 300;
    const WHITE: [u8; 3] = [255, 255, 255];

    /// A capture of a `W` by `H` client area with the map in `map` and the
    /// patch (if any) drawn in `patch` on top.
    fn synthetic(map: [u8; 3], patch: Option<[u8; 3]>) -> Capture {
        let mut c = Capture::solid(W, H, map);
        if let Some(p) = patch {
            c.fill(W / 2 - 32, H / 2 - 32, 64, 64, p);
        }
        c
    }

    #[test]
    fn correct_overlay_composites() {
        let c = synthetic(MAP_COLOUR, Some(PATCH_COLOUR));
        assert_eq!(classify(&c, (W, H)), Reading::Composites);
        assert_eq!(classify(&c, (W, H)).outcome(), SelfTestOutcome::Passed);
    }

    #[test]
    fn opaque_webview_fails() {
        // White page (the usual opaque WebView2 / WKWebView background).
        let c = synthetic(WHITE, Some(PATCH_COLOUR));
        let r = classify(&c, (W, H));
        assert_eq!(
            r,
            Reading::WebviewOpaque {
                beside: Seen::White
            }
        );
        let SelfTestOutcome::Failed(detail) = r.outcome() else {
            panic!("{r:?}")
        };
        assert!(
            detail.contains("opaque") && detail.contains("white"),
            "{detail}"
        );
        assert!(!r.worth_retrying());

        // A mid grey page counts as opaque too.
        let c = synthetic([0x80, 0x80, 0x80], Some(PATCH_COLOUR));
        assert!(matches!(
            classify(&c, (W, H)),
            Reading::WebviewOpaque {
                beside: Seen::Other(_)
            }
        ));
    }

    #[test]
    fn webview_underneath_fails() {
        // The map covers everything: no patch visible.
        let c = synthetic(MAP_COLOUR, None);
        let r = classify(&c, (W, H));
        assert_eq!(r, Reading::WebviewUnderneath { beside: Seen::Map });
        let SelfTestOutcome::Failed(detail) = r.outcome() else {
            panic!("{r:?}")
        };
        assert!(detail.contains("not on top"), "{detail}");
        // Map everywhere is also what a capture shows before the webview's
        // first frame: retried, and a failure only on the last capture.
        assert!(r.worth_retrying());
    }

    #[test]
    fn black_map_area_is_inconclusive() {
        // Black beside the patch: an opaque black page, or a capture that
        // misses the GPU layer. The dark panel colour reads as black too.
        for map in [[0, 0, 0], [0x0F, 0x17, 0x2B]] {
            let c = synthetic(map, Some(PATCH_COLOUR));
            let r = classify(&c, (W, H));
            assert_eq!(r, Reading::MapCapturedBlack);
            assert!(r.worth_retrying());
            assert!(matches!(r.outcome(), SelfTestOutcome::Inconclusive(_)));
        }
    }

    #[test]
    fn blank_capture_is_retried_then_inconclusive() {
        for colour in [[0, 0, 0], WHITE, [0x33, 0x44, 0x55]] {
            let c = Capture::solid(W, H, colour);
            let r = classify(&c, (W, H));
            assert!(matches!(r, Reading::Blank { .. }), "{r:?}");
            assert!(r.worth_retrying());
            assert!(matches!(r.outcome(), SelfTestOutcome::Inconclusive(_)));
        }
        // A zero-sized or truncated capture is unclear, never a pass.
        let empty = Capture {
            width: 0,
            height: 0,
            rgba: vec![],
        };
        assert!(matches!(classify(&empty, (W, H)), Reading::Unclear(_)));
        let short = Capture {
            width: W,
            height: H,
            rgba: vec![0; 16],
        };
        assert!(matches!(classify(&short, (W, H)), Reading::Unclear(_)));
    }

    #[test]
    fn colour_managed_capture_still_reads() {
        // sRGB magenta and green as a Display P3 screen reports them.
        let c = synthetic([0x4D, 0xBC, 0x66], Some([0xEA, 0x33, 0xF7]));
        assert_eq!(classify(&c, (W, H)), Reading::Composites);
    }

    #[test]
    fn stray_pixels_do_not_decide() {
        let mut c = synthetic(MAP_COLOUR, Some(PATCH_COLOUR));
        // A single wrong pixel at each probe point.
        c.fill(W / 2, H / 2, 1, 1, WHITE);
        c.fill(W * 3 / 4, H / 2, 1, 1, WHITE);
        assert_eq!(classify(&c, (W, H)), Reading::Composites);
    }

    #[test]
    fn whole_window_capture_with_title_bar() {
        // macOS: the capture holds a 28 px title bar above the client area,
        // at twice the client size in physical pixels.
        let (cw, ch) = (W, H);
        let title = 28;
        let mut c = Capture::solid(cw, ch + title, [0xDD, 0xDD, 0xDD]);
        c.fill(0, title, cw, ch, MAP_COLOUR);
        c.fill(cw / 2 - 32, title + ch / 2 - 32, 64, 64, PATCH_COLOUR);
        assert_eq!(classify(&c, (cw, ch)), Reading::Composites);

        // The same capture taken at nominal resolution for a 2x client.
        let area = ContentArea::locate((cw, ch + title), (cw * 2, ch * 2)).unwrap();
        assert!((area.y - f64::from(title)).abs() < 1e-9);
        assert_eq!(classify(&c, (cw * 2, ch * 2)), Reading::Composites);
    }

    #[test]
    fn mismatched_sizes_are_unclear() {
        assert!(ContentArea::locate((400, 100), (400, 300)).is_none());
        assert!(ContentArea::locate((0, 100), (400, 300)).is_none());
        let c = Capture::solid(400, 100, MAP_COLOUR);
        assert!(matches!(classify(&c, (400, 300)), Reading::Unclear(_)));
    }

    #[test]
    fn mixed_unknown_colours_are_unclear() {
        let c = synthetic([0x33, 0x44, 0x55], Some([0x99, 0x88, 0x10]));
        let r = classify(&c, (W, H));
        assert!(matches!(r, Reading::Unclear(_)), "{r:?}");
        assert!(r.worth_retrying());
    }

    #[test]
    fn platform_pixel_layouts_repack() {
        // One row of two pixels, padded to a 12-byte stride: magenta, green.
        let bgra = [0xFF, 0x00, 0xFF, 0xFF, 0x60, 0xC0, 0x20, 0xFF, 9, 9, 9, 9];
        let c = to_rgba(&bgra, 2, 1, 12, PixelLayout::Bgra).unwrap();
        assert_eq!(c.rgba, [0xFF, 0x00, 0xFF, 255, 0x20, 0xC0, 0x60, 255]);
        let argb = [0x00, 0x20, 0xC0, 0x60];
        let c = to_rgba(&argb, 1, 1, 4, PixelLayout::Argb).unwrap();
        assert_eq!(c.rgba, [0x20, 0xC0, 0x60, 255]);
        let abgr = [0x00, 0x60, 0xC0, 0x20];
        assert_eq!(
            to_rgba(&abgr, 1, 1, 4, PixelLayout::Abgr).unwrap().rgba,
            [0x20, 0xC0, 0x60, 255]
        );
        assert_eq!(
            to_rgba(&[1, 2, 3, 0], 1, 1, 4, PixelLayout::Rgba)
                .unwrap()
                .rgba,
            [1, 2, 3, 255]
        );
        // Too short, or a stride narrower than a row.
        assert!(to_rgba(&bgra, 2, 2, 12, PixelLayout::Bgra).is_none());
        assert!(to_rgba(&bgra, 2, 1, 4, PixelLayout::Bgra).is_none());
        assert_eq!(
            to_rgba(&[], 0, 0, 0, PixelLayout::Rgba).unwrap().rgba.len(),
            0
        );
    }

    #[test]
    fn reference_colours_are_far_apart() {
        let refs = [MAP_COLOUR, PATCH_COLOUR, WHITE, [0, 0, 0]];
        for (i, a) in refs.iter().enumerate() {
            for b in &refs[i + 1..] {
                assert!(distance(*a, *b) > 2.0 * MATCH_DISTANCE, "{a:?} {b:?}");
            }
            assert_eq!(
                Seen::of(*a),
                [Seen::Map, Seen::Patch, Seen::White, Seen::Black][i]
            );
        }
        // The Night ground and panel colours never pass for the map.
        assert!(matches!(Seen::of([0x07, 0x0B, 0x18]), Seen::Black));
        assert!(!matches!(Seen::of([0x0F, 0x17, 0x2B]), Seen::Map));
    }
}
