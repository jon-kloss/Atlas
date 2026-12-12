//! Render passes: the map scene (ground, plates, blocks and buildings), the
//! tone map from the HDR scene target to the output (#113), and the text
//! drawn over the output (#110), in that order.

pub(super) mod post;
pub(super) mod scene;
pub(super) mod text;
