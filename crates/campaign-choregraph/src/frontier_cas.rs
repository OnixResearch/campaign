//! Adapter connecting immutable `choregraph` canonical lineage convergence envelopes
//! to `campaign-core`'s content-addressed frontier deduplication scheduler.
//!
//! All digest, provenance, parent-acyclicity, `HistoryGraph` membership, and budget
//! invariants fail closed without mutating scheduler state.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use campaign_core::frontier_dedup::{
    FrontierBudgetAccounting, FrontierBudgetLimit, FrontierCasCandidate, FrontierCasCandidateSpec,
    FrontierDedupDecision, FrontierDedupError, FrontierDedupIndex, FrontierEvaluationCost,
    derive_canonicalizer_pipeline_digest, derive_choregraph_lineage_digest, validate_blake3_hex,
};

/// Fail-closed errors raised by the `campaign-choregraph` CAS frontier adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FrontierCasAdapterError {
    /// Underlying `campaign-core` frontier deduplication error.
    Dedup(FrontierDedupError),
    /// Canonicalization stage chain was discontinuous at `stage_index`.
    DiscontinuousCanonicalizationChain {
        /// Zero-based stage index where the mismatch occurred.
        stage_index: usize,
        /// Expected input `tree_id` at this stage boundary.
        expected_tree_id: String,
        /// Observed input `tree_id` on the stage.
        observed_tree_id: String,
    },
    /// Final canonicalization stage output did not equal `canonical_tree_id`.
    CanonicalOutputMismatch {
        /// Claimed `canonical_tree_id` on the lineage envelope.
        claimed_canonical_tree_id: String,
        /// Final stage output `tree_id`.
        stage_output_tree_id: String,
    },
    /// Claimed `lineage_id` did not match the wire-canonical `choregraph` `BLAKE3` digest.
    LineageDigestMismatch {
        /// Claimed `lineage_id` on the envelope.
        claimed: String,
        /// Deterministically recomputed `lineage_id`.
        expected: String,
    },
    /// Duplicate parent lineage reference on the same envelope.
    DuplicateParentLineage {
        /// Duplicated parent lineage identifier.
        parent_lineage_id: String,
    },
    /// Direct or multi-hop cyclic parent lineage reference detected.
    CyclicParentLineage {
        /// Lineage identifier participating in the cycle.
        lineage_id: String,
    },
    /// Envelope referenced a `choregraph_history::EventId` absent from the provided `HistoryGraph`.
    UnknownHistoryEvent {
        /// Missing `choregraph` history event identifier.
        event_id: choregraph_history::EventId,
    },
    /// Supplied `FrontierCasCandidate` disagreed with the `choregraph` lineage envelope on
    /// lineage identity, agent attribution, or derivation digests.
    LineageEnvelopeMismatch {
        /// Field name where the envelope and candidate diverged.
        field: &'static str,
    },
    /// Supplied `FrontierCasCandidate` disagreed with the `choregraph` lineage envelope on
    /// canonical `tree_id` or canonicalization digest.
    CanonicalTreeMismatch {
        /// Canonical `tree_id` carried by the `choregraph` envelope.
        envelope_tree_id: String,
        /// Canonical `tree_id` carried by the `campaign-core` candidate.
        candidate_tree_id: String,
    },
    /// Supplied `FrontierCasCandidate` disagreed with the envelope's declared evaluation cost.
    BudgetProfileMismatch {
        /// Cost declared on the `choregraph` envelope.
        envelope_cost: FrontierEvaluationCost,
        /// Cost declared on the `campaign-core` candidate.
        candidate_cost: FrontierEvaluationCost,
    },
}

impl From<FrontierDedupError> for FrontierCasAdapterError {
    fn from(error: FrontierDedupError) -> Self {
        Self::Dedup(error)
    }
}

impl fmt::Display for FrontierCasAdapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dedup(err) => write!(f, "frontier deduplication error: {err}"),
            Self::DiscontinuousCanonicalizationChain {
                stage_index,
                expected_tree_id,
                observed_tree_id,
            } => write!(
                f,
                "canonicalization discontinuity at stage {stage_index}: expected {expected_tree_id}, observed {observed_tree_id}"
            ),
            Self::CanonicalOutputMismatch {
                claimed_canonical_tree_id,
                stage_output_tree_id,
            } => write!(
                f,
                "canonical output mismatch: claimed {claimed_canonical_tree_id}, stage emitted {stage_output_tree_id}"
            ),
            Self::LineageDigestMismatch { claimed, expected } => {
                write!(f, "lineage digest mismatch: claimed {claimed}, expected {expected}")
            }
            Self::DuplicateParentLineage { parent_lineage_id } => {
                write!(f, "duplicate parent lineage `{parent_lineage_id}`")
            }
            Self::CyclicParentLineage { lineage_id } => {
                write!(f, "cyclic parent lineage involving `{lineage_id}`")
            }
            Self::UnknownHistoryEvent { event_id } => {
                write!(f, "history event `{event_id}` not present in Choregraph graph")
            }
            Self::LineageEnvelopeMismatch { field } => {
                write!(f, "envelope/candidate mismatch in field `{field}`")
            }
            Self::CanonicalTreeMismatch {
                envelope_tree_id,
                candidate_tree_id,
            } => write!(
                f,
                "canonical tree mismatch: envelope {envelope_tree_id}, candidate {candidate_tree_id}"
            ),
            Self::BudgetProfileMismatch {
                envelope_cost,
                candidate_cost,
            } => write!(
                f,
                "budget profile mismatch: envelope ({}, {}), candidate ({}, {})",
                envelope_cost.cargo_test_units,
                envelope_cost.kvm_replay_units,
                candidate_cost.cargo_test_units,
                candidate_cost.kvm_replay_units
            ),
        }
    }
}

