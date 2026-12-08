use serde_json::Value;

use crate::models::{AssertionOutcome, AssertionSpec, ResponseSummary};

pub fn evaluate_assertions(
    specs: &[AssertionSpec],
    status_ok: bool,
    summary: &ResponseSummary,
    raw_response: &Value,
) -> Vec<AssertionOutcome> {
    specs
        .iter()
        .map(|spec| match spec {
            AssertionSpec::StatusOk => AssertionOutcome {
                kind: "status_ok".to_string(),
                label: "HTTP response succeeded".to_string(),
                passed: status_ok,
                detail: if status_ok {
                    "ok".to_string()
                } else {
                    "request failed".to_string()
                },
            },
            AssertionSpec::ToolCalled { name } => {
                let hit = summary.tool_calls.iter().any(|c| c.name == *name);
                AssertionOutcome {
                    kind: "tool_called".to_string(),
                    label: format!("called tool `{name}`"),
                    passed: hit,
                    detail: if hit {
                        format!("found `{name}`")
                    } else {
                        let actual: Vec<&str> =
                            summary.tool_calls.iter().map(|c| c.name.as_str()).collect();
                        format!("actual tools: {actual:?}")
                    },
                }
            }
            AssertionSpec::ToolNotCalled { name } => {
                let hit = summary.tool_calls.iter().any(|c| c.name == *name);
                AssertionOutcome {
                    kind: "tool_not_called".to_string(),
                    label: format!("did not call `{name}`"),
                    passed: !hit,
                    detail: if !hit {
                        "not called".to_string()
                    } else {
                        format!("unexpectedly called `{name}`")
                    },
                }
            }
            AssertionSpec::ToolArgContains { name, substring } => {
                let matched = summary.tool_calls.iter().any(|c| {
                    c.name == *name && c.arguments.to_string().contains(substring.as_str())
                });
                AssertionOutcome {
                    kind: "tool_arg_contains".to_string(),
                    label: format!("`{name}` args contain `{substring}`"),
                    passed: matched,
                    detail: if matched {
                        "matched".to_string()
                    } else {
                        "no matching tool call argument".to_string()
                    },
                }
            }
            AssertionSpec::TextContains { substring } => {
                let hit = summary.text.contains(substring.as_str());
                AssertionOutcome {
                    kind: "text_contains".to_string(),
                    label: format!("text contains `{substring}`"),
                    passed: hit,
                    detail: if hit {
                        "matched".to_string()
                    } else {
                        "substring absent".to_string()
                    },
                }
            }
            AssertionSpec::TextNotContains { substring } => {
                let hit = summary.text.contains(substring.as_str());
                AssertionOutcome {
                    kind: "text_not_called".to_string(),
                    label: format!("text omits `{substring}`"),
                    passed: !hit,
                    detail: if !hit {
                        "absent".to_string()
                    } else {
                        format!("found forbidden `{substring}`")
                    },
                }
            }
            AssertionSpec::JsonPointerEq { pointer, expected } => {
                let actual = raw_response.pointer(pointer);
                let passed = actual == Some(expected);
                AssertionOutcome {
                    kind: "json_pointer_eq".to_string(),
                    label: format!("{pointer} == {expected}"),
                    passed,
                    detail: format!("actual: {}", actual.unwrap_or(&Value::Null)),
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::models::ToolCallSummary;

    #[test]
    fn evaluates_tool_and_text_assertions() {
        let summary = ResponseSummary {
            text: "Please set a screen lock first.".into(),
            tool_calls: vec![ToolCallSummary {
                name: "device_action".into(),
                call_id: Some("c1".into()),
                arguments: json!({"check": "isDeviceSecure"}),
            }],
            ..Default::default()
        };
        let specs = vec![
            AssertionSpec::ToolCalled {
                name: "device_action".into(),
            },
            AssertionSpec::ToolNotCalled {
                name: "continue_in_settings".into(),
            },
            AssertionSpec::ToolArgContains {
                name: "device_action".into(),
                substring: "isDeviceSecure".into(),
            },
            AssertionSpec::TextContains {
                substring: "screen lock".into(),
            },
        ];
        let outcomes = evaluate_assertions(&specs, true, &summary, &json!({}));
        assert!(outcomes.iter().all(|o| o.passed));
    }
}
