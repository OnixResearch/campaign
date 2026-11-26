# Tasks

## Phase 1 — Core `#![no_std]` Model & Policy
- [ ] Add `AssetAnchorId` and bounded `DeadEndMemory` ledger in `crates/campaign-core/src/{model,frontier}/` blocking duplicate/dead-end admission.
- [ ] Add `DeclaredSelectionMode::AdaptiveTopology` with deterministic telemetry-driven phase transitions in `crates/campaign-core/src/policy/` and `crates/campaign-profile/src/choice.rs`.

## Phase 2 — Verification
- [ ] Add property and adversarial tests in `crates/campaign-core/tests/{properties,adversarial}.rs` verifying `#![no_std]`, zero duplicate dispatch, deterministic replay, and `graph_room` reserve preservation.
- [ ] Verify `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`.