/// Wire-compatible representation of one floating canonicalization stage
/// (`rustfmt`, `egglog`, etc.) matching `choregraph_history::canonical_lineage::FloatingCanonicalizationStage`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct CanonicalizationStageEnvelope {
    /// Canonicalizer stage identifier (e.g. `"rustfmt"`, `"egglog"`).
    pub stage_name: String,
    /// Lowercase 64-hex `BLAKE3` digest of the pinned tool/ruleset.
    pub tool_digest_hex: String,
    /// Lowercase 64-hex `BLAKE3` digest entering this stage.
    pub input_tree_id: String,
    /// Lowercase 64-hex `BLAKE3` digest emitted by this stage.
    pub output_tree_id: String,
}

impl CanonicalizationStageEnvelope {
    /// Constructs and validates one canonicalization stage envelope.
    ///
    /// # Errors
    ///
    /// Fails closed if `stage_name` is empty or any digest is not a 64-hex lowercase `BLAKE3` digest.
    pub fn new(
        stage_name: impl Into<String>,
        tool_digest_hex: impl Into<String>,
        input_tree_id: impl Into<String>,
        output_tree_id: impl Into<String>,
    ) -> Result<Self, FrontierCasAdapterError> {
        let stage = Self {
            stage_name: stage_name.into(),
            tool_digest_hex: tool_digest_hex.into(),
            input_tree_id: input_tree_id.into(),
            output_tree_id: output_tree_id.into(),
        };
        stage.validate()?;
        Ok(stage)
    }

    /// Validates stage name and all 64-hex `BLAKE3` digests.
    ///
    /// # Errors
    ///
    /// Fails closed on empty stage name or malformed digests.
    pub fn validate(&self) -> Result<(), FrontierCasAdapterError> {
        if self.stage_name.is_empty() {
            return Err(FrontierDedupError::EmptyIdentifier {
                field: "stage_name",
            }
            .into());
        }
        validate_blake3_hex(&self.tool_digest_hex, "tool_digest_hex")?;
        validate_blake3_hex(&self.input_tree_id, "input_tree_id")?;
        validate_blake3_hex(&self.output_tree_id, "output_tree_id")?;
        Ok(())
    }

    fn as_tuple(&self) -> (&str, &str, &str, &str) {
        (
            self.stage_name.as_str(),
            self.tool_digest_hex.as_str(),
            self.input_tree_id.as_str(),
            self.output_tree_id.as_str(),
        )
    }
}

/// Draft specification for constructing a verified [`LineageConvergenceEnvelope`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineageConvergenceEnvelopeDraft {
    /// Non-empty agent or worker identifier credited for this derivation path.
    pub agent_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the base repository tree.
    pub base_tree_id: String,
    /// Parent `choregraph` lineage identifiers (empty for root derivations).
    pub parent_lineage_ids: Vec<String>,
    /// Lowercase 64-hex `BLAKE3` digest of the FOD derivation step.
    pub fod_derivation_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the raw pre-canonical tree emitted by the FOD.
    pub pre_canonical_tree_id: String,
    /// Ordered floating canonicalization stages (`rustfmt` -> `egglog`). Must be non-empty.
    pub canonicalization_stages: Vec<CanonicalizationStageEnvelope>,
    /// Lowercase 64-hex `BLAKE3` digest of the final canonicalized `tree_X`.
    pub canonical_tree_id: String,
    /// Optional admitted `choregraph_history::EventId` anchoring this lineage step.
    pub history_event_id: Option<choregraph_history::EventId>,
    /// Downstream `Cargo` test and `ChaosControl` KVM evaluation cost profile.
    pub evaluation_cost: FrontierEvaluationCost,
}

/// Immutable `choregraph` lineage convergence envelope bridging `choregraph` lineage
/// history to `campaign-core`'s CAS frontier deduplication scheduler.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LineageConvergenceEnvelope {
    /// Wire-canonical 64-hex `BLAKE3` lineage identifier matching `choregraph-history`.
    pub lineage_id: String,
    /// Non-empty agent identifier credited with this path.
    pub agent_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the base tree.
    pub base_tree_id: String,
    /// Canonical sorted unique parent lineage identifiers.
    pub parent_lineage_ids: Vec<String>,
    /// Lowercase 64-hex `BLAKE3` digest of the FOD derivation step.
    pub fod_derivation_id: String,
    /// Lowercase 64-hex `BLAKE3` digest of the pre-canonical tree.
    pub pre_canonical_tree_id: String,
    /// Non-empty ordered floating canonicalization stages.
    pub canonicalization_stages: Vec<CanonicalizationStageEnvelope>,
    /// Lowercase 64-hex `BLAKE3` digest of the final canonicalized `tree_id`.
    pub canonical_tree_id: String,
    /// Optional admitted `choregraph_history::EventId` anchoring this lineage step.
    pub history_event_id: Option<choregraph_history::EventId>,
    /// Downstream `Cargo` test and `ChaosControl` KVM evaluation cost profile.
    pub evaluation_cost: FrontierEvaluationCost,
}

