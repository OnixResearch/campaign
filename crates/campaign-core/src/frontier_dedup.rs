//! Content-addressed frontier scheduler deduplication by canonical `BLAKE3` `tree_id`.
//!
//! When convergent swarm branches (`Path A` and `Path B`) collide on the same canonical
//! `BLAKE3` `tree_id` after floating canonicalization (`rustfmt` + `egglog`), this module
//! merges the frontier candidate nodes so downstream `Cargo` test and `ChaosControl` KVM
//! budgets are charged and executed once while preserving all contributing `choregraph`
//! lineage identifiers for audit and credit attribution.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::identity::DIGEST_LENGTH;

/// Expected length in characters of a canonical lowercase hexadecimal `BLAKE3` digest.
pub const CANONICAL_TREE_HEX_LEN: usize = DIGEST_LENGTH * 2;

const CAS_BINDING_DOMAIN: &[u8] = b"campaign.frontier.cas_binding.v1";
const CANONICALIZER_PIPELINE_DOMAIN: &[u8] = b"campaign.frontier.canonicalizer_pipeline.v1";
const CHOREGRAPH_LINEAGE_NODE_DOMAIN: &[u8] = b"choregraph.history.canonical_lineage_node.v1";

/// Fail-closed errors for content-addressed frontier deduplication.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FrontierDedupError {
    /// A digest field was not a 64-character lowercase hexadecimal `BLAKE3` digest.
    MalformedDigest {
        /// Name of the malformed digest field.
        field: &'static str,
    },
    /// A required identifier field was empty.
    EmptyIdentifier {
        /// Name of the empty identifier field.
        field: &'static str,
    },
    /// No floating canonicalization stages were supplied.
    MissingCanonicalizationProvenance,
    /// The claimed `canonical_binding_digest` did not match the recomputed `BLAKE3` binding
    /// over `(pre_canonical_tree_id, canonicalizer_digest, canonical_tree_id)`.
    TamperedCanonicalTreeId {
        /// Claimed canonical binding digest on the candidate.
        claimed: String,
        /// Deterministically recomputed canonical binding digest.
        expected: String,
    },
    /// Arithmetic overflow occurred while accounting for budgets or counts.
    BudgetOverflow {
        /// Budget dimension or counter that overflowed.
        dimension: &'static str,
    },
    /// Scheduling a new canonical tree execution would exceed the configured budget ceiling.
    BudgetExhausted {
        /// Budget dimension that would be exceeded.
        dimension: &'static str,
        /// Units required by the candidate.
        required: u64,
        /// Units remaining before scheduling this candidate.
        remaining: u64,
    },
    /// The same `choregraph` lineage identifier was submitted more than once.
    DuplicateLineage {
        /// Already-admitted lineage identifier.
        lineage_id: String,
    },
    /// A convergent candidate collided on `canonical_tree_id` but declared an inconsistent
    /// downstream evaluation cost profile.
    CostProfileMismatch {
        /// Canonical `tree_id` where the cost mismatch occurred.
        canonical_tree_id: String,
        /// Primary candidate's `Cargo` test budget units.
        expected_cargo_test_units: u64,
        /// Convergent candidate's observed `Cargo` test budget units.
        observed_cargo_test_units: u64,
        /// Primary candidate's `ChaosControl` KVM replay budget units.
        expected_kvm_replay_units: u64,
        /// Convergent candidate's observed `ChaosControl` KVM replay budget units.
        observed_kvm_replay_units: u64,
    },
}

impl fmt::Display for FrontierDedupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedDigest { field } => {
                write!(f, "malformed 64-hex lowercase BLAKE3 digest in `{field}`")
            }
            Self::EmptyIdentifier { field } => {
                write!(f, "required identifier `{field}` must not be empty")
            }
            Self::MissingCanonicalizationProvenance => {
                write!(f, "missing floating canonicalization stages")
            }
            Self::TamperedCanonicalTreeId { claimed, expected } => {
                write!(
                    f,
                    "canonical tree binding mismatch: claimed {claimed}, expected {expected}"
                )
            }
            Self::BudgetOverflow { dimension } => {
                write!(f, "budget arithmetic overflow in `{dimension}`")
            }
            Self::BudgetExhausted {
                dimension,
                required,
                remaining,
            } => write!(
                f,
                "budget exhausted in `{dimension}`: required {required}, remaining {remaining}"
            ),
            Self::DuplicateLineage { lineage_id } => {
                write!(f, "duplicate lineage submission `{lineage_id}`")
            }
            Self::CostProfileMismatch {
                canonical_tree_id,
                expected_cargo_test_units,
                observed_cargo_test_units,
                expected_kvm_replay_units,
                observed_kvm_replay_units,
            } => write!(
                f,
                "cost profile mismatch on `{canonical_tree_id}`: expected ({expected_cargo_test_units}, {expected_kvm_replay_units}), observed ({observed_cargo_test_units}, {observed_kvm_replay_units})"
            ),
        }
    }
}

