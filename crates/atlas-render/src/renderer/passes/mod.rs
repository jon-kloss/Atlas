//! Render passes: the map scene (ground, plates, blocks and buildings) and
//! the text drawn over it (#110). Both are recorded into one render pass.
//! The pick pass (#109) draws into its own 1 x 1 target.

pub(super) mod pick;
pub(super) mod scene;
pub(super) mod text;