impl LineageConvergenceEnvelope {
    /// Constructs and validates a [`LineageConvergenceEnvelope`], computing the wire-canonical
    /// `choregraph` `BLAKE3` `lineage_id`.
    ///
    /// # Errors
    ///
    /// Fails closed on empty identifiers, malformed digests, missing or discontinuous
    /// canonicalization stages, duplicate parents, or cost overflow.
    pub fn from_draft(
        mut draft: LineageConvergenceEnvelopeDraft,
    ) -> Result<Self, FrontierCasAdapterError> {
        draft.parent_lineage_ids.sort();
        let stage_tuples: Vec<(&str, &str, &str, &str)> = draft
            .canonicalization_stages
            .iter()
            .map(CanonicalizationStageEnvelope::as_tuple)
            .collect();
        let lineage_id = derive_choregraph_lineage_digest(
            &draft.agent_id,
            &draft.base_tree_id,
            &draft.parent_lineage_ids,
            &draft.fod_derivation_id,
            &draft.pre_canonical_tree_id,
            &stage_tuples,
            &draft.canonical_tree_id,
            draft.history_event_id.map(choregraph_history::EventId::bytes),
        )?;
        let envelope = Self {
            lineage_id,
            agent_id: draft.agent_id,
            base_tree_id: draft.base_tree_id,
            parent_lineage_ids: draft.parent_lineage_ids,
            fod_derivation_id: draft.fod_derivation_id,
            pre_canonical_tree_id: draft.pre_canonical_tree_id,
            canonicalization_stages: draft.canonicalization_stages,
            canonical_tree_id: draft.canonical_tree_id,
            history_event_id: draft.history_event_id,
            evaluation_cost: draft.evaluation_cost,
        };
        envelope.validate(None)?;
        Ok(envelope)
    }

    /// Validates all digests, stage chain continuity, self-cycle absence, wire-canonical
    /// `lineage_id` binding, cost arithmetic, and optional `HistoryGraph` event membership.
    ///
    /// # Errors
    ///
    /// Fails closed on any structural, digest, cycle, cost, or history-graph mismatch.
    pub fn validate(
        &self,
        history_graph: Option<&choregraph_history::HistoryGraph>,
    ) -> Result<(), FrontierCasAdapterError> {
        if self.agent_id.is_empty() {
            return Err(FrontierDedupError::EmptyIdentifier { field: "agent_id" }.into());
        }
        validate_blake3_hex(&self.lineage_id, "lineage_id")?;
        validate_blake3_hex(&self.base_tree_id, "base_tree_id")?;
        validate_blake3_hex(&self.fod_derivation_id, "fod_derivation_id")?;
        validate_blake3_hex(&self.pre_canonical_tree_id, "pre_canonical_tree_id")?;
        validate_blake3_hex(&self.canonical_tree_id, "canonical_tree_id")?;
        let _ = self.evaluation_cost.total_units()?;

        let mut seen_parents = BTreeSet::new();
        for parent in &self.parent_lineage_ids {
            validate_blake3_hex(parent, "parent_lineage_ids")?;
            if parent == &self.lineage_id {
                return Err(FrontierCasAdapterError::CyclicParentLineage {
                    lineage_id: self.lineage_id.clone(),
                });
            }
            if !seen_parents.insert(parent.as_str()) {
                return Err(FrontierCasAdapterError::DuplicateParentLineage {
                    parent_lineage_id: parent.clone(),
                });
            }
        }

        if self.canonicalization_stages.is_empty() {
            return Err(FrontierDedupError::MissingCanonicalizationProvenance.into());
        }

        let mut expected_input = self.pre_canonical_tree_id.as_str();
        for (stage_index, stage) in self.canonicalization_stages.iter().enumerate() {
            stage.validate()?;
            if stage.input_tree_id != expected_input {
                return Err(FrontierCasAdapterError::DiscontinuousCanonicalizationChain {
                    stage_index,
                    expected_tree_id: String::from(expected_input),
                    observed_tree_id: stage.input_tree_id.clone(),
                });
            }
            expected_input = stage.output_tree_id.as_str();
        }
        if expected_input != self.canonical_tree_id {
            return Err(FrontierCasAdapterError::CanonicalOutputMismatch {
                claimed_canonical_tree_id: self.canonical_tree_id.clone(),
                stage_output_tree_id: String::from(expected_input),
            });
        }

        let stage_tuples: Vec<(&str, &str, &str, &str)> = self
            .canonicalization_stages
            .iter()
            .map(CanonicalizationStageEnvelope::as_tuple)
            .collect();
        let expected_lineage_id = derive_choregraph_lineage_digest(
            &self.agent_id,
            &self.base_tree_id,
            &self.parent_lineage_ids,
            &self.fod_derivation_id,
            &self.pre_canonical_tree_id,
            &stage_tuples,
            &self.canonical_tree_id,
            self.history_event_id.map(choregraph_history::EventId::bytes),
        )?;
        if self.lineage_id != expected_lineage_id {
            return Err(FrontierCasAdapterError::LineageDigestMismatch {
                claimed: self.lineage_id.clone(),
                expected: expected_lineage_id,
            });
        }

        if let (Some(graph), Some(event_id)) = (history_graph, self.history_event_id)
            && !graph.contains(event_id)
        {
            return Err(FrontierCasAdapterError::UnknownHistoryEvent { event_id });
        }

        Ok(())
    }

