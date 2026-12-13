//! The forwarded input record: one DOM event, 40 bytes, little-endian.
//!
//! The layout is shared with `ui/src/input/message.ts`. Both sides test it
//! against the same bytes (`ui/src/input/fixture.json`).
//!
//! | Offset | Type | Field |
//! | --- | --- | --- |
//! | 0 | u8 | format version, [`VERSION`] |
//! | 1 | u8 | [`Kind`] |
//! | 2 | u8 | button that changed (`MouseEvent.button`), 255 for none; on a wheel record the page's wheel class ([`WHEEL_ZOOM`], [`WHEEL_PAN`], [`WHEEL_PINCH`]); on a tap the finger count |
//! | 3 | u8 | buttons held (`MouseEvent.buttons`, low 8 bits) |
//! | 4 | u8 | flags: shift 1, ctrl 2, alt 4, meta 8, repeat 16, synthetic 32 |
//! | 5 | u8 | [`TransportId`] the page sent it on |
//! | 6 | u16 | [`Key`] |
//! | 8 | u32 | sequence number per page load |
//! | 12 | f32 | x, physical pixels from the window's left edge |
//! | 16 | f32 | y, physical pixels from the top edge |
//! | 20 | f32 | dx: wheel delta in physical pixels |
//! | 24 | f32 | dy |
//! | 28 | f32 | value: a pinch's scale, a twist's radians, 1 for a double tap; 0 otherwise |
//! | 32 | f64 | page clock when the handler started, ms |

use atlas_bench::suites::input::{EventKind, Source};

pub const VERSION: u8 = 1;
pub const LEN: usize = 40;

pub const SHIFT: u8 = 1;
pub const CTRL: u8 = 2;
pub const ALT: u8 = 4;
pub const META: u8 = 8;
pub const REPEAT: u8 = 16;
pub const SYNTHETIC: u8 = 32;

/// Primary, auxiliary (middle), secondary (right), back and forward as in
/// `MouseEvent.button`.
pub const BUTTON_PRIMARY: u8 = 0;
pub const BUTTON_MIDDLE: u8 = 1;
pub const BUTTON_SECONDARY: u8 = 2;
pub const BUTTON_BACK: u8 = 3;
pub const BUTTON_FORWARD: u8 = 4;
pub const BUTTON_NONE: u8 = 255;

/// The page's reading of a wheel event (`classifyWheel` in
/// `ui/src/input/gesture.ts`, #133), in the `button` byte of a wheel
/// record. A mouse wheel zooms; it is [`BUTTON_NONE`], so a record from a
/// page that does not classify zooms as before.
pub const WHEEL_ZOOM: u8 = BUTTON_NONE;
/// A trackpad's two-finger scroll: pans (SDD 17.2, Move).
pub const WHEEL_PAN: u8 = 0;
/// A trackpad pinch, or Ctrl + scroll: zooms (SDD 17.2, Zoom).
pub const WHEEL_PINCH: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    PointerDown = 1,
    PointerMove = 2,
    PointerUp = 3,
    PointerCancel = 4,
    Wheel = 5,
    KeyDown = 6,
    KeyUp = 7,
    /// The pointer left the map's surface (onto a panel or out of the
    /// window, #131).
    PointerLeave = 8,
    /// Touch gestures the page recognised (#133, `ui/src/input/gesture.ts`).
    /// One-finger drag: `dx`, `dy` in physical pixels, at `x`, `y`.
    GesturePan = 9,
    /// Two-finger pinch: `value` is the scale since the last record (above
    /// 1 spreads the fingers), about `x`, `y`.
    GesturePinch = 10,
    /// Two-finger twist, or a WebKit `gesturechange` rotation: `value` is
    /// radians clockwise on screen since the last record, about `x`, `y`.
    GestureTwist = 11,
    /// Two-finger vertical drag: `dy` in physical pixels.
    GestureTilt = 12,
    /// All fingers down and up in place: `button` is the finger count,
    /// `value` 1 for the second tap of a double tap, at `x`, `y`.
    Tap = 13,
}