/// Validates that `value` is an exact 64-character lowercase hexadecimal `BLAKE3` digest.
///
/// # Errors
///
/// Returns [`FrontierDedupError::MalformedDigest`] if `value` is not 64 lowercase hex characters.
pub fn validate_blake3_hex(value: &str, field: &'static str) -> Result<(), FrontierDedupError> {
    if value.len() != CANONICAL_TREE_HEX_LEN {
        return Err(FrontierDedupError::MalformedDigest { field });
    }
    if !value
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(FrontierDedupError::MalformedDigest { field });
    }
    Ok(())
}

/// Encodes 32 `BLAKE3` digest bytes into a 64-character lowercase hexadecimal string.
#[must_use]
pub fn blake3_hex_from_bytes(bytes: &[u8; DIGEST_LENGTH]) -> String {
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(CANONICAL_TREE_HEX_LEN);
    for &byte in bytes {
        out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// Derives a deterministic 64-hex `BLAKE3` digest committing to an ordered sequence of
/// floating canonicalization stage tuples `(stage_name, tool_digest_hex, input_tree_id, output_tree_id)`.
///
/// # Errors
///
/// Returns an error if `stages` is empty, any stage name is empty, or any digest is malformed.
pub fn derive_canonicalizer_pipeline_digest(
    stages: &[(&str, &str, &str, &str)],
) -> Result<String, FrontierDedupError> {
    if stages.is_empty() {
        return Err(FrontierDedupError::MissingCanonicalizationProvenance);
    }
    let mut hasher = blake3::Hasher::new();
    update_framed_bytes(&mut hasher, CANONICALIZER_PIPELINE_DOMAIN);
    let stage_len = u64::try_from(stages.len()).map_err(|_| FrontierDedupError::BudgetOverflow {
        dimension: "canonicalization_stages",
    })?;
    hasher.update(&stage_len.to_le_bytes());
    for &(stage_name, tool_digest_hex, input_tree_id, output_tree_id) in stages {
        if stage_name.is_empty() {
            return Err(FrontierDedupError::EmptyIdentifier {
                field: "stage_name",
            });
        }
        validate_blake3_hex(tool_digest_hex, "tool_digest_hex")?;
        validate_blake3_hex(input_tree_id, "input_tree_id")?;
        validate_blake3_hex(output_tree_id, "output_tree_id")?;
        update_framed_bytes(&mut hasher, stage_name.as_bytes());
        update_framed_bytes(&mut hasher, tool_digest_hex.as_bytes());
        update_framed_bytes(&mut hasher, input_tree_id.as_bytes());
        update_framed_bytes(&mut hasher, output_tree_id.as_bytes());
    }
    Ok(blake3_hex_from_bytes(hasher.finalize().as_bytes()))
}

/// Wire-identical `BLAKE3` lineage node digest matching
/// `choregraph_history::canonical_lineage::CanonicalLineageNodeV1::compute_lineage_id`.
///
/// # Errors
///
/// Fails closed if `stages` is empty, any required identifier is empty, or any digest is malformed.
#[allow(clippy::too_many_arguments)]
pub fn derive_choregraph_lineage_digest(
    agent_id: &str,
    base_tree_id: &str,
    parent_lineage_ids: &[String],
    fod_derivation_id: &str,
    pre_canonical_tree_id: &str,
    stages: &[(&str, &str, &str, &str)],
    canonical_tree_id: &str,
    history_event_bytes: Option<[u8; DIGEST_LENGTH]>,
) -> Result<String, FrontierDedupError> {
    if agent_id.is_empty() {
        return Err(FrontierDedupError::EmptyIdentifier { field: "agent_id" });
    }
    validate_blake3_hex(base_tree_id, "base_tree_id")?;
    validate_blake3_hex(fod_derivation_id, "fod_derivation_id")?;
    validate_blake3_hex(pre_canonical_tree_id, "pre_canonical_tree_id")?;
    validate_blake3_hex(canonical_tree_id, "canonical_tree_id")?;
    if stages.is_empty() {
        return Err(FrontierDedupError::MissingCanonicalizationProvenance);
    }

    let mut sorted_parents: Vec<&str> = parent_lineage_ids.iter().map(String::as_str).collect();
    sorted_parents.sort_unstable();
    for parent in &sorted_parents {
        validate_blake3_hex(parent, "parent_lineage_ids")?;
    }

    let mut hasher = blake3::Hasher::new();
    update_framed_bytes(&mut hasher, CHOREGRAPH_LINEAGE_NODE_DOMAIN);
    update_framed_bytes(&mut hasher, agent_id.as_bytes());
    update_framed_bytes(&mut hasher, base_tree_id.as_bytes());
    let parent_len =
        u64::try_from(sorted_parents.len()).map_err(|_| FrontierDedupError::BudgetOverflow {
            dimension: "parent_lineage_ids",
        })?;
    hasher.update(&parent_len.to_le_bytes());
    for parent in &sorted_parents {
        update_framed_bytes(&mut hasher, parent.as_bytes());
    }
    update_framed_bytes(&mut hasher, fod_derivation_id.as_bytes());
    update_framed_bytes(&mut hasher, pre_canonical_tree_id.as_bytes());
    let stage_len = u64::try_from(stages.len()).map_err(|_| FrontierDedupError::BudgetOverflow {
        dimension: "canonicalization_stages",
    })?;
    hasher.update(&stage_len.to_le_bytes());
    for &(stage_name, tool_digest_hex, input_tree_id, output_tree_id) in stages {
        if stage_name.is_empty() {
            return Err(FrontierDedupError::EmptyIdentifier {
                field: "stage_name",
            });
        }
        validate_blake3_hex(tool_digest_hex, "tool_digest_hex")?;
        validate_blake3_hex(input_tree_id, "input_tree_id")?;
        validate_blake3_hex(output_tree_id, "output_tree_id")?;
        update_framed_bytes(&mut hasher, stage_name.as_bytes());
        update_framed_bytes(&mut hasher, tool_digest_hex.as_bytes());
        update_framed_bytes(&mut hasher, input_tree_id.as_bytes());
        update_framed_bytes(&mut hasher, output_tree_id.as_bytes());
    }
    update_framed_bytes(&mut hasher, canonical_tree_id.as_bytes());
    match history_event_bytes {
        Some(bytes) => {
            hasher.update(&[1]);
            hasher.update(&bytes);
        }
        None => {
            hasher.update(&[0]);
        }
    }
    Ok(blake3_hex_from_bytes(hasher.finalize().as_bytes()))
}

/// Downstream evaluation cost profile for one canonical `tree_id`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrontierEvaluationCost {
    /// Budget units charged for running downstream `Cargo` test suites.
    pub cargo_test_units: u64,
    /// Budget units charged for running downstream `ChaosControl` single-vCPU KVM replay.
    pub kvm_replay_units: u64,
}

impl FrontierEvaluationCost {
    /// Returns the checked sum of `Cargo` test and `ChaosControl` KVM budget units.
    ///
    /// # Errors
    ///
    /// Returns [`FrontierDedupError::BudgetOverflow`] if the sum overflows `u64`.
    pub fn total_units(self) -> Result<u64, FrontierDedupError> {
        self.cargo_test_units
            .checked_add(self.kvm_replay_units)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "total_evaluation_cost",
            })
    }
}