    /// Projects this validated `choregraph` convergence envelope into a `campaign-core`
    /// [`FrontierCasCandidate`] bound to `canonical_tree_id`.
    ///
    /// # Errors
    ///
    /// Fails closed if the envelope fails validation or canonicalizer digest derivation.
    pub fn to_cas_candidate(&self) -> Result<FrontierCasCandidate, FrontierCasAdapterError> {
        self.validate(None)?;
        let stage_tuples: Vec<(&str, &str, &str, &str)> = self
            .canonicalization_stages
            .iter()
            .map(CanonicalizationStageEnvelope::as_tuple)
            .collect();
        let canonicalizer_digest = derive_canonicalizer_pipeline_digest(&stage_tuples)?;
        let candidate = FrontierCasCandidate::from_spec(FrontierCasCandidateSpec {
            lineage_id: self.lineage_id.clone(),
            agent_id: self.agent_id.clone(),
            base_tree_id: self.base_tree_id.clone(),
            fod_derivation_id: self.fod_derivation_id.clone(),
            pre_canonical_tree_id: self.pre_canonical_tree_id.clone(),
            canonicalizer_digest,
            canonical_tree_id: self.canonical_tree_id.clone(),
            evaluation_cost: self.evaluation_cost,
        })?;
        Ok(candidate)
    }
}

/// Outcome returned by [`FrontierCasScheduler`] after admitting a lineage convergence envelope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontierCasOutcome {
    /// Content-addressed deduplication decision (`ExecuteOnce` or `DeduplicatedHit`).
    pub decision: FrontierDedupDecision,
    /// Ordered list of all agent identifiers credited for this canonical `tree_id`.
    pub credited_agents: Vec<String>,
    /// Budget and savings accounting snapshot after admission.
    pub budget_snapshot: FrontierBudgetAccounting,
}

/// Adapter scheduler pairing `campaign-core`'s [`FrontierDedupIndex`] with immutable
/// `choregraph` lineage provenance envelopes for credit and audit attribution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontierCasScheduler {
    index: FrontierDedupIndex,
    envelopes: BTreeMap<String, LineageConvergenceEnvelope>,
}

impl FrontierCasScheduler {
    /// Creates an empty CAS frontier adapter scheduler under `budget_limit`.
    #[must_use]
    pub const fn new(budget_limit: FrontierBudgetLimit) -> Self {
        Self {
            index: FrontierDedupIndex::new(budget_limit),
            envelopes: BTreeMap::new(),
        }
    }

    /// Validates a `choregraph` [`LineageConvergenceEnvelope`], projects it into a
    /// `campaign-core` [`FrontierCasCandidate`], and schedules or deduplicates it by
    /// canonical `BLAKE3` `tree_id`.
    ///
    /// # Errors
    ///
    /// Fails closed without mutating state on malformed digests, tampered lineage or tree
    /// bindings, parent cycles, missing `HistoryGraph` event, duplicate lineage, inconsistent
    /// cost profile, budget overflow, or budget exhaustion.
    pub fn submit_envelope(
        &mut self,
        envelope: LineageConvergenceEnvelope,
        history_graph: Option<&choregraph_history::HistoryGraph>,
    ) -> Result<FrontierCasOutcome, FrontierCasAdapterError> {
        envelope.validate(history_graph)?;
        self.check_acyclic_insertion(&envelope.lineage_id, &envelope.parent_lineage_ids)?;
        let candidate = envelope.to_cas_candidate()?;
        self.commit_validated(envelope, candidate)
    }