impl Kind {
    fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::PointerDown,
            2 => Self::PointerMove,
            3 => Self::PointerUp,
            4 => Self::PointerCancel,
            5 => Self::Wheel,
            6 => Self::KeyDown,
            7 => Self::KeyUp,
            8 => Self::PointerLeave,
            9 => Self::GesturePan,
            10 => Self::GesturePinch,
            11 => Self::GestureTwist,
            12 => Self::GestureTilt,
            13 => Self::Tap,
            _ => return None,
        })
    }

    /// Every kind, in code order.
    pub const ALL: [Self; 13] = [
        Self::PointerDown,
        Self::PointerMove,
        Self::PointerUp,
        Self::PointerCancel,
        Self::Wheel,
        Self::KeyDown,
        Self::KeyUp,
        Self::PointerLeave,
        Self::GesturePan,
        Self::GesturePinch,
        Self::GestureTwist,
        Self::GestureTilt,
        Self::Tap,
    ];

    /// The kind's name in `fixture.json` (`Kind` in `message.ts`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PointerDown => "pointerdown",
            Self::PointerMove => "pointermove",
            Self::PointerUp => "pointerup",
            Self::PointerCancel => "pointercancel",
            Self::Wheel => "wheel",
            Self::KeyDown => "keydown",
            Self::KeyUp => "keyup",
            Self::PointerLeave => "pointerleave",
            Self::GesturePan => "gesturePan",
            Self::GesturePinch => "gesturePinch",
            Self::GestureTwist => "gestureTwist",
            Self::GestureTilt => "gestureTilt",
            Self::Tap => "tap",
        }
    }

    /// The kind the latency budget is reported for. Gestures come from
    /// touch pointers (or WebKit's pointer gestures): pointer.
    #[must_use]
    pub const fn event_kind(self) -> EventKind {
        match self {
            Self::PointerDown
            | Self::PointerMove
            | Self::PointerUp
            | Self::PointerCancel
            | Self::PointerLeave
            | Self::GesturePan
            | Self::GesturePinch
            | Self::GestureTwist
            | Self::GestureTilt
            | Self::Tap => EventKind::Pointer,
            Self::Wheel => EventKind::Wheel,
            Self::KeyDown | Self::KeyUp => EventKind::Key,
        }
    }
}

/// The keys the map reacts to (SDD 17.2). The page maps `KeyboardEvent`
/// to these; anything else is [`Key::Other`] and still forwarded, so it is
/// measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Other = 0,
    /// The arrow keys: they pan, or move the keyboard focus once a
    /// building has it (#132).
    Up = 1,
    Down = 2,
    Left = 3,
    Right = 4,
    ZoomIn = 5,
    ZoomOut = 6,
    RotateLeft = 7,
    RotateRight = 8,
    TiltUp = 9,
    TiltDown = 10,
    Home = 11,
    Enter = 12,
    Backspace = 13,
    Escape = 14,
    Tab = 15,
    /// The `2` key above the letters: switches between 3D and 2D.
    Toggle2d = 16,
    /// W A S D: they always pan, focus or not (#132).
    PanUp = 17,
    PanDown = 18,
    PanLeft = 19,
    PanRight = 20,
}

impl Key {
    /// Every key but [`Key::Other`], in code order.
    pub const ALL: [Self; 20] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::RotateLeft,
        Self::RotateRight,
        Self::TiltUp,
        Self::TiltDown,
        Self::Home,
        Self::Enter,
        Self::Backspace,
        Self::Escape,
        Self::Tab,
        Self::Toggle2d,
        Self::PanUp,
        Self::PanDown,
        Self::PanLeft,
        Self::PanRight,
    ];

    /// The key's name in `fixture.json` (`Key` in `message.ts`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Other => "other",
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::ZoomIn => "zoomIn",
            Self::ZoomOut => "zoomOut",
            Self::RotateLeft => "rotateLeft",
            Self::RotateRight => "rotateRight",
            Self::TiltUp => "tiltUp",
            Self::TiltDown => "tiltDown",
            Self::Home => "home",
            Self::Enter => "enter",
            Self::Backspace => "backspace",
            Self::Escape => "escape",
            Self::Tab => "tab",
            Self::Toggle2d => "toggle2d",
            Self::PanUp => "panUp",
            Self::PanDown => "panDown",
            Self::PanLeft => "panLeft",
            Self::PanRight => "panRight",
        }
    }

    fn from_u16(v: u16) -> Self {
        match v {
            1 => Self::Up,
            2 => Self::Down,
            3 => Self::Left,
            4 => Self::Right,
            5 => Self::ZoomIn,
            6 => Self::ZoomOut,
            7 => Self::RotateLeft,
            8 => Self::RotateRight,
            9 => Self::TiltUp,
            10 => Self::TiltDown,
            11 => Self::Home,
            12 => Self::Enter,
            13 => Self::Backspace,
            14 => Self::Escape,
            15 => Self::Tab,
            16 => Self::Toggle2d,
            17 => Self::PanUp,
            18 => Self::PanDown,
            19 => Self::PanLeft,
            20 => Self::PanRight,
            _ => Self::Other,
        }
    }
}

