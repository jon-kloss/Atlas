//! Closing the window while the code panel has unsaved edits (#144, SDD
//! 13.1: Atlas never loses an edit silently).
//!
//! The handshake: the shell asks [`super::Session::request_close`] before it
//! lets the window close. With unsaved files the answer is "hold": the shell
//! keeps the window open and the session publishes `closeRequested`. The page
//! that holds the code panel asks the user (Save all, Discard all, Cancel)
//! and answers with `confirm_close`; the shell then closes the window. With
//! no answer the window stays open: nothing closes it by timeout.

use atlas_api::{ApiError, ErrorCode, MAX_UNSAVED, NodeId};

/// Where the handshake is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CloseGuard {
    /// A close is held back and waits for the page.
    pending: bool,
    /// The page confirmed: the shell closes the window, and the close
    /// requests that follow pass.
    confirmed: bool,
    /// The shell has not acted on the confirmation yet.
    to_close: bool,
}

impl CloseGuard {
    /// Whether a close may go ahead now. `has_unsaved`: the code panel
    /// holds unsaved edits. Returns `false` (hold) and marks a request
    /// pending when it must ask first.
    pub fn request(&mut self, has_unsaved: bool) -> bool {
        if self.confirmed || !has_unsaved {
            return true;
        }
        self.pending = true;
        false
    }

    /// The page's answer. Refused when nothing waits, and when unsaved
    /// edits remain without `discard`.
    pub fn confirm(&mut self, discard: bool, none_unsaved: bool) -> Result<(), ApiError> {
        if !self.pending {
            return Err(ApiError::new(
                ErrorCode::Refused,
                "no close of the window is waiting",
            ));
        }
        if !discard && !none_unsaved {
            return Err(ApiError::new(
                ErrorCode::Refused,
                "files still have unsaved edits",
            ));
        }
        self.pending = false;
        self.confirmed = true;
        self.to_close = true;
        Ok(())
    }

    /// True once after a confirmation: the shell closes the window now.
    pub fn take_close(&mut self) -> bool {
        std::mem::take(&mut self.to_close)
    }
}

/// `list` (sorted) with `node` added or removed. Refused when adding would
/// pass [`MAX_UNSAVED`].
pub fn with_unsaved(list: &[NodeId], node: NodeId, unsaved: bool) -> Result<Vec<NodeId>, ApiError> {
    let mut out = list.to_vec();
    match (out.binary_search(&node), unsaved) {
        (Ok(_), true) | (Err(_), false) => {}
        (Ok(at), false) => {
            out.remove(at);
        }
        (Err(at), true) => {
            if out.len() >= MAX_UNSAVED {
                return Err(ApiError::new(
                    ErrorCode::Refused,
                    format!("at most {MAX_UNSAVED} files can have unsaved edits"),
                ));
            }
            out.insert(at, node);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> NodeId {
        NodeId::from(atlas_core::NodeId(n))
    }

    #[test]
    fn nothing_unsaved_closes_at_once() {
        let mut g = CloseGuard::default();
        assert!(g.request(false));
        assert!(!g.take_close());
    }

    #[test]
    fn unsaved_holds_until_the_page_confirms() {
        let mut g = CloseGuard::default();
        assert!(!g.request(true));
        // Cancel is no answer: a second close asks again.
        assert!(!g.request(true));
        // Save all that left an edit behind is refused.
        assert_eq!(
            g.confirm(false, false).unwrap_err().code,
            ErrorCode::Refused
        );
        assert!(!g.take_close());
        // Save all that saved everything.
        g.confirm(false, true).unwrap();
        assert!(g.take_close());
        assert!(!g.take_close(), "once");
        // The close the shell then makes passes.
        assert!(g.request(true));
    }

    #[test]
    fn discard_closes_with_edits_and_a_stray_confirm_is_refused() {
        let mut g = CloseGuard::default();
        assert_eq!(g.confirm(true, false).unwrap_err().code, ErrorCode::Refused);
        assert!(!g.request(true));
        g.confirm(true, false).unwrap();
        assert!(g.take_close());
    }

    #[test]
    fn the_unsaved_list_stays_sorted_and_capped() {
        let l = with_unsaved(&[], id(5), true).unwrap();
        let l = with_unsaved(&l, id(2), true).unwrap();
        let l = with_unsaved(&l, id(2), true).unwrap();
        assert_eq!(l, [id(2), id(5)]);
        assert_eq!(with_unsaved(&l, id(5), false).unwrap(), [id(2)]);
        assert_eq!(with_unsaved(&l, id(9), false).unwrap(), l);
        let full: Vec<NodeId> = (0..MAX_UNSAVED as u64).map(id).collect();
        assert_eq!(
            with_unsaved(&full, id(999), true).unwrap_err().code,
            ErrorCode::Refused
        );
        // Removing from a full list still works.
        assert_eq!(
            with_unsaved(&full, id(0), false).unwrap().len(),
            MAX_UNSAVED - 1
        );
    }
}