    /// Cross-validates an externally constructed [`FrontierCasCandidate`] against its
    /// `choregraph` [`LineageConvergenceEnvelope`] and admits it into the scheduler.
    ///
    /// Rejects any digest, budget, canonical `tree_id`, or lineage mismatch between the
    /// two layers before mutating scheduler state.
    ///
    /// # Errors
    ///
    /// Fails closed on any envelope/candidate disagreement or underlying validation failure.
    pub fn submit_verified_candidate(
        &mut self,
        envelope: LineageConvergenceEnvelope,
        candidate: FrontierCasCandidate,
        history_graph: Option<&choregraph_history::HistoryGraph>,
    ) -> Result<FrontierCasOutcome, FrontierCasAdapterError> {
        envelope.validate(history_graph)?;
        candidate.validate()?;
        self.check_acyclic_insertion(&envelope.lineage_id, &envelope.parent_lineage_ids)?;

        if envelope.canonical_tree_id != candidate.canonical_tree_id {
            return Err(FrontierCasAdapterError::CanonicalTreeMismatch {
                envelope_tree_id: envelope.canonical_tree_id,
                candidate_tree_id: candidate.canonical_tree_id,
            });
        }
        if envelope.evaluation_cost != candidate.evaluation_cost {
            return Err(FrontierCasAdapterError::BudgetProfileMismatch {
                envelope_cost: envelope.evaluation_cost,
                candidate_cost: candidate.evaluation_cost,
            });
        }

        let expected = envelope.to_cas_candidate()?;
        if candidate.lineage_id != expected.lineage_id {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch {
                field: "lineage_id",
            });
        }
        if candidate.agent_id != expected.agent_id {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch { field: "agent_id" });
        }
        if candidate.base_tree_id != expected.base_tree_id {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch {
                field: "base_tree_id",
            });
        }
        if candidate.fod_derivation_id != expected.fod_derivation_id {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch {
                field: "fod_derivation_id",
            });
        }
        if candidate.pre_canonical_tree_id != expected.pre_canonical_tree_id {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch {
                field: "pre_canonical_tree_id",
            });
        }
        if candidate.canonicalizer_digest != expected.canonicalizer_digest {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch {
                field: "canonicalizer_digest",
            });
        }
        if candidate.canonical_binding_digest != expected.canonical_binding_digest {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch {
                field: "canonical_binding_digest",
            });
        }

        self.commit_validated(envelope, candidate)
    }

    /// Returns the underlying `campaign-core` budget accounting snapshot.
    #[must_use]
    pub const fn accounting(&self) -> &FrontierBudgetAccounting {
        self.index.accounting()
    }

    /// Returns a read-only reference to the underlying `campaign-core` [`FrontierDedupIndex`].
    #[must_use]
    pub const fn index(&self) -> &FrontierDedupIndex {
        &self.index
    }

    /// Looks up the preserved immutable `choregraph` envelope for `lineage_id`.
    #[must_use]
    pub fn envelope(&self, lineage_id: &str) -> Option<&LineageConvergenceEnvelope> {
        self.envelopes.get(lineage_id)
    }

    /// Returns all preserved immutable `choregraph` lineage envelopes credited to `canonical_tree_id`
    /// in admission order.
    #[must_use]
    pub fn credited_envelopes_for_tree(
        &self,
        canonical_tree_id: &str,
    ) -> Vec<&LineageConvergenceEnvelope> {
        self.index
            .merged_lineages_for(canonical_tree_id)
            .iter()
            .filter_map(|lineage_id| self.envelopes.get(lineage_id))
            .collect()
    }

    fn commit_validated(
        &mut self,
        envelope: LineageConvergenceEnvelope,
        candidate: FrontierCasCandidate,
    ) -> Result<FrontierCasOutcome, FrontierCasAdapterError> {
        let canonical_tree_id = envelope.canonical_tree_id.clone();
        let lineage_id = envelope.lineage_id.clone();
        let decision = self.index.admit_candidate(candidate)?;
        self.envelopes.insert(lineage_id, envelope);
        let credited_agents = self
            .index
            .entry(&canonical_tree_id)
            .map_or_else(Vec::new, |entry| entry.contributing_agents.clone());
        let budget_snapshot = *self.index.accounting();
        Ok(FrontierCasOutcome {
            decision,
            credited_agents,
            budget_snapshot,
        })
    }

    fn check_acyclic_insertion(
        &self,
        new_lineage_id: &str,
        new_parents: &[String],
    ) -> Result<(), FrontierCasAdapterError> {
        let mut stack: Vec<&str> = new_parents.iter().map(String::as_str).collect();
        let mut visited = BTreeSet::new();
        while let Some(current) = stack.pop() {
            if current == new_lineage_id {
                return Err(FrontierCasAdapterError::CyclicParentLineage {
                    lineage_id: String::from(new_lineage_id),
                });
            }
            if !visited.insert(current) {
                continue;
            }
            if let Some(existing) = self.envelopes.get(current) {
                for parent in &existing.parent_lineage_ids {
                    stack.push(parent.as_str());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn hex_from_byte(byte: u8) -> String {
        let digest = choregraph_history::Digest::from_bytes([byte; 32]);
        campaign_core::frontier_dedup::blake3_hex_from_bytes(&digest.bytes())
    }

    fn history_graph_with_two_events() -> Result<
        (
            choregraph_history::HistoryGraph,
            choregraph_history::EventId,
            choregraph_history::EventId,
        ),
        choregraph_history::HistoryError,
    > {
        let limits = choregraph_history::HistoryLimits {
            max_events: 16,
            max_parents: 4,
            max_metadata_entries: 4,
            max_label_bytes: 32,
            max_projection_events: 16,
        };
        let graph = choregraph_history::HistoryGraph::new(limits)?;
        let root = graph.admit(choregraph_history::EventDraft::v1(
            choregraph_history::EventClass::Application,
            choregraph_history::Digest::from_bytes([0x01; 32]),
            Vec::new(),
            choregraph_history::Digest::from_bytes([0x10; 32]),
        ))?;
        let branch_a = root.graph.admit(choregraph_history::EventDraft::v1(
            choregraph_history::EventClass::Application,
            choregraph_history::Digest::from_bytes([0x0a; 32]),
            vec![choregraph_history::ParentLink {
                role: String::from("base"),
                event: root.event,
            }],
            choregraph_history::Digest::from_bytes([0x10; 32]),
        ))?;
        let branch_b = branch_a.graph.admit(choregraph_history::EventDraft::v1(
            choregraph_history::EventClass::Application,
            choregraph_history::Digest::from_bytes([0x0b; 32]),
            vec![choregraph_history::ParentLink {
                role: String::from("base"),
                event: root.event,
            }],
            choregraph_history::Digest::from_bytes([0x10; 32]),
        ))?;
        Ok((branch_b.graph, branch_a.event, branch_b.event))
    }

    fn make_convergent_envelopes(
        event_a: Option<choregraph_history::EventId>,
        event_b: Option<choregraph_history::EventId>,
        cost: FrontierEvaluationCost,
    ) -> Result<(LineageConvergenceEnvelope, LineageConvergenceEnvelope), FrontierCasAdapterError> {
        let base_tree = hex_from_byte(0x11);
        let pre_a = hex_from_byte(0x21);
        let pre_b = hex_from_byte(0x22);
        let mid_a = hex_from_byte(0x31);
        let mid_b = hex_from_byte(0x32);
        let tree_x = hex_from_byte(0x99);
        let rustfmt_tool = hex_from_byte(0xa1);
        let egglog_tool = hex_from_byte(0xa2);

        let env_a = LineageConvergenceEnvelope::from_draft(LineageConvergenceEnvelopeDraft {
            agent_id: String::from("swarm-worker-a"),
            base_tree_id: base_tree.clone(),
            parent_lineage_ids: Vec::new(),
            fod_derivation_id: hex_from_byte(0xf1),
            pre_canonical_tree_id: pre_a.clone(),
            canonicalization_stages: vec![
                CanonicalizationStageEnvelope::new("rustfmt", &rustfmt_tool, &pre_a, &mid_a)?,
                CanonicalizationStageEnvelope::new("egglog", &egglog_tool, &mid_a, &tree_x)?,
            ],
            canonical_tree_id: tree_x.clone(),
            history_event_id: event_a,
            evaluation_cost: cost,
        })?;

        let env_b = LineageConvergenceEnvelope::from_draft(LineageConvergenceEnvelopeDraft {
            agent_id: String::from("swarm-worker-b"),
            base_tree_id: base_tree,
            parent_lineage_ids: Vec::new(),
            fod_derivation_id: hex_from_byte(0xf2),
            pre_canonical_tree_id: pre_b.clone(),
            canonicalization_stages: vec![
                CanonicalizationStageEnvelope::new("rustfmt", &rustfmt_tool, &pre_b, &mid_b)?,
                CanonicalizationStageEnvelope::new("egglog", &egglog_tool, &mid_b, &tree_x)?,
            ],
            canonical_tree_id: tree_x,
            history_event_id: event_b,
            evaluation_cost: cost,
        })?;

        Ok((env_a, env_b))
    }

    #[test]
    fn convergent_choregraph_envelopes_execute_once_and_credit_both_lineages()
    -> Result<(), FrontierCasAdapterError> {
        let Ok((graph, event_a, event_b)) = history_graph_with_two_events() else {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch { field: "graph" });
        };
        let cost = FrontierEvaluationCost {
            cargo_test_units: 80,
            kvm_replay_units: 320,
        };
        let (env_a, env_b) = make_convergent_envelopes(Some(event_a), Some(event_b), cost)?;
        assert_ne!(env_a.lineage_id, env_b.lineage_id);
        assert_eq!(env_a.canonical_tree_id, env_b.canonical_tree_id);

        let mut scheduler = FrontierCasScheduler::new(FrontierBudgetLimit {
            max_cargo_test_units: 100,
            max_kvm_replay_units: 400,
        });

        let out_a = scheduler.submit_envelope(env_a.clone(), Some(&graph))?;
        assert_eq!(
            out_a.decision,
            FrontierDedupDecision::ExecuteOnce {
                canonical_tree_id: env_a.canonical_tree_id.clone(),
                primary_lineage: env_a.lineage_id.clone(),
            }
        );
        assert_eq!(out_a.credited_agents, vec![String::from("swarm-worker-a")]);

        let out_b = scheduler.submit_envelope(env_b.clone(), Some(&graph))?;
        assert_eq!(
            out_b.decision,
            FrontierDedupDecision::DeduplicatedHit {
                canonical_tree_id: env_a.canonical_tree_id.clone(),
                primary_lineage: env_a.lineage_id.clone(),
                merged_lineages: vec![env_a.lineage_id.clone(), env_b.lineage_id.clone()],
            }
        );
        assert_eq!(
            out_b.credited_agents,
            vec![
                String::from("swarm-worker-a"),
                String::from("swarm-worker-b"),
            ]
        );
        assert_eq!(out_b.budget_snapshot.executions_scheduled, 1);
        assert_eq!(out_b.budget_snapshot.deduplicated_hits, 1);
        assert_eq!(out_b.budget_snapshot.charged_cargo_test_units, 80);
        assert_eq!(out_b.budget_snapshot.charged_kvm_replay_units, 320);
        assert_eq!(out_b.budget_snapshot.saved_cargo_test_units, 80);
        assert_eq!(out_b.budget_snapshot.saved_kvm_replay_units, 320);

        let credited = scheduler.credited_envelopes_for_tree(&env_a.canonical_tree_id);
        assert_eq!(credited.len(), 2);
        assert_eq!(credited[0].fod_derivation_id, env_a.fod_derivation_id);
        assert_eq!(credited[1].fod_derivation_id, env_b.fod_derivation_id);
        assert_eq!(credited[0].history_event_id, Some(event_a));
        assert_eq!(credited[1].history_event_id, Some(event_b));
        Ok(())
    }

    #[test]
    fn distinct_canonical_trees_execute_independently() -> Result<(), FrontierCasAdapterError> {
        let cost = FrontierEvaluationCost {
            cargo_test_units: 40,
            kvm_replay_units: 60,
        };
        let tool = hex_from_byte(0xc0);
        let pre_1 = hex_from_byte(0x41);
        let tree_1 = hex_from_byte(0x51);
        let pre_2 = hex_from_byte(0x42);
        let tree_2 = hex_from_byte(0x52);

        let env_1 = LineageConvergenceEnvelope::from_draft(LineageConvergenceEnvelopeDraft {
            agent_id: String::from("agent-1"),
            base_tree_id: hex_from_byte(0x01),
            parent_lineage_ids: Vec::new(),
            fod_derivation_id: hex_from_byte(0xd1),
            pre_canonical_tree_id: pre_1.clone(),
            canonicalization_stages: vec![CanonicalizationStageEnvelope::new(
                "rustfmt+egglog",
                &tool,
                &pre_1,
                &tree_1,
            )?],
            canonical_tree_id: tree_1.clone(),
            history_event_id: None,
            evaluation_cost: cost,
        })?;

        let env_2 = LineageConvergenceEnvelope::from_draft(LineageConvergenceEnvelopeDraft {
            agent_id: String::from("agent-2"),
            base_tree_id: hex_from_byte(0x01),
            parent_lineage_ids: Vec::new(),
            fod_derivation_id: hex_from_byte(0xd2),
            pre_canonical_tree_id: pre_2.clone(),
            canonicalization_stages: vec![CanonicalizationStageEnvelope::new(
                "rustfmt+egglog",
                &tool,
                &pre_2,
                &tree_2,
            )?],
            canonical_tree_id: tree_2.clone(),
            history_event_id: None,
            evaluation_cost: cost,
        })?;

        let mut scheduler = FrontierCasScheduler::new(FrontierBudgetLimit {
            max_cargo_test_units: 200,
            max_kvm_replay_units: 200,
        });

        let out_1 = scheduler.submit_envelope(env_1, None)?;
        let out_2 = scheduler.submit_envelope(env_2, None)?;
        assert!(matches!(
            out_1.decision,
            FrontierDedupDecision::ExecuteOnce { .. }
        ));
        assert!(matches!(
            out_2.decision,
            FrontierDedupDecision::ExecuteOnce { .. }
        ));
        assert_eq!(scheduler.accounting().executions_scheduled, 2);
        assert_eq!(scheduler.accounting().deduplicated_hits, 0);
        assert_eq!(scheduler.accounting().charged_cargo_test_units, 80);
        assert_eq!(scheduler.accounting().charged_kvm_replay_units, 120);
        assert_eq!(scheduler.accounting().saved_cargo_test_units, 0);
        assert_eq!(scheduler.accounting().saved_kvm_replay_units, 0);
        assert_eq!(scheduler.credited_envelopes_for_tree(&tree_1).len(), 1);
        assert_eq!(scheduler.credited_envelopes_for_tree(&tree_2).len(), 1);
        Ok(())
    }

    #[test]
    fn fail_closed_on_digest_budget_lineage_and_history_mismatch()
    -> Result<(), FrontierCasAdapterError> {
        let Ok((graph, event_a, _event_b)) = history_graph_with_two_events() else {
            return Err(FrontierCasAdapterError::LineageEnvelopeMismatch { field: "graph" });
        };
        let cost = FrontierEvaluationCost {
            cargo_test_units: 50,
            kvm_replay_units: 100,
        };
        let (env_a, env_b) = make_convergent_envelopes(Some(event_a), None, cost)?;
        let mut scheduler = FrontierCasScheduler::new(FrontierBudgetLimit {
            max_cargo_test_units: 500,
            max_kvm_replay_units: 500,
        });

        // 1. Unknown Choregraph history event fails closed.
        let unknown_event =
            choregraph_history::EventId::new(choregraph_history::Digest::from_bytes([0xee; 32]));
        let (env_unknown, _) = make_convergent_envelopes(Some(unknown_event), None, cost)?;
        assert_eq!(
            scheduler.submit_envelope(env_unknown, Some(&graph)),
            Err(FrontierCasAdapterError::UnknownHistoryEvent {
                event_id: unknown_event,
            })
        );

        // 2. Tampered canonical_tree_id on candidate fails closed.
        let mut tampered_candidate = env_a.to_cas_candidate()?;
        tampered_candidate.canonical_tree_id = hex_from_byte(0x77);
        assert!(matches!(
            scheduler.submit_verified_candidate(
                env_a.clone(),
                tampered_candidate,
                Some(&graph)
            ),
            Err(FrontierCasAdapterError::Dedup(
                FrontierDedupError::TamperedCanonicalTreeId { .. }
            ))
        ));

        // 3. Re-signed candidate with different canonical_tree_id disagrees with envelope.
        let mismatched_tree_candidate =
            FrontierCasCandidate::from_spec(FrontierCasCandidateSpec {
                lineage_id: env_a.lineage_id.clone(),
                agent_id: env_a.agent_id.clone(),
                base_tree_id: env_a.base_tree_id.clone(),
                fod_derivation_id: env_a.fod_derivation_id.clone(),
                pre_canonical_tree_id: env_a.pre_canonical_tree_id.clone(),
                canonicalizer_digest: hex_from_byte(0xaa),
                canonical_tree_id: hex_from_byte(0x88),
                evaluation_cost: cost,
            })?;
        assert!(matches!(
            scheduler.submit_verified_candidate(
                env_a.clone(),
                mismatched_tree_candidate,
                Some(&graph)
            ),
            Err(FrontierCasAdapterError::CanonicalTreeMismatch { .. })
        ));

        // 4. Budget profile mismatch between envelope and candidate fails closed.
        let mut wrong_budget_candidate = env_a.to_cas_candidate()?;
        wrong_budget_candidate.evaluation_cost.kvm_replay_units = 999;
        assert!(matches!(
            scheduler.submit_verified_candidate(
                env_a.clone(),
                wrong_budget_candidate,
                Some(&graph)
            ),
            Err(FrontierCasAdapterError::BudgetProfileMismatch { .. })
        ));

        // 5. Lineage mismatch between envelope and candidate fails closed.
        let mut wrong_lineage_candidate = env_a.to_cas_candidate()?;
        wrong_lineage_candidate.lineage_id = env_b.lineage_id.clone();
        assert_eq!(
            scheduler.submit_verified_candidate(
                env_a.clone(),
                wrong_lineage_candidate,
                Some(&graph)
            ),
            Err(FrontierCasAdapterError::LineageEnvelopeMismatch {
                field: "lineage_id",
            })
        );

        // 6. Tampered lineage_id on envelope fails closed.
        let mut tampered_env = env_a.clone();
        tampered_env.agent_id = String::from("tampered-agent");
        assert!(matches!(
            scheduler.submit_envelope(tampered_env, Some(&graph)),
            Err(FrontierCasAdapterError::LineageDigestMismatch { .. })
        ));

        // 7. Self-cyclic parent lineage reference fails closed.
        let mut cyclic_env = env_a;
        cyclic_env.parent_lineage_ids = vec![cyclic_env.lineage_id.clone()];
        assert!(matches!(
            scheduler.submit_envelope(cyclic_env, Some(&graph)),
            Err(FrontierCasAdapterError::CyclicParentLineage { .. })
        ));

        // Verify scheduler state remained completely unmutated across all rejections.
        assert_eq!(scheduler.accounting().executions_scheduled, 0);
        assert_eq!(scheduler.accounting().deduplicated_hits, 0);
        assert_eq!(scheduler.index().unique_tree_count(), 0);
        Ok(())
    }

    #[test]
    fn golden_wire_compatible_lineage_digest_matches_choregraph_history()
    -> Result<(), FrontierCasAdapterError> {
        let base_tree = "11".repeat(32);
        let fod_id = "22".repeat(32);
        let pre_tree = "33".repeat(32);
        let rustfmt_tool = "44".repeat(32);
        let mid_tree = "55".repeat(32);
        let egglog_tool = "66".repeat(32);
        let canon_tree = "77".repeat(32);
        let event_id =
            choregraph_history::EventId::new(choregraph_history::Digest::from_bytes([0x88; 32]));

        let envelope = LineageConvergenceEnvelope::from_draft(LineageConvergenceEnvelopeDraft {
            agent_id: String::from("agent-golden"),
            base_tree_id: base_tree,
            parent_lineage_ids: Vec::new(),
            fod_derivation_id: fod_id,
            pre_canonical_tree_id: pre_tree.clone(),
            canonicalization_stages: vec![
                CanonicalizationStageEnvelope::new("rustfmt", &rustfmt_tool, &pre_tree, &mid_tree)?,
                CanonicalizationStageEnvelope::new("egglog", &egglog_tool, &mid_tree, &canon_tree)?,
            ],
            canonical_tree_id: canon_tree,
            history_event_id: Some(event_id),
            evaluation_cost: FrontierEvaluationCost {
                cargo_test_units: 10,
                kvm_replay_units: 20,
            },
        })?;
        assert_eq!(
            envelope.lineage_id,
            "08cbe2a7fab012db7986b0a0fcd940a0b32ec67df106f0340f4d4be2ba7e3ed5"
        );
        Ok(())
    }
}