/// Which transport the page used, as it claims. The Rust side records the
/// path it actually saw separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TransportId {
    Invoke = 0,
    PostMessage = 1,
    WebSocket = 2,
}

impl TransportId {
    pub const ALL: [Self; 3] = [Self::Invoke, Self::PostMessage, Self::WebSocket];

    fn from_u8(v: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|t| *t as u8 == v)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Invoke => "invoke",
            Self::PostMessage => "post-message",
            Self::WebSocket => "websocket",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

/// One decoded event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputMessage {
    pub kind: Kind,
    pub button: u8,
    pub buttons: u8,
    pub flags: u8,
    pub transport: TransportId,
    pub key: Key,
    pub seq: u32,
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    /// A gesture's scale or angle (offset 28).
    pub value: f32,
    pub t_js: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Length(usize),
    Version(u8),
    Kind(u8),
    Transport(u8),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Length(n) => write!(f, "input record is {n} bytes, expected {LEN}"),
            Self::Version(v) => write!(f, "input record version {v}, expected {VERSION}"),
            Self::Kind(k) => write!(f, "unknown input kind {k}"),
            Self::Transport(t) => write!(f, "unknown transport {t}"),
        }
    }
}

impl std::error::Error for DecodeError {}

impl InputMessage {
    #[must_use]
    pub fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    #[must_use]
    pub fn source(&self) -> Source {
        if self.has(SYNTHETIC) {
            Source::Synthetic
        } else {
            Source::Real
        }
    }

    #[must_use]
    pub fn encode(&self) -> [u8; LEN] {
        let mut b = [0u8; LEN];
        b[0] = VERSION;
        b[1] = self.kind as u8;
        b[2] = self.button;
        b[3] = self.buttons;
        b[4] = self.flags;
        b[5] = self.transport as u8;
        b[6..8].copy_from_slice(&(self.key as u16).to_le_bytes());
        b[8..12].copy_from_slice(&self.seq.to_le_bytes());
        b[12..16].copy_from_slice(&self.x.to_le_bytes());
        b[16..20].copy_from_slice(&self.y.to_le_bytes());
        b[20..24].copy_from_slice(&self.dx.to_le_bytes());
        b[24..28].copy_from_slice(&self.dy.to_le_bytes());
        b[28..32].copy_from_slice(&self.value.to_le_bytes());
        b[32..40].copy_from_slice(&self.t_js.to_le_bytes());
        b
    }

    /// Decodes one record. Non-finite coordinates are kept: the camera
    /// ignores them.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        if b.len() != LEN {
            return Err(DecodeError::Length(b.len()));
        }
        if b[0] != VERSION {
            return Err(DecodeError::Version(b[0]));
        }
        let f32_at = |i: usize| f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let mut t = [0u8; 8];
        t.copy_from_slice(&b[32..40]);
        Ok(Self {
            kind: Kind::from_u8(b[1]).ok_or(DecodeError::Kind(b[1]))?,
            button: b[2],
            buttons: b[3],
            flags: b[4],
            transport: TransportId::from_u8(b[5]).ok_or(DecodeError::Transport(b[5]))?,
            key: Key::from_u16(u16::from_le_bytes([b[6], b[7]])),
            seq: u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            x: f32_at(12),
            y: f32_at(16),
            dx: f32_at(20),
            dy: f32_at(24),
            value: f32_at(28),
            t_js: f64::from_le_bytes(t),
        })
    }
}

