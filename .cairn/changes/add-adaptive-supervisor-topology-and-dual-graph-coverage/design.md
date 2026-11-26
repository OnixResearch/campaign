# Design: Dual-Graph Asset Coverage, Dead-End Memory, & Adaptive Topology Policy

## 1. `#![no_std]` Dual-Graph Anchors & Dead-End Ledger (`campaign-core`)
- Add `AssetAnchorId` linking exploration candidates to target assets (ARTEX Asset Graph x Exploration Graph) so `uncovered_asset` queries are O(1) over the bounded frontier state.
- Add `DeadEndMemory` storing canonical falsified candidate fingerprints; frontier admission rejects already-covered assets and recorded dead-ends deterministically (`0` wasted budget).

## 2. Replayable Adaptive Topology Transitions (`campaign-core/policy`, `campaign-profile/choice`)
- Add `DeclaredSelectionMode::AdaptiveTopology` transitioning strictly from explicit telemetry counters (`failure_spike_threshold`, `plateau_window`) across declared phases while honoring existing `graph_room` reserve invariants.

## Verification Plan
- `cargo test --workspace` including new property & adversarial tests in `crates/campaign-core/tests/{properties,adversarial}.rs` proving `#![no_std]` purity, 0 duplicate dispatches on anchored/dead-end items, deterministic replay under identical telemetry, and `graph_room` preservation.
