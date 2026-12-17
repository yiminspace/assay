use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKind {
    Responses,
    Chat,
    Decisions,
}

impl ApiKind {
    pub fn default_path(self) -> &'static str {
        match self {
            Self::Responses => "/v1/responses",
            Self::Chat => "/v1/chat/completions",
            Self::Decisions => "/v1/decisions",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalRequest {
    pub api_kind: ApiKind,
    pub model: String,
    pub body: Value,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub source_kind: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    #[default]
    Change,
    Replay,
}

impl CandidateKind {
    fn is_default(kind: &Self) -> bool {
        *kind == Self::Change
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CandidatePatch {
    #[serde(default, skip_serializing_if = "CandidateKind::is_default")]
    pub kind: CandidateKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instructions_replace: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub body_set: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body_del: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_text: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hunk_notes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hunk_files: BTreeMap<String, String>,
}

impl CandidatePatch {
    /// Returns true when this patch makes no request mutations relative to its base.
    pub fn is_no_change(&self) -> bool {
        self.instructions.is_none()
            && self.instructions_replace.is_empty()
            && self.body_set.is_empty()
            && self.body_del.is_empty()
            && self.input_text.is_none()
            && self.headers.is_empty()
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Experiment {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub source: Value,
    pub baseline: CanonicalRequest,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdoptionStatus {
    #[default]
    Active,
    Discarded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateTreeNode {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub kind: CandidateKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_file: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_change: bool,
    #[serde(default)]
    pub run_count: usize,
    #[serde(default)]
    pub passed_count: usize,
    #[serde(default)]
    pub failed_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentSummary {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub candidate_count: usize,
    pub run_count: usize,
    #[serde(default)]
    pub adoption_status: AdoptionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted_candidate_id: Option<String>,
    #[serde(default)]
    pub candidates: Vec<CandidateTreeNode>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub experiment_id: String,
    pub label: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub patch: CandidatePatch,
    #[serde(default)]
    pub rationale: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssertionSpec {
    StatusOk,
    ToolCalled { name: String },
    ToolNotCalled { name: String },
    ToolArgContains { name: String, substring: String },
    TextContains { substring: String },
    TextNotContains { substring: String },
    JsonPointerEq { pointer: String, expected: Value },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssertionOutcome {
    pub kind: String,
    pub label: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scenario {
    pub id: String,
    pub experiment_id: String,
    pub label: String,
    #[serde(default)]
    pub input_patch: CandidatePatch,
    #[serde(default)]
    pub assertions: Vec<AssertionSpec>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallSummary {
    pub name: String,
    #[serde(default)]
    pub call_id: Option<String>,
    pub arguments: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageSummary {
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionProbability {
    pub value: String,
    pub probability: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionAnswerSummary {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probabilities: Vec<DecisionProbability>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResponseSummary {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<DecisionAnswerSummary>,
    #[serde(default)]
    pub usage: UsageSummary,
    #[serde(default)]
    pub finish_reason: Option<String>,
    #[serde(default)]
    pub response_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunMessageItem {
    pub role: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub call_id: Option<String>,
    pub content: String,
    pub is_output: bool,
    #[serde(default)]
    pub encrypted: bool,
    pub line_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub experiment_id: String,
    pub candidate_id: String,
    pub candidate_label: String,
    #[serde(default)]
    pub scenario_id: Option<String>,
    #[serde(default)]
    pub scenario_label: Option<String>,
    #[serde(default)]
    pub batch_id: Option<String>,
    #[serde(default)]
    pub parent_run_id: Option<String>,
    pub target_name: String,
    pub model: String,
    pub status: String,
    pub latency_ms: u64,
    #[serde(default)]
    pub observer_url: Option<String>,
    #[serde(default)]
    pub rationale: Option<String>,
    pub summary: ResponseSummary,
    #[serde(default)]
    pub assertions: Vec<AssertionOutcome>,
    #[serde(default)]
    pub error: Option<String>,
    pub request_json: Value,
    pub response_json: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunDetail {
    pub run: RunRecord,
    pub messages: Vec<RunMessageItem>,
    #[serde(default)]
    pub continuations: Vec<RunRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationStatus {
    Pending,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslationEntry {
    pub content_hash: String,
    pub model: String,
    pub before_src: String,
    pub after_src: String,
    pub before_zh: String,
    pub after_zh: String,
    pub status: TranslationStatus,
    #[serde(default)]
    pub error: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineSegKind {
    Equal,
    Delete,
    Insert,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InlineSegment {
    pub kind: InlineSegKind,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffHunk {
    pub hunk_id: String,
    pub content_hash: String,
    pub index: usize,
    pub before_start: usize,
    pub before_count: usize,
    pub after_start: usize,
    pub after_count: usize,
    pub collapsed_before_lines: usize,
    pub before: String,
    pub after: String,
    pub before_segments: Vec<InlineSegment>,
    pub after_segments: Vec<InlineSegment>,
    pub translation_status: TranslationStatus,
    #[serde(default)]
    pub before_zh: String,
    #[serde(default)]
    pub after_zh: String,
    #[serde(default)]
    pub translation_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_url: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_metadata_noise: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaselineDiffView {
    pub added_lines: usize,
    pub removed_lines: usize,
    pub pending_translations: usize,
    pub failed_translations: usize,
    pub hunks: Vec<DiffHunk>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateDiffView {
    pub candidate_id: String,
    pub label: String,
    #[serde(default)]
    pub kind: CandidateKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_file_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_label: Option<String>,
    pub rationale: String,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub total_lines: usize,
    pub pending_translations: usize,
    pub failed_translations: usize,
    pub hunks: Vec<DiffHunk>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_diff: Option<BaselineDiffView>,
    pub other_changes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewIntent {
    Comment,
    Changes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewComment {
    pub id: String,
    pub experiment_id: String,
    pub candidate_id: String,
    pub hunk_id: String,
    #[serde(default)]
    pub quote_en: String,
    #[serde(default)]
    pub quote_zh: String,
    pub body: String,
    pub intent: ReviewIntent,
    #[serde(default)]
    pub dispatched_to: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentDetail {
    pub experiment: Experiment,
    #[serde(default)]
    pub adoption_status: AdoptionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted_candidate_id: Option<String>,
    pub candidates: Vec<Candidate>,
    pub diffs: Vec<CandidateDiffView>,
    pub scenarios: Vec<Scenario>,
    pub runs: Vec<RunRecord>,
    pub reviews: Vec<ReviewComment>,
}
