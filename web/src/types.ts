export type TranslationStatus = "pending" | "ready" | "failed";
export type ReviewIntent = "comment" | "changes";
export type InlineSegKind = "equal" | "delete" | "insert";
export type AdoptionStatus = "active" | "discarded";

export interface InlineSegment {
  kind: InlineSegKind;
  text: string;
}

export interface CandidateTreeNode {
  id: string;
  label: string;
  parent_id?: string | null;
  kind?: CandidateKind;
  target_file?: string | null;
  no_change?: boolean;
  run_count: number;
  passed_count: number;
  failed_count: number;
}

export interface ExperimentSummary {
  id: string;
  title: string;
  conversation_id?: string | null;
  labels: Record<string, string>;
  candidate_count: number;
  run_count: number;
  adoption_status?: AdoptionStatus;
  adopted_candidate_id?: string | null;
  candidates?: CandidateTreeNode[];
  created_at: string;
  updated_at: string;
}

export interface Candidate {
  id: string;
  experiment_id: string;
  label: string;
  parent_id?: string | null;
  rationale: string;
  created_at: string;
}

export interface DiffHunk {
  hunk_id: string;
  content_hash: string;
  index: number;
  before_start: number;
  before_count: number;
  after_start: number;
  after_count: number;
  collapsed_before_lines: number;
  before: string;
  after: string;
  before_segments: InlineSegment[];
  after_segments: InlineSegment[];
  translation_status: TranslationStatus;
  before_zh: string;
  after_zh: string;
  translation_error?: string | null;
  section_label?: string | null;
  note?: string | null;
  file_path?: string | null;
  file_url?: string | null;
  is_metadata_noise?: boolean;
}

export interface BaselineDiffView {
  added_lines: number;
  removed_lines: number;
  pending_translations: number;
  failed_translations: number;
  hunks: DiffHunk[];
}

export type CandidateKind = "change" | "replay";

export interface CandidateDiffView {
  candidate_id: string;
  label: string;
  kind?: CandidateKind;
  target_file?: string | null;
  target_file_url?: string | null;
  pr_url?: string | null;
  parent_id?: string | null;
  base_label?: string | null;
  rationale: string;
  added_lines: number;
  removed_lines: number;
  total_lines: number;
  pending_translations: number;
  failed_translations: number;
  hunks: DiffHunk[];
  baseline_diff?: BaselineDiffView | null;
  other_changes: string[];
}

export interface DecisionProbability {
  value: string;
  probability: number;
}

export interface DecisionAnswerSummary {
  name: string;
  kind: string;
  choice?: string | null;
  probability?: number | null;
  confidence?: number | null;
  probabilities?: DecisionProbability[];
}

export interface ToolCallSummary {
  name: string;
  call_id?: string | null;
  arguments: unknown;
}

export interface UsageSummary {
  input_tokens?: number | null;
  output_tokens?: number | null;
  total_tokens?: number | null;
}

export interface ResponseSummary {
  text: string;
  tool_calls: ToolCallSummary[];
  decisions?: DecisionAnswerSummary[];
  usage: UsageSummary;
  finish_reason?: string | null;
  response_id?: string | null;
}

export interface AssertionOutcome {
  kind: string;
  label: string;
  passed: boolean;
  detail: string;
}

export interface RunMessageItem {
  role: string;
  name?: string | null;
  call_id?: string | null;
  content: string;
  is_output: boolean;
  encrypted: boolean;
  line_count: number;
}

export interface RunRecord {
  id: string;
  experiment_id: string;
  candidate_id: string;
  candidate_label: string;
  scenario_id?: string | null;
  scenario_label?: string | null;
  batch_id?: string | null;
  parent_run_id?: string | null;
  target_name: string;
  model: string;
  status: string;
  latency_ms: number;
  observer_url?: string | null;
  rationale?: string | null;
  summary: ResponseSummary;
  assertions: AssertionOutcome[];
  error?: string | null;
  request_json?: unknown;
  response_json?: unknown;
  created_at: string;
}

export interface RunDetail {
  run: RunRecord;
  messages: RunMessageItem[];
  continuations: RunRecord[];
}

export interface ReviewComment {
  id: string;
  experiment_id: string;
  candidate_id: string;
  hunk_id: string;
  quote_en: string;
  quote_zh: string;
  body: string;
  intent: ReviewIntent;
  dispatched_to?: string | null;
  created_at: string;
}

export interface ExperimentDetail {
  experiment: {
    id: string;
    title: string;
    conversation_id?: string | null;
    labels: Record<string, string>;
    baseline: {
      api_kind: "responses" | "chat" | "decisions";
      model: string;
      source_ref?: string | null;
    };
    created_at: string;
    updated_at: string;
  };
  adoption_status?: AdoptionStatus;
  adopted_candidate_id?: string | null;
  candidates: Candidate[];
  diffs: CandidateDiffView[];
  runs: RunRecord[];
  reviews: ReviewComment[];
}

export interface SetAdoptionResult {
  adoption_status: AdoptionStatus;
  adopted_candidate_id?: string | null;
  detail?: ExperimentDetail | null;
  experiments?: ExperimentSummary[];
}

export interface InitialStatePayload {
  conversation_id?: string | null;
  tab?: "diff" | "runs";
  active_experiment_id?: string | null;
  experiments: ExperimentSummary[];
  detail?: ExperimentDetail | null;
  translation_configured?: boolean;
}

export interface SaveReviewInput {
  experiment_id: string;
  candidate_id: string;
  hunk_id: string;
  quote_en: string;
  quote_zh: string;
  body: string;
  intent: ReviewIntent;
  dispatched_to?: string;
}

export interface SaveReviewResult {
  review: ReviewComment;
  handoff_text: string;
  detail?: ExperimentDetail | null;
}

export interface HostCapabilities {
  canSendMessage: boolean;
  canUpdateContext: boolean;
  canOpenLinks: boolean;
  isMcpApp: boolean;
}
