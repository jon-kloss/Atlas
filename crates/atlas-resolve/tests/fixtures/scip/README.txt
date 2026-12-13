SCIP fixtures for the resolver tests (story #307). Three tiny projects, each with
its sources and the index.scip made from them. Made on 2026-12-13. Not generated
at test time: the tools below are never run by the tests.

typescript/  scip-typescript 0.6.2 (Apache-2.0), TypeScript 6.0.3, Node 22
             cd typescript && scip-typescript index --output index.scip
python/      scip-python 0.6.8 (MIT), Python 3.13 (no third-party packages needed)
             cd python && scip-python index . --project-name fixture-py --project-version 1.0.0 --output index.scip
rust/        rust-analyzer 1.97.0 (2d8144b 2026-07-07), from rustup
             cd rust && rust-analyzer scip . --output index.scip
             (run it outside the Atlas checkout: rust-toolchain.toml there has no rust-analyzer)

Each index has metadata.project_root rewritten to file:///fixture so that no
local path is stored. Everything else is as the tool wrote it.

Things the files show (details in docs/research/scip-indexes.md):
- the Import role is never set; imports are plain references (role 0)
- TypeScript: UTF-16 position encoding; Python: encoding unspecified; Rust: UTF-8
- each document starts with a zero-width definition of the file or module symbol
- Rust: a macro_rules! macro and its use are in rust/src/util.rs
