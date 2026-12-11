# Shape of the synthetic city

Date: 2026-12-11
Decided by: Jon (answering the orchestrator's Phase 1 questions)
Status: accepted

## Context

The M0 gate needs 1,000,000 synthetic buildings but the SDD does not give the mix of sizes or the nesting.

## Decision

A seeded, deterministic generator that follows the SDD 4.3 grid and first-survey packing rules. Bucket mix, files per module and modules per district are modelled on the measured shape of the `linux` and `chromium` trees. The parameters and the seed are written into every benchmark report.