/// Configured budget ceilings for the content-addressed frontier scheduler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrontierBudgetLimit {
    /// Maximum `Cargo` test budget units available to schedule.
    pub max_cargo_test_units: u64,
    /// Maximum `ChaosControl` KVM replay budget units available to schedule.
    pub max_kvm_replay_units: u64,
}

/// Cumulative budget and deduplication savings accounting for [`FrontierDedupIndex`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrontierBudgetAccounting {
    /// Configured `Cargo` test budget ceiling.
    pub max_cargo_test_units: u64,
    /// Configured `ChaosControl` KVM replay budget ceiling.
    pub max_kvm_replay_units: u64,
    /// Total `Cargo` test units actually charged for unique canonical executions.
    pub charged_cargo_test_units: u64,
    /// Total `ChaosControl` KVM replay units actually charged for unique canonical executions.
    pub charged_kvm_replay_units: u64,
    /// Total `Cargo` test units saved via canonical `tree_id` deduplication.
    pub saved_cargo_test_units: u64,
    /// Total `ChaosControl` KVM replay units saved via canonical `tree_id` deduplication.
    pub saved_kvm_replay_units: u64,
    /// Number of unique canonical trees scheduled for execution (`ExecuteOnce`).
    pub executions_scheduled: u64,
    /// Number of convergent candidate submissions deduplicated (`DeduplicatedHit`).
    pub deduplicated_hits: u64,
}

impl FrontierBudgetAccounting {
    /// Creates fresh accounting initialized to zero spend and zero savings under `limit`.
    #[must_use]
    pub const fn new(limit: FrontierBudgetLimit) -> Self {
        Self {
            max_cargo_test_units: limit.max_cargo_test_units,
            max_kvm_replay_units: limit.max_kvm_replay_units,
            charged_cargo_test_units: 0,
            charged_kvm_replay_units: 0,
            saved_cargo_test_units: 0,
            saved_kvm_replay_units: 0,
            executions_scheduled: 0,
            deduplicated_hits: 0,
        }
    }

    /// Remaining `Cargo` test budget units.
    #[must_use]
    pub const fn remaining_cargo_test_units(&self) -> u64 {
        self.max_cargo_test_units
            .saturating_sub(self.charged_cargo_test_units)
    }

    /// Remaining `ChaosControl` KVM replay budget units.
    #[must_use]
    pub const fn remaining_kvm_replay_units(&self) -> u64 {
        self.max_kvm_replay_units
            .saturating_sub(self.charged_kvm_replay_units)
    }

    /// Checked sum of charged `Cargo` test and KVM units.
    ///
    /// # Errors
    ///
    /// Returns [`FrontierDedupError::BudgetOverflow`] on `u64` overflow.
    pub fn total_charged_units(&self) -> Result<u64, FrontierDedupError> {
        self.charged_cargo_test_units
            .checked_add(self.charged_kvm_replay_units)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "total_charged_units",
            })
    }

    /// Checked sum of saved `Cargo` test and KVM units from deduplicated collisions.
    ///
    /// # Errors
    ///
    /// Returns [`FrontierDedupError::BudgetOverflow`] on `u64` overflow.
    pub fn total_saved_units(&self) -> Result<u64, FrontierDedupError> {
        self.saved_cargo_test_units
            .checked_add(self.saved_kvm_replay_units)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "total_saved_units",
            })
    }

    /// Checked total number of submitted candidates (`executions_scheduled + deduplicated_hits`).
    ///
    /// # Errors
    ///
    /// Returns [`FrontierDedupError::BudgetOverflow`] on `u64` overflow.
    pub fn total_candidates_processed(&self) -> Result<u64, FrontierDedupError> {
        self.executions_scheduled
            .checked_add(self.deduplicated_hits)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "total_candidates_processed",
            })
    }
}

