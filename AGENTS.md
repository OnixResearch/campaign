# Agent Notes

## Product boundary

Campaign owns product-neutral adaptive exploration policy over Choregraph history projections.

The core owns reusable candidates, guidance updates, selection instances, outstanding-work bounds, explicit entropy, budgets, pruning, stop decisions, and receipts.

Choregraph owns immutable history, branch references, lineage projection, replay selection, merge envelopes, and optional Universal Weave topology.

Consumers retain action meaning, execution, scheduling, persistence, clocks, retries, snapshots, payloads, domain findings, evidence, and release authority.

Do not add generic event DAGs, branch-reference mechanics, replay cursors, execution lifecycle, persistence, or Universal Weave wrappers to Campaign.

Do not add ChaosControl faults, assertions, coverage formats, VM snapshots, replay, or minimization to shared crates. Do not add Animus model, prompt, role, or proof semantics.

## Architecture

Use a functional core and imperative shell.

- `campaign-core` owns deterministic frontier policy over explicit values.
- `campaign-choregraph` maps Campaign events and projections to a published, pinned Choregraph history contract.
- Consumer shells own durable branch updates and all action effects.
- `campaign-conformance` owns reusable positive and negative fixtures.

Keep `campaign-core` independent from Choregraph types. Keep framework, provider, VM, database, and product types outside all shared contracts.

Do not depend on an ambient Choregraph worktree. Pin the history contract at `b3e08e19750f53bdbcae970cdf58a47a791ed20b` in Cargo and Nix. Keep the provenance and conformance source identities equal.

## Configuration and identity

Use typed Nickel for human-authored profiles. Runtime Rust consumes checked generated values.

Use BLAKE3 for repository-owned identities and receipts. Preserve another algorithm only when an external contract requires it.

Give every bound, capacity, threshold, schema version, and budget dimension a named owner.

## Rust quality gate

When Rust implementation starts, pin one reviewed immutable `OnixResearch/octet` revision through Nix. Enable its complete lint catalog and official deny-all hook.

Run positive and negative tests across the workspace, all targets, and compatible features. Run Clippy with `-D warnings`. Make `nix flake check -L` enforce the complete gate.

## Lifecycle and version control

Use native Cairn under `.cairn/` for accepted specs, active changes, and archives. Write normative EARS requirements with positive and negative scenarios.

Use `jj` for version control. Do not open pull requests or force-push.

## Cross-Repo Rising-Tide Mandate

- **Never work around upstream bugs locally — fix them upstream:** Whenever an experiment, workflow, or integration uncovers a bug, missing primitive, performance bottleneck, or ergonomic gap in any of our repositories (`OnixResearch/*`, `onixcomputer/*`, `brittonr/*` — including `lattice`, `kiln`, `mneme`, `cairn`, `vein`, `octet`, `noble-lang`, `onix-core`, `OnixOS`, `rsi-lab`, and all `*-lab` repos), spawn a dedicated swarm worker (with a narrow Kiln claim) to fix it upstream in that repository with regression tests and merge to `main`, then immediately update the consuming repository and verify end-to-end.
- **No silent local workarounds:** Do not leave permanent monkey-patches or copy-pasted fallbacks in one repo for defects that belong in another owned repo; every improvement compounds across the entire ecosystem (*rising tides raise all ships*).

## Lattice-First Orchestration Mandate

- **Orchestrate multi-step & multi-lab workflows in Lattice (`*.ncl`), not Python or Bash glue:** Whenever a workflow chains two or more stages, invokes multiple `OnixResearch/*-lab` or fleet binaries, fans out parallel checks/arms, or branches on pass/fail/promotion gates, author and run it as a typed **Lattice Nickel DAG (`*.ncl`)** via `lattice` (calling compiled Rust CLIs directly from Lattice nodes, using native `Condition`, `Merge(All)`, and `Merge(First)` edges) rather than writing sequential Python or Bash orchestrator scripts.
- **Keep leaf helpers thin and atomic:** Python or shell scripts are strictly for single-node atomic compute/adapters (e.g., thin JSON formatting, GPU worker kernels, or single-stage unit logic), never for multi-stage pipeline orchestration, ad-hoc retry loops, or stringing together multiple lab tools.
- **Fix Lattice upstream when orchestration hits a gap:** If a workflow cannot be expressed cleanly in Lattice (e.g., missing node policy, timeout/resume behavior, or conditional merge edge case), apply the **Cross-Repo Rising-Tide Mandate** — fix it upstream in `OnixResearch/lattice` with regression tests and merge to `main` instead of falling back to Python/Bash orchestration.
