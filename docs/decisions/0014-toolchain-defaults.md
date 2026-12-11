# Toolchain defaults

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

The SDD names languages and frameworks but not toolchain details.

## Decision

Latest stable Rust, pinned in `rust-toolchain.toml`. Rust edition 2024. `pnpm` for `ui/`. Every crate is `publish = false` until the product name is settled (SDD 1).
