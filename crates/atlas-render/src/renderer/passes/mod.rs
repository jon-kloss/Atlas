//! Render passes: the map scene (ground, plates, blocks and buildings),
//! Night's bloom on the HDR scene target (#114), the tone map from the HDR
//! scene target to the output (#113), and the text drawn over the output
//! (#110), in that order. The pick pass (#109) draws into its own
//! single-sample 1 x 1 target.

pub(super) mod bloom;
pub(super) mod pick;
pub(super) mod post;
pub(super) mod scene;
pub(super) mod text;
