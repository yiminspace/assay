pub mod http;
pub mod mcp;

use assay_core::{ExperimentDetail, ReviewComment};
use serde_json::Value;

pub fn build_review_handoff(
    exp_title: &str,
    candidate_label: &str,
    review: &ReviewComment,
) -> String {
    let mut lines = vec![
        "[Assay 评论]".to_string(),
        format!(
            "实验: {} (`{}`) · 候选: `{}` · 块: `{}`",
            exp_title, review.experiment_id, candidate_label, review.hunk_id
        ),
    ];
    if !review.quote_zh.trim().is_empty() {
        lines.push(format!(
            "译文片段:\n> {}",
            review.quote_zh.trim().replace('\n', "\n> ")
        ));
    }
    if !review.quote_en.trim().is_empty() {
        lines.push(format!(
            "英文原文:\n> {}",
            review.quote_en.trim().replace('\n', "\n> ")
        ));
    }
    lines.push(format!("评论:\n{}", review.body.trim()));
    lines.join("\n\n")
}

/// Strip bulky raw request/response blobs from ExperimentDetail so MCP structuredContent stays small (< 1 MiB).
pub fn compact_detail_for_mcp(mut detail: ExperimentDetail) -> ExperimentDetail {
    detail.experiment.baseline.body = Value::Null;
    for run in &mut detail.runs {
        run.request_json = Value::Null;
        run.response_json = Value::Null;
    }
    detail
}