#[cfg(test)]
pub(crate) fn sample(kind: Kind, seq: u32) -> InputMessage {
    InputMessage {
        kind,
        button: BUTTON_NONE,
        buttons: 0,
        flags: 0,
        transport: TransportId::Invoke,
        key: Key::Other,
        seq,
        x: 0.0,
        y: 0.0,
        dx: 0.0,
        dy: 0.0,
        value: 0.0,
        t_js: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Fixture {
        bytes: Vec<u8>,
        buttons: std::collections::BTreeMap<String, u8>,
        keys: std::collections::BTreeMap<String, u16>,
        kinds: std::collections::BTreeMap<String, u8>,
        wheel: std::collections::BTreeMap<String, u8>,
    }

    fn fixture_message() -> InputMessage {
        InputMessage {
            kind: Kind::Wheel,
            button: BUTTON_NONE,
            buttons: 2,
            flags: SHIFT | SYNTHETIC,
            transport: TransportId::PostMessage,
            key: Key::Home,
            seq: 0x0102_0304,
            x: 1280.5,
            y: -3.25,
            dx: 0.0,
            dy: 120.0,
            value: 1.5,
            t_js: 1_765_432_100_123.456,
        }
    }

    #[test]
    fn round_trip() {
        for kind in Kind::ALL {
            let mut m = fixture_message();
            m.kind = kind;
            assert_eq!(InputMessage::decode(&m.encode()).unwrap(), m);
        }
        for t in TransportId::ALL {
            assert_eq!(TransportId::parse(t.as_str()), Some(t));
        }
    }

    #[test]
    fn matches_the_bytes_the_page_produces() {
        // The same file is checked by ui/src/input/message.test.ts.
        let text = include_str!("../../../../ui/src/input/fixture.json");
        let fixture: Fixture = serde_json::from_str(text).unwrap();
        assert_eq!(fixture.bytes.len(), LEN);
        assert_eq!(fixture_message().encode().to_vec(), fixture.bytes);
        assert_eq!(
            InputMessage::decode(&fixture.bytes).unwrap(),
            fixture_message()
        );
        // The button numbers both sides use.
        let ours = [
            ("primary", BUTTON_PRIMARY),
            ("middle", BUTTON_MIDDLE),
            ("secondary", BUTTON_SECONDARY),
            ("back", BUTTON_BACK),
            ("forward", BUTTON_FORWARD),
            ("none", BUTTON_NONE),
        ];
        assert_eq!(fixture.buttons.len(), ours.len());
        for (name, value) in ours {
            assert_eq!(fixture.buttons.get(name), Some(&value), "{name}");
        }
        // The record kinds both sides use, gestures included (#133).
        assert_eq!(fixture.kinds.len(), Kind::ALL.len());
        for kind in Kind::ALL {
            assert_eq!(
                fixture.kinds.get(kind.name()),
                Some(&(kind as u8)),
                "{kind:?}"
            );
        }
        assert_eq!(fixture.wheel.get("zoom"), Some(&WHEEL_ZOOM));
        assert_eq!(fixture.wheel.get("pan"), Some(&WHEEL_PAN));
        assert_eq!(fixture.wheel.get("pinch"), Some(&WHEEL_PINCH));
        assert_eq!(fixture.wheel.len(), 3);
        // The key codes both sides use (#132), each decoded back.
        assert_eq!(fixture.keys.len(), Key::ALL.len() + 1);
        assert_eq!(fixture.keys.get("other"), Some(&0));
        for key in Key::ALL {
            assert_eq!(fixture.keys.get(key.name()), Some(&(key as u16)), "{key:?}");
            let mut m = fixture_message();
            m.key = key;
            assert_eq!(InputMessage::decode(&m.encode()).unwrap().key, key);
        }
    }

    #[test]
    fn bad_records_are_rejected() {
        let good = fixture_message().encode();
        assert_eq!(
            InputMessage::decode(&good[..39]),
            Err(DecodeError::Length(39))
        );
        assert_eq!(InputMessage::decode(&[0; 41]), Err(DecodeError::Length(41)));
        let mut b = good;
        b[0] = 2;
        assert_eq!(InputMessage::decode(&b), Err(DecodeError::Version(2)));
        let mut b = good;
        b[1] = 0;
        assert_eq!(InputMessage::decode(&b), Err(DecodeError::Kind(0)));
        b[1] = 14;
        assert_eq!(InputMessage::decode(&b), Err(DecodeError::Kind(14)));
        let mut b = good;
        b[5] = 9;
        assert_eq!(InputMessage::decode(&b), Err(DecodeError::Transport(9)));
        // Unknown keys are measured but do nothing.
        let mut b = good;
        b[6] = 200;
        assert_eq!(InputMessage::decode(&b).unwrap().key, Key::Other);
    }

    #[test]
    fn kinds_and_sources_for_the_report() {
        let m = fixture_message();
        assert_eq!(m.kind.event_kind(), EventKind::Wheel);
        assert_eq!(m.source(), Source::Synthetic);
        assert_eq!(Kind::PointerCancel.event_kind(), EventKind::Pointer);
        assert_eq!(Kind::KeyUp.event_kind(), EventKind::Key);
        assert_eq!(Kind::Tap.event_kind(), EventKind::Pointer);
        assert_eq!(Kind::GesturePinch.event_kind(), EventKind::Pointer);
        assert_eq!(sample(Kind::KeyDown, 0).source(), Source::Real);
    }
}
