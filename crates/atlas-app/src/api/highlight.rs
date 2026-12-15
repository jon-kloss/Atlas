//! The highlight set's binary commands (#348, decision 0038).
//!
//! - `set_highlight`: the page sends the node ids as a raw body, eight bytes
//!   per id, little-endian (a search can name more ids than a JSON command
//!   may carry), and the label in the `x-atlas-label` header,
//!   percent-encoded as `encodeURIComponent` writes it. With the
//!   `x-atlas-tiers` header set to `1`, one tier byte per id follows the ids
//!   (#449: blast radius lit by depth, 0 brightest). Resolves once the
//!   request is queued; what is lit arrives as `highlightChanged`.
//! - `get_highlight_marks`: the lit buildings as a `rects` frame in the
//!   minimap's coordinates, fetched again when `highlight.generation`
//!   moves. `notFound` while nothing is lit.
//!
//! Clearing is the JSON command `clear_highlight`.

use std::sync::Arc;

use atlas_api::frame::encode_rects;
use atlas_api::{ApiError, ErrorCode, MAX_HIGHLIGHT_LABEL, MAX_HIGHLIGHT_NODES};
use tauri::ipc::{Request, Response};
use tauri::{AppHandle, Manager, Runtime};

use super::request_bytes;
use crate::session::minimap::MarksSlot;
use crate::session::{HighlightAsk, SessionCommand, SessionHandle};

/// The header that carries the label.
pub const LABEL_HEADER: &str = "x-atlas-label";
/// The header that says a tier byte per id follows the ids (#449).
pub const TIERS_HEADER: &str = "x-atlas-tiers";

fn refused(m: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::Refused, m)
}

/// Decodes `%XX` escapes (as `encodeURIComponent` writes them) into UTF-8
/// text. Anything malformed is refused.
pub fn percent_decode(s: &str) -> Result<String, ApiError> {
    let bad = || refused("the label is not percent-encoded UTF-8");
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3).ok_or_else(bad)?;
            let hex = std::str::from_utf8(hex).map_err(|_| bad())?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| bad())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| bad())
}

/// The request a body and label make: ids in body order (the repository
/// thread sorts them), the label cut to [`MAX_HIGHLIGHT_LABEL`] characters.
/// With `tiered`, the body is the ids and then one tier byte per id.
pub fn ask_from(body: &[u8], label: &str, tiered: bool) -> Result<HighlightAsk, ApiError> {
    let (body, tiers) = if tiered {
        if !body.len().is_multiple_of(9) {
            return Err(refused(
                "the body is not 8-byte ids followed by a tier byte each",
            ));
        }
        let (ids, tiers) = body.split_at(body.len() / 9 * 8);
        (ids, Some(Arc::<[u8]>::from(tiers)))
    } else {
        (body, None)
    };
    let (ids, rest) = body.as_chunks::<8>();
    if !rest.is_empty() {
        return Err(refused("the body is not a whole number of 8-byte ids"));
    }
    if ids.len() > MAX_HIGHLIGHT_NODES {
        return Err(refused(format!(
            "at most {MAX_HIGHLIGHT_NODES} nodes can be lit at once"
        )));
    }
    let label: String = percent_decode(label)?
        .chars()
        .take(MAX_HIGHLIGHT_LABEL)
        .collect();
    Ok(HighlightAsk {
        label,
        nodes: ids
            .iter()
            .map(|b| atlas_core::NodeId(u64::from_le_bytes(*b)))
            .collect::<Arc<[_]>>(),
        tiers,
    })
}

/// Lights the files (and the files of the symbols) the body names, and
/// dims everything else. `noRepository` when none is open.
#[tauri::command]
pub async fn set_highlight<R: Runtime>(
    app: AppHandle<R>,
    request: Request<'_>,
) -> Result<(), ApiError> {
    let label = request
        .headers()
        .get(LABEL_HEADER)
        .map(|v| {
            v.to_str()
                .map_err(|_| refused("the label header is not ASCII"))
        })
        .transpose()?
        .unwrap_or("")
        .to_owned();
    let tiered = request
        .headers()
        .get(TIERS_HEADER)
        .is_some_and(|v| v.as_bytes() == b"1");
    let ask = ask_from(&request_bytes(request.body())?, &label, tiered)?;
    let session = app
        .try_state::<SessionHandle>()
        .map(|s| s.inner().clone())
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "no session"))?;
    tauri::async_runtime::spawn_blocking(move || {
        session.call(SessionCommand::SetHighlight(Some(ask)))
    })
    .await
    .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

