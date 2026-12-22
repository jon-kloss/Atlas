# Atlas

Atlas turns any code repository into one continuous 3D city map you can fly through, question, and jump from into your editor.
It is written in Rust (tree-sitter, wgpu) with a Tauri 2 interface, runs locally, and never executes the code it analyses.
The design is in [`docs/SDD.md`](docs/SDD.md); decisions are in `docs/decisions/`. Contributor notes are in [`AGENTS.md`](AGENTS.md).
Licensed under Apache-2.0.

To recognise a project's own HTTP routes, see [Writing a project adapter](docs/project-adapters.md).

```
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo deny check
```