/// Parameters for constructing a validated [`FrontierCasCandidate`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontierCasCandidateSpec {
    /// Immutable 64-hex `choregraph` lineage identifier for this candidate path.
    pub lineage_id: String,
    /// Non-empty agent identifier credited for this candidate path.
    pub agent_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the base repository tree.
    pub base_tree_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the FOD derivation step.
    pub fod_derivation_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the pre-canonical tree produced by the FOD.
    pub pre_canonical_tree_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the floating canonicalizer pipeline.
    pub canonicalizer_digest: String,
    /// Lowercase 64-hex `BLAKE3` digest of the final canonicalized `tree_id`.
    pub canonical_tree_id: String,
    /// Downstream `Cargo` test and `ChaosControl` KVM evaluation cost profile.
    pub evaluation_cost: FrontierEvaluationCost,
}

/// Content-addressed frontier candidate node bound to a canonical `BLAKE3` `tree_id`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontierCasCandidate {
    /// Immutable 64-hex `choregraph` lineage identifier.
    pub lineage_id: String,
    /// Non-empty agent identifier credited for this path.
    pub agent_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the base tree.
    pub base_tree_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the FOD derivation step.
    pub fod_derivation_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the pre-canonical tree.
    pub pre_canonical_tree_id: String,
    /// Lowercase 64-hex `BLAKE3` digest committing to the canonicalizer stages.
    pub canonicalizer_digest: String,
    /// Lowercase 64-hex `BLAKE3` digest of the canonicalized tree (the CAS dedup key).
    pub canonical_tree_id: String,
    /// Tamper-evident `BLAKE3` binding over `(pre_canonical_tree_id, canonicalizer_digest, canonical_tree_id)`.
    pub canonical_binding_digest: String,
    /// Downstream evaluation budget profile for this candidate.
    pub evaluation_cost: FrontierEvaluationCost,
}

impl FrontierCasCandidate {
    /// Derives the tamper-evident `BLAKE3` binding tying a pre-canonical tree and
    /// canonicalizer pipeline digest to the resulting `canonical_tree_id`.
    ///
    /// # Errors
    ///
    /// Fails closed if any digest argument is not a 64-hex lowercase `BLAKE3` digest.
    pub fn derive_canonical_binding_digest(
        pre_canonical_tree_id: &str,
        canonicalizer_digest: &str,
        canonical_tree_id: &str,
    ) -> Result<String, FrontierDedupError> {
        validate_blake3_hex(pre_canonical_tree_id, "pre_canonical_tree_id")?;
        validate_blake3_hex(canonicalizer_digest, "canonicalizer_digest")?;
        validate_blake3_hex(canonical_tree_id, "canonical_tree_id")?;
        let mut hasher = blake3::Hasher::new();
        update_framed_bytes(&mut hasher, CAS_BINDING_DOMAIN);
        update_framed_bytes(&mut hasher, pre_canonical_tree_id.as_bytes());
        update_framed_bytes(&mut hasher, canonicalizer_digest.as_bytes());
        update_framed_bytes(&mut hasher, canonical_tree_id.as_bytes());
        Ok(blake3_hex_from_bytes(hasher.finalize().as_bytes()))
    }