/// The marks' frame; `notFound` while nothing is lit.
pub fn marks_frame(slot: &MarksSlot) -> Result<Vec<u8>, ApiError> {
    let marks = slot
        .get()
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "nothing is lit"))?;
    encode_rects(&marks.meta, &marks.rows)
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))
}

/// The lit buildings for the minimap: one square each, or one row per
/// district with its lit share when there are more than 2,000.
#[tauri::command]
pub async fn get_highlight_marks<R: Runtime>(app: AppHandle<R>) -> Result<Response, ApiError> {
    let slot = app
        .try_state::<SessionHandle>()
        .map(|s| s.marks.clone())
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "no session"))?;
    let bytes = tauri::async_runtime::spawn_blocking(move || marks_frame(&slot))
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))??;
    Ok(Response::new(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::minimap::{HighlightMarks, KIND_MARK};
    use atlas_api::frame::{MinimapMeta, RectRow, decode_rects};

    #[test]
    fn labels_decode_as_encode_uri_component_writes_them() {
        assert_eq!(percent_decode("Search%3A%20db").unwrap(), "Search: db");
        assert_eq!(percent_decode("caf%C3%A9").unwrap(), "café");
        assert_eq!(percent_decode("plain").unwrap(), "plain");
        for bad in ["%", "%4", "%zz", "%C3"] {
            assert_eq!(
                percent_decode(bad).unwrap_err().code,
                ErrorCode::Refused,
                "{bad}"
            );
        }
    }

    #[test]
    fn the_body_is_little_endian_ids() {
        let ids = [1u64 << 60, 7, u64::MAX];
        let body: Vec<u8> = ids.iter().flat_map(|i| i.to_le_bytes()).collect();
        let ask = ask_from(&body, "a%20b", false).unwrap();
        assert_eq!(ask.label, "a b");
        assert_eq!(
            ask.nodes.iter().map(|n| n.0).collect::<Vec<_>>(),
            ids.to_vec()
        );
        assert!(ask_from(&[], "", false).unwrap().nodes.is_empty());
        assert_eq!(
            ask_from(&body[..9], "", false).unwrap_err().code,
            ErrorCode::Refused
        );
        let long = "x".repeat(MAX_HIGHLIGHT_LABEL + 50);
        assert_eq!(
            ask_from(&[], &long, false).unwrap().label.chars().count(),
            MAX_HIGHLIGHT_LABEL
        );
    }

    #[test]
    fn a_tiered_body_is_the_ids_then_a_tier_byte_each() {
        let ids = [3u64, 1 << 40];
        let mut body: Vec<u8> = ids.iter().flat_map(|i| i.to_le_bytes()).collect();
        assert_eq!(ask_from(&body, "", false).unwrap().tiers, None);
        body.extend([0, 2]);
        let ask = ask_from(&body, "", true).unwrap();
        assert_eq!(
            ask.nodes.iter().map(|n| n.0).collect::<Vec<_>>(),
            ids.to_vec()
        );
        assert_eq!(ask.tiers.as_deref(), Some(&[0u8, 2][..]));
        assert_eq!(
            ask_from(&[], "", true).unwrap().tiers.as_deref(),
            Some(&[][..])
        );
        // A missing tier byte, or ids without the flag, are refused.
        for (b, tiered) in [(&body[..17], true), (&body[..], false)] {
            assert_eq!(
                ask_from(b, "", tiered).unwrap_err().code,
                ErrorCode::Refused
            );
        }
    }

    #[test]
    fn marks_answer_not_found_then_a_frame_that_decodes() {
        let slot = MarksSlot::default();
        assert_eq!(marks_frame(&slot).unwrap_err().code, ErrorCode::NotFound);
        let row = RectRow {
            x: 1.0,
            y: 2.0,
            w: 1.0,
            h: 1.0,
            category: 0,
            kind: KIND_MARK,
        };
        slot.set(Some(HighlightMarks {
            meta: MinimapMeta {
                bounds: [0.0, -10.0, 10.0, 0.0],
                count: 1,
                generation: 3,
                regions: false,
                simplified: false,
            },
            rows: vec![row].into(),
        }));
        let (meta, rows) = decode_rects(&marks_frame(&slot).unwrap()).unwrap();
        assert_eq!((meta.generation, rows), (3, vec![row]));
    }
}
