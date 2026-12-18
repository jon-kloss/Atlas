# Keep interactive Three.js blocks in the desktop overlay

Date: 2026-12-18
Decided by: Jon
Status: accepted for the block view in [PR #624](https://github.com/jon-kloss/Atlas/pull/624)

## Context

Jon requested the interactive Three.js blocks in the production build. After [review of the renderer boundary](https://github.com/jon-kloss/Atlas/pull/624#pullrequestreview-6417813514), he confirmed that the blocks must remain while addressing the findings. This narrows the native-only rule in [decision 0016](0016-in-webview-renderer-comparison.md) and SDD §§2 and 18.8 for one surface.

## Decision

- In desktop overlay mode with an open repository, the block view is the initial view. Its renderer lives in the web layer, loads from the embedded bundle, and uses Three.js. The user can return to the native wgpu map. Offer native rendering when the web view cannot draw the blocks.
- The docked layout, comparison page, native benchmark scenes, reference screenshots and snapshot viewer keep their respective renderers. The benchmark results for one renderer cannot certify another.
- Rust owns the repository, IDs, indexing, graph queries and lens measures. The block view projects a bounded selection with its own reserved positions. It does not write the native layout lock or the repository. The user can see when only a subset of files is shown.
- The desktop block renderer stays within the SDD §19 screen limits of 4,000 buildings, 60 labels and 150 ribbons. Large inputs require spatial grouping and progressive detail. The performance gates still apply and require measurements on their specified hosts.

This decision does not change the local-only defaults, the rules for graph confidence, or the scope of the method-level investigation in #623.