    /// Constructs and validates a [`FrontierCasCandidate`] from a specification.
    ///
    /// # Errors
    ///
    /// Fails closed on empty identifiers, malformed digests, or cost overflow.
    pub fn from_spec(spec: FrontierCasCandidateSpec) -> Result<Self, FrontierDedupError> {
        let canonical_binding_digest = Self::derive_canonical_binding_digest(
            &spec.pre_canonical_tree_id,
            &spec.canonicalizer_digest,
            &spec.canonical_tree_id,
        )?;
        let candidate = Self {
            lineage_id: spec.lineage_id,
            agent_id: spec.agent_id,
            base_tree_id: spec.base_tree_id,
            fod_derivation_id: spec.fod_derivation_id,
            pre_canonical_tree_id: spec.pre_canonical_tree_id,
            canonicalizer_digest: spec.canonicalizer_digest,
            canonical_tree_id: spec.canonical_tree_id,
            canonical_binding_digest,
            evaluation_cost: spec.evaluation_cost,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    /// Validates all digests, identifiers, cost arithmetic, and tamper-evident canonical
    /// tree binding.
    ///
    /// # Errors
    ///
    /// Fails closed on any malformed field, cost overflow, or tampered `canonical_tree_id`.
    pub fn validate(&self) -> Result<(), FrontierDedupError> {
        if self.agent_id.is_empty() {
            return Err(FrontierDedupError::EmptyIdentifier { field: "agent_id" });
        }
        validate_blake3_hex(&self.lineage_id, "lineage_id")?;
        validate_blake3_hex(&self.base_tree_id, "base_tree_id")?;
        validate_blake3_hex(&self.fod_derivation_id, "fod_derivation_id")?;
        validate_blake3_hex(&self.pre_canonical_tree_id, "pre_canonical_tree_id")?;
        validate_blake3_hex(&self.canonicalizer_digest, "canonicalizer_digest")?;
        validate_blake3_hex(&self.canonical_tree_id, "canonical_tree_id")?;
        validate_blake3_hex(&self.canonical_binding_digest, "canonical_binding_digest")?;
        let _ = self.evaluation_cost.total_units()?;

        let expected = Self::derive_canonical_binding_digest(
            &self.pre_canonical_tree_id,
            &self.canonicalizer_digest,
            &self.canonical_tree_id,
        )?;
        if self.canonical_binding_digest != expected {
            return Err(FrontierDedupError::TamperedCanonicalTreeId {
                claimed: self.canonical_binding_digest.clone(),
                expected,
            });
        }
        Ok(())
    }
}

/// Scheduling decision emitted by [`FrontierDedupIndex`] for an admitted candidate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FrontierDedupDecision {
    /// First time this canonical `tree_id` entered the frontier; downstream evaluation
    /// budgets were charged once and scheduled under `primary_lineage`.
    ExecuteOnce {
        /// Canonical `BLAKE3` `tree_id` to evaluate downstream.
        canonical_tree_id: String,
        /// Primary `choregraph` lineage identifier that triggered execution.
        primary_lineage: String,
    },
    /// Candidate collided with an already-scheduled canonical `tree_id`; downstream
    /// budgets were NOT charged again, and all contributing lineages remain retained.
    DeduplicatedHit {
        /// Canonical `BLAKE3` `tree_id` matched in the frontier index.
        canonical_tree_id: String,
        /// Primary `choregraph` lineage identifier owning the single execution.
        primary_lineage: String,
        /// Ordered list of all merged `choregraph` lineage identifiers credited on this tree.
        merged_lineages: Vec<String>,
    },
}

/// Merged frontier state for one unique canonical `BLAKE3` `tree_id`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergedFrontierEntry {
    /// Canonical `BLAKE3` `tree_id` key.
    pub canonical_tree_id: String,
    /// First-admitted `choregraph` lineage identifier that owns the single execution.
    pub primary_lineage: String,
    /// All contributing `choregraph` lineage identifiers in admission order.
    pub merged_lineages: Vec<String>,
    /// Agent identifiers corresponding to `merged_lineages` in admission order.
    pub contributing_agents: Vec<String>,
    /// Downstream evaluation cost charged once for this canonical tree.
    pub charged_cost: FrontierEvaluationCost,
    /// Number of convergent submissions merged onto this entry after the primary admission.
    pub dedup_hit_count: u64,
}

/// Content-addressed frontier deduplication scheduler and budget ledger.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontierDedupIndex {
    entries: BTreeMap<String, MergedFrontierEntry>,
    lineage_to_tree: BTreeMap<String, String>,
    accounting: FrontierBudgetAccounting,
}

impl FrontierDedupIndex {
    /// Creates an empty content-addressed frontier deduplication index with the given budget ceiling.
    #[must_use]
    pub const fn new(limit: FrontierBudgetLimit) -> Self {
        Self {
            entries: BTreeMap::new(),
            lineage_to_tree: BTreeMap::new(),
            accounting: FrontierBudgetAccounting::new(limit),
        }
    }

    /// Admits a validated [`FrontierCasCandidate`] into the content-addressed frontier.
    ///
    /// - If `candidate.canonical_tree_id` has not been seen, charges its downstream `Cargo` test
    ///   and `ChaosControl` KVM budget once and returns [`FrontierDedupDecision::ExecuteOnce`].
    /// - If `candidate.canonical_tree_id` collides with an existing frontier node, merges the
    ///   lineage into the existing node without re-charging budget, records the budget savings,
    ///   and returns [`FrontierDedupDecision::DeduplicatedHit`].
    ///
    /// # Errors
    ///
    /// Fails closed without mutating state on malformed/tampered candidate digests, duplicate
    /// lineage submission, inconsistent cost profiles on collision, budget overflow, or budget
    /// exhaustion.
    pub fn admit_candidate(
        &mut self,
        candidate: FrontierCasCandidate,
    ) -> Result<FrontierDedupDecision, FrontierDedupError> {
        candidate.validate()?;
        if self.lineage_to_tree.contains_key(&candidate.lineage_id) {
            return Err(FrontierDedupError::DuplicateLineage {
                lineage_id: candidate.lineage_id,
            });
        }
        if self.entries.contains_key(&candidate.canonical_tree_id) {
            self.admit_deduplicated_hit(candidate)
        } else {
            self.admit_new_execution(candidate)
        }
    }

