//! Rules per language. Each language resolver adds one line to [`all`].

use crate::core::LangResolver;

/// Every language resolver this crate has, in registration order. The
/// resolve stage of the index (`atlas_index::LinkOptions::new`) registers
/// exactly these; with none, only the language-neutral steps run.
pub fn all() -> Vec<Box<dyn LangResolver>> {
    Vec::new()
}
