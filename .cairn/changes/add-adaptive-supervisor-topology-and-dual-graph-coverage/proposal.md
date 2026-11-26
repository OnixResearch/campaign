# Why

Cross-vault evidence from `rsi-lab-mneme/10-wave-m-swarm-cuda-optimization-and-eat.adoc`, `onix-insights-mneme/12-artex-dual-graph-and-brakes.adoc`, and `x-bookmarks-mneme/papers/arxiv-2606.22485.adoc` (*VADAOrchestra*) reveals two structural capabilities missing from `campaign-core` and `campaign-profile`:

1. **Static selection modes only:** `DeclaredSelectionMode` (`crates/campaign-profile/src/choice.rs`) lacks telemetry-driven phase switching (`Explore -> Harden -> Breakthrough -> Consolidate`), which yielded `11.59x` vs `5.32x` speedup in Wave M under identical budgets.
2. **No built-in dual-graph asset anchors or dead-end memory:** Without first-class `AssetAnchorId` coverage tracking (ARTEX) and persistent SIM dead-end fingerprints (which cut duplicate evaluations `13 -> 0` and repeat dead-ends `1 -> 0`), downstream orchestrators repeatedly re-dispatch covered assets and falsified parameterizations.

# What Changes

- Add pure `#![no_std]` `AssetAnchorId` coverage anchors and a bounded `DeadEndMemory` ledger to `crates/campaign-core/src/{model,frontier}/` so frontier admission deterministically blocks duplicate/dead-end dispatches.
- Add `DeclaredSelectionMode::AdaptiveTopology { phases, failure_spike_threshold, plateau_window }` to `crates/campaign-core/src/policy/` and `crates/campaign-profile/src/choice.rs` implementing deterministic, replayable phase transitions within existing `graph_room` reserve bounds.