    fn admit_deduplicated_hit(
        &mut self,
        candidate: FrontierCasCandidate,
    ) -> Result<FrontierDedupDecision, FrontierDedupError> {
        let Some(existing) = self.entries.get(&candidate.canonical_tree_id) else {
            return Err(FrontierDedupError::DuplicateLineage {
                lineage_id: candidate.lineage_id,
            });
        };
        if existing.charged_cost != candidate.evaluation_cost {
            return Err(FrontierDedupError::CostProfileMismatch {
                canonical_tree_id: candidate.canonical_tree_id,
                expected_cargo_test_units: existing.charged_cost.cargo_test_units,
                observed_cargo_test_units: candidate.evaluation_cost.cargo_test_units,
                expected_kvm_replay_units: existing.charged_cost.kvm_replay_units,
                observed_kvm_replay_units: candidate.evaluation_cost.kvm_replay_units,
            });
        }

        let next_saved_cargo = self
            .accounting
            .saved_cargo_test_units
            .checked_add(candidate.evaluation_cost.cargo_test_units)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "saved_cargo_test_units",
            })?;
        let next_saved_kvm = self
            .accounting
            .saved_kvm_replay_units
            .checked_add(candidate.evaluation_cost.kvm_replay_units)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "saved_kvm_replay_units",
            })?;
        let next_dedup_hits = self
            .accounting
            .deduplicated_hits
            .checked_add(1)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "deduplicated_hits",
            })?;
        let next_entry_hits =
            existing
                .dedup_hit_count
                .checked_add(1)
                .ok_or(FrontierDedupError::BudgetOverflow {
                    dimension: "entry_dedup_hit_count",
                })?;

        let _ = next_saved_cargo
            .checked_add(next_saved_kvm)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "total_saved_units",
            })?;

        self.accounting.saved_cargo_test_units = next_saved_cargo;
        self.accounting.saved_kvm_replay_units = next_saved_kvm;
        self.accounting.deduplicated_hits = next_dedup_hits;

        let canonical_tree_id = candidate.canonical_tree_id;
        let lineage_id = candidate.lineage_id;
        let agent_id = candidate.agent_id;

        self.lineage_to_tree
            .insert(lineage_id.clone(), canonical_tree_id.clone());

        let Some(entry) = self.entries.get_mut(&canonical_tree_id) else {
            return Err(FrontierDedupError::DuplicateLineage { lineage_id });
        };
        entry.merged_lineages.push(lineage_id);
        entry.contributing_agents.push(agent_id);
        entry.dedup_hit_count = next_entry_hits;

        Ok(FrontierDedupDecision::DeduplicatedHit {
            canonical_tree_id,
            primary_lineage: entry.primary_lineage.clone(),
            merged_lineages: entry.merged_lineages.clone(),
        })
    }

    fn admit_new_execution(
        &mut self,
        candidate: FrontierCasCandidate,
    ) -> Result<FrontierDedupDecision, FrontierDedupError> {
        let next_charged_cargo = self
            .accounting
            .charged_cargo_test_units
            .checked_add(candidate.evaluation_cost.cargo_test_units)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "charged_cargo_test_units",
            })?;
        let next_charged_kvm = self
            .accounting
            .charged_kvm_replay_units
            .checked_add(candidate.evaluation_cost.kvm_replay_units)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "charged_kvm_replay_units",
            })?;

        if next_charged_cargo > self.accounting.max_cargo_test_units {
            return Err(FrontierDedupError::BudgetExhausted {
                dimension: "cargo_test_units",
                required: candidate.evaluation_cost.cargo_test_units,
                remaining: self.accounting.remaining_cargo_test_units(),
            });
        }
        if next_charged_kvm > self.accounting.max_kvm_replay_units {
            return Err(FrontierDedupError::BudgetExhausted {
                dimension: "kvm_replay_units",
                required: candidate.evaluation_cost.kvm_replay_units,
                remaining: self.accounting.remaining_kvm_replay_units(),
            });
        }

        let next_scheduled = self
            .accounting
            .executions_scheduled
            .checked_add(1)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "executions_scheduled",
            })?;
        let _ = next_charged_cargo
            .checked_add(next_charged_kvm)
            .ok_or(FrontierDedupError::BudgetOverflow {
                dimension: "total_charged_units",
            })?;

        self.accounting.charged_cargo_test_units = next_charged_cargo;
        self.accounting.charged_kvm_replay_units = next_charged_kvm;
        self.accounting.executions_scheduled = next_scheduled;

        let canonical_tree_id = candidate.canonical_tree_id;
        let primary_lineage = candidate.lineage_id;

        self.lineage_to_tree
            .insert(primary_lineage.clone(), canonical_tree_id.clone());
        self.entries.insert(
            canonical_tree_id.clone(),
            MergedFrontierEntry {
                canonical_tree_id: canonical_tree_id.clone(),
                primary_lineage: primary_lineage.clone(),
                merged_lineages: alloc::vec![primary_lineage.clone()],
                contributing_agents: alloc::vec![candidate.agent_id],
                charged_cost: candidate.evaluation_cost,
                dedup_hit_count: 0,
            },
        );

        Ok(FrontierDedupDecision::ExecuteOnce {
            canonical_tree_id,
            primary_lineage,
        })
    }

    /// Returns the current budget and savings accounting snapshot.
    #[must_use]
    pub const fn accounting(&self) -> &FrontierBudgetAccounting {
        &self.accounting
    }

    /// Looks up the merged frontier entry for `canonical_tree_id`.
    #[must_use]
    pub fn entry(&self, canonical_tree_id: &str) -> Option<&MergedFrontierEntry> {
        self.entries.get(canonical_tree_id)
    }

    /// Looks up the canonical `tree_id` bound to a previously admitted `lineage_id`.
    #[must_use]
    pub fn tree_for_lineage(&self, lineage_id: &str) -> Option<&str> {
        self.lineage_to_tree.get(lineage_id).map(String::as_str)
    }

    /// Returns all merged `choregraph` lineage identifiers credited to `canonical_tree_id`.
    #[must_use]
    pub fn merged_lineages_for(&self, canonical_tree_id: &str) -> &[String] {
        self.entries
            .get(canonical_tree_id)
            .map_or(&[], |entry| entry.merged_lineages.as_slice())
    }

    /// Number of unique canonical `tree_id`s scheduled for execution.
    #[must_use]
    pub fn unique_tree_count(&self) -> usize {
        self.entries.len()
    }

    /// Total number of distinct `choregraph` lineages admitted across all canonical trees.
    #[must_use]
    pub fn total_lineage_count(&self) -> usize {
        self.lineage_to_tree.len()
    }
}

fn update_framed_bytes(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    hasher.update(&len.to_le_bytes());
    hasher.update(bytes);
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn test_hex(label: &str) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"test.campaign.frontier_dedup:");
        hasher.update(label.as_bytes());
        blake3_hex_from_bytes(hasher.finalize().as_bytes())
    }

    fn make_candidate(
        lineage_label: &str,
        agent: &str,
        pre_label: &str,
        canon_label: &str,
        cost: FrontierEvaluationCost,
    ) -> Result<FrontierCasCandidate, FrontierDedupError> {
        FrontierCasCandidate::from_spec(FrontierCasCandidateSpec {
            lineage_id: test_hex(lineage_label),
            agent_id: String::from(agent),
            base_tree_id: test_hex("base_tree"),
            fod_derivation_id: test_hex(lineage_label),
            pre_canonical_tree_id: test_hex(pre_label),
            canonicalizer_digest: test_hex("rustfmt+egglog"),
            canonical_tree_id: test_hex(canon_label),
            evaluation_cost: cost,
        })
    }

    #[test]
    fn convergent_swarm_paths_execute_once_and_credit_both_lineages()
    -> Result<(), FrontierDedupError> {
        let cost = FrontierEvaluationCost {
            cargo_test_units: 120,
            kvm_replay_units: 450,
        };
        let mut index = FrontierDedupIndex::new(FrontierBudgetLimit {
            max_cargo_test_units: 200,
            max_kvm_replay_units: 600,
        });

        let cand_a = make_candidate("path_a", "agent-alpha", "pre_a", "tree_x", cost)?;
        let cand_b = make_candidate("path_b", "agent-beta", "pre_b", "tree_x", cost)?;
        let lineage_a = cand_a.lineage_id.clone();
        let lineage_b = cand_b.lineage_id.clone();
        let tree_x = cand_a.canonical_tree_id.clone();

        let decision_a = index.admit_candidate(cand_a)?;
        assert_eq!(
            decision_a,
            FrontierDedupDecision::ExecuteOnce {
                canonical_tree_id: tree_x.clone(),
                primary_lineage: lineage_a.clone(),
            }
        );

        // Even though remaining budget is only (80, 150) < (120, 450), Path B collides on
        // canonical tree_X and succeeds as a zero-cost deduplicated hit while crediting both.
        let decision_b = index.admit_candidate(cand_b)?;
        assert_eq!(
            decision_b,
            FrontierDedupDecision::DeduplicatedHit {
                canonical_tree_id: tree_x.clone(),
                primary_lineage: lineage_a.clone(),
                merged_lineages: vec![lineage_a.clone(), lineage_b.clone()],
            }
        );

        assert_eq!(index.unique_tree_count(), 1);
        assert_eq!(index.total_lineage_count(), 2);
        assert_eq!(index.merged_lineages_for(&tree_x), &[lineage_a, lineage_b]);

        let acct = index.accounting();
        assert_eq!(acct.executions_scheduled, 1);
        assert_eq!(acct.deduplicated_hits, 1);
        assert_eq!(acct.charged_cargo_test_units, 120);
        assert_eq!(acct.charged_kvm_replay_units, 450);
        assert_eq!(acct.saved_cargo_test_units, 120);
        assert_eq!(acct.saved_kvm_replay_units, 450);
        assert_eq!(acct.total_charged_units()?, 570);
        assert_eq!(acct.total_saved_units()?, 570);
        assert_eq!(acct.total_candidates_processed()?, 2);
        Ok(())
    }

    #[test]
    fn distinct_tree_ids_execute_independently_and_account_savings_accurately()
    -> Result<(), FrontierDedupError> {
        let cost = FrontierEvaluationCost {
            cargo_test_units: 50,
            kvm_replay_units: 100,
        };
        let mut index = FrontierDedupIndex::new(FrontierBudgetLimit {
            max_cargo_test_units: 500,
            max_kvm_replay_units: 500,
        });

        let first_tree_primary = make_candidate("x1", "agent-1", "pre_x1", "tree_x", cost)?;
        let second_tree_primary = make_candidate("y1", "agent-2", "pre_y1", "tree_y", cost)?;
        let first_tree_peer_one = make_candidate("x2", "agent-3", "pre_x2", "tree_x", cost)?;
        let first_tree_peer_two = make_candidate("x3", "agent-4", "pre_x3", "tree_x", cost)?;

        assert!(matches!(
            index.admit_candidate(first_tree_primary)?,
            FrontierDedupDecision::ExecuteOnce { .. }
        ));
        assert!(matches!(
            index.admit_candidate(second_tree_primary)?,
            FrontierDedupDecision::ExecuteOnce { .. }
        ));
        assert!(matches!(
            index.admit_candidate(first_tree_peer_one)?,
            FrontierDedupDecision::DeduplicatedHit { .. }
        ));
        assert!(matches!(
            index.admit_candidate(first_tree_peer_two)?,
            FrontierDedupDecision::DeduplicatedHit { .. }
        ));

        let acct = index.accounting();
        assert_eq!(index.unique_tree_count(), 2);
        assert_eq!(index.total_lineage_count(), 4);
        assert_eq!(acct.executions_scheduled, 2);
        assert_eq!(acct.deduplicated_hits, 2);
        assert_eq!(acct.charged_cargo_test_units, 100);
        assert_eq!(acct.charged_kvm_replay_units, 200);
        assert_eq!(acct.saved_cargo_test_units, 100);
        assert_eq!(acct.saved_kvm_replay_units, 200);
        assert_eq!(acct.remaining_cargo_test_units(), 400);
        assert_eq!(acct.remaining_kvm_replay_units(), 300);
        Ok(())
    }

    #[test]
    fn fail_closed_on_budget_overflow_exhaustion_and_tampered_canonical_tree_id()
    -> Result<(), FrontierDedupError> {
        // 1. Tampered canonical_tree_id breaks canonical_binding_digest verification.
        let mut tampered = make_candidate(
            "path_tamper",
            "agent-t",
            "pre_t",
            "tree_legit",
            FrontierEvaluationCost {
                cargo_test_units: 10,
                kvm_replay_units: 20,
            },
        )?;
        tampered.canonical_tree_id = test_hex("tree_forged");
        let mut index = FrontierDedupIndex::new(FrontierBudgetLimit {
            max_cargo_test_units: 100,
            max_kvm_replay_units: 100,
        });
        assert!(matches!(
            index.admit_candidate(tampered),
            Err(FrontierDedupError::TamperedCanonicalTreeId { .. })
        ));
        assert_eq!(index.unique_tree_count(), 0);

        // 2. Budget overflow in evaluation cost fails closed.
        let overflow_cand = make_candidate(
            "path_overflow",
            "agent-o",
            "pre_o",
            "tree_o",
            FrontierEvaluationCost {
                cargo_test_units: u64::MAX,
                kvm_replay_units: 1,
            },
        );
        assert_eq!(
            overflow_cand,
            Err(FrontierDedupError::BudgetOverflow {
                dimension: "total_evaluation_cost",
            })
        );

        // 3. Budget overflow in accumulated charged units fails closed.
        let mut huge_index = FrontierDedupIndex::new(FrontierBudgetLimit {
            max_cargo_test_units: u64::MAX,
            max_kvm_replay_units: u64::MAX,
        });
        let big_a = make_candidate(
            "big_a",
            "agent-big-a",
            "pre_big_a",
            "tree_big_a",
            FrontierEvaluationCost {
                cargo_test_units: u64::MAX - 10,
                kvm_replay_units: 5,
            },
        )?;
        let big_b = make_candidate(
            "big_b",
            "agent-big-b",
            "pre_big_b",
            "tree_big_b",
            FrontierEvaluationCost {
                cargo_test_units: 20,
                kvm_replay_units: 5,
            },
        )?;
        assert!(huge_index.admit_candidate(big_a).is_ok());
        assert_eq!(
            huge_index.admit_candidate(big_b),
            Err(FrontierDedupError::BudgetOverflow {
                dimension: "charged_cargo_test_units",
            })
        );

        // 4. Budget exhaustion fails closed without mutating state.
        let mut tight_index = FrontierDedupIndex::new(FrontierBudgetLimit {
            max_cargo_test_units: 50,
            max_kvm_replay_units: 50,
        });
        let too_expensive = make_candidate(
            "exp_a",
            "agent-exp",
            "pre_exp",
            "tree_exp",
            FrontierEvaluationCost {
                cargo_test_units: 60,
                kvm_replay_units: 10,
            },
        )?;
        assert_eq!(
            tight_index.admit_candidate(too_expensive),
            Err(FrontierDedupError::BudgetExhausted {
                dimension: "cargo_test_units",
                required: 60,
                remaining: 50,
            })
        );
        assert_eq!(tight_index.unique_tree_count(), 0);
        assert_eq!(tight_index.accounting().charged_cargo_test_units, 0);
        Ok(())
    }
}
