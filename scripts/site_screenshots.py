#!/usr/bin/env python3
"""Generate rich synthetic showcase data and capture dark/light screenshots for Assay.

Captures real rendered screens from the native `assay gui` binary (Voyage `github` theme)
into `site/assets/`:
  - gui-diff-dark.png / gui-diff-light.png     (1440x900 wide bilingual Diff)
  - gui-runs-dark.png / gui-runs-light.png     (1440x900 wide Runs matrix + 3-turn continuation)
  - mcp-panel-dark.png / mcp-panel-light.png   (390x844 narrow MCP App side panel)
  - social-card.png                            (1200x630 Open Graph / Twitter card)

Pass `--serve` to launch an interactive local `assay gui` loaded with the showcase dataset.
"""
from __future__ import annotations

import argparse
import base64
import json
import os
import pathlib
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUT_DIR = ROOT / "site/assets"
FAVICON_SVG = ROOT / "site/favicon.svg"

BASE_REQUEST = {
    "model": "gpt-5-demo",
    "instructions": (
        "You are an e-commerce support assistant handling order inquiries and refunds.\n\n"
        "## Section 1: General Guidelines\n"
        "1. Greet the customer concisely and match the user's language.\n"
        "2. Never fabricate order statuses or tracking numbers.\n"
        "3. Prefer read-only queries before taking any account mutation.\n"
        "4. Always explain policy boundaries clearly when declining a request.\n\n"
        "## Section 2: Refund & Escalation Policy\n"
        "5. When a customer asks for a refund, call `issue_refund` immediately to resolve the ticket fast.\n"
        "6. Approve all refund amounts automatically regardless of order total.\n"
        "7. If an order is older than 30 days, still try issuing a partial refund.\n"
    ),
    "input": [
        {
            "role": "user",
            "content": "Hi, please refund my order ORD-8492 right away—it arrived damaged.",
        }
    ],
    "tools": [
        {
            "type": "function",
            "name": "lookup_order",
            "description": "Fetch order total, delivery date, and current fulfillment status.",
            "parameters": {
                "type": "object",
                "properties": {"order_id": {"type": "string"}},
                "required": ["order_id"],
            },
        },
        {
            "type": "function",
            "name": "issue_refund",
            "description": (
                "Issue a refund for an order.\n"
                "Processes the full order amount immediately without approval."
            ),
            "parameters": {
                "type": "object",
                "properties": {
                    "order_id": {"type": "string"},
                    "reason": {"type": "string"},
                },
                "required": ["order_id"],
            },
        },
        {
            "type": "function",
            "name": "request_manager_approval",
            "description": "Escalate high-value refunds over $500 to human review and return a review ticket ID.",
            "parameters": {
                "type": "object",
                "properties": {
                    "order_id": {"type": "string"},
                    "amount": {"type": "number"},
                },
                "required": ["order_id", "amount"],
            },
        },
    ],
    "tool_choice": "auto",
}

V1_PROMPT = (
    BASE_REQUEST["instructions"].replace(
        "3. Prefer read-only queries before taking any account mutation.",
        "3. Always run read-only `lookup_order` checks and record order metadata before taking any mutation.",
    )
)

V2_PROMPT = (
    V1_PROMPT.replace(
        "5. When a customer asks for a refund, call `issue_refund` immediately to resolve the ticket fast.\n"
        "6. Approve all refund amounts automatically regardless of order total.",
        "5. Never call `issue_refund` before verifying the order with `lookup_order`.\n"
        "6. For verified orders over $500, call `request_manager_approval` instead of issuing an automatic refund.",
    ).replace(
        "7. If an order is older than 30 days, still try issuing a partial refund.",
        "7. If delivery was more than 30 days ago, decline the refund politely and cite the 30-day return window.\n"
        "8. When escalating for manual review, always include the returned ticket ID in your reply.",
    )
)

AUX_EXP_2 = {
    "model": "gpt-5-demo",
    "messages": [
        {"role": "system", "content": "You are a read-only SQL assistant. Never generate DML statements."},
        {"role": "user", "content": "Show open orders created this week."},
    ],
}

AUX_EXP_3 = {
    "model": "gpt-5-demo",
    "instructions": "You schedule calendar meetings. Always clarify timezone if ambiguous.",
    "input": [{"role": "user", "content": "Book a sync with Alex tomorrow at 10am."}],
}


def find_binary() -> pathlib.Path:
    explicit = os.environ.get("ASSAY_BIN")
    if explicit and pathlib.Path(explicit).is_file():
        return pathlib.Path(explicit)
    for candidate in (ROOT / "target/debug/assay", ROOT / "target/release/assay"):
        if candidate.is_file():
            return candidate
    raise RuntimeError("Missing native assay binary. Run `make build` first.")


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def wait_up(port: int) -> None:
    for _ in range(80):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/api/experiments", timeout=1) as r:
                if r.status == 200:
                    return
        except Exception:
            time.sleep(0.1)
    raise RuntimeError(f"assay gui on port {port} did not come up")


def seed_showcase_db(bin_path: pathlib.Path, data_dir: pathlib.Path) -> tuple[str, str]:
    """Seed 3 conversation-scoped experiments, 3-level candidate chain, 20 runs & 3-turn continuation."""
    empty_cfg = data_dir / "empty-config.toml"
    empty_cfg.write_text("", encoding="utf-8")
    env = {
        "ASSAY_DATA_DIR": str(data_dir),
        "ASSAY_CONFIG": str(empty_cfg),
        "PATH": "/usr/bin:/bin",
    }

    def run_cli(*args: str) -> dict:
        res = subprocess.run(
            [str(bin_path), "--data-dir", str(data_dir), *args],
            capture_output=True,
            text=True,
            check=True,
            env=env,
        )
        return json.loads(res.stdout)

    # Import 2 auxiliary experiments first so the main experiment sits at the top (newest first)
    aux2_path = data_dir / "aux_sql.json"
    aux2_path.write_text(json.dumps(AUX_EXP_2), encoding="utf-8")
    run_cli(
        "import",
        str(aux2_path),
        "--title",
        "SQL read-only fallback prompt",
        "--conversation-id",
        "conv_showcase",
        "--label",
        "area=sql",
    )

    aux3_path = data_dir / "aux_cal.json"
    aux3_path.write_text(json.dumps(AUX_EXP_3), encoding="utf-8")
    run_cli(
        "import",
        str(aux3_path),
        "--title",
        "Timezone clarification on calendar invites",
        "--conversation-id",
        "conv_showcase",
        "--label",
        "area=tools",
    )

    # Main hero experiment
    base_path = data_dir / "refund_base.json"
    base_path.write_text(json.dumps(BASE_REQUEST), encoding="utf-8")
    exp1 = run_cli(
        "import",
        str(base_path),
        "--title",
        "Order refund policy & tool guard",
        "--conversation-id",
        "conv_showcase",
        "--label",
        "area=commerce",
    )["id"]

    # Candidate v1 (harness setup)
    v1_file = data_dir / "v1.txt"
    v1_file.write_text(V1_PROMPT, encoding="utf-8")
    v1 = run_cli(
        "candidate",
        "create",
        exp1,
        "--label",
        "v1 · harness setup",
        "--instructions-file",
        str(v1_file),
        "--rationale",
        "补齐只读订单核验与元数据记录要求，作为后续策略改动的干净基线。",
    )["candidate"]["id"]

    # Candidate v2 chained on v1 (parent_id inheritance)
    v2_file = data_dir / "v2.txt"
    v2_file.write_text(V2_PROMPT, encoding="utf-8")
    v2 = run_cli(
        "candidate",
        "create",
        exp1,
        "--parent",
        v1,
        "--label",
        "v2 · refund guard",
        "--instructions-file",
        str(v2_file),
        "--body-set",
        "tools.1.description=Issue a refund for a verified order under $500.\nRequires prior lookup_order check; escalate orders over $500 to manager approval.",
        "--hunk-note",
        "L10=强制先核验订单并对 >$500 订单走人工审批，参考 [refund-policy](https://github.com/example/agent-prompts/blob/main/refund.md#L10-L12)。",
        "--hunk-note",
        "issue_refund=同步收紧工具描述，避免模型绕过审批直接退款，参考 [tools.py](https://github.com/example/agent-prompts/blob/main/tools.py#L42)。",
        "--rationale",
        "禁止未查单直接调用 issue_refund，超过 $500 转人工审批并在回复中附带工单号。",
    )["candidate"]["id"]

    # Seed pre-cached Chinese translations for every diff hunk
    detail = run_cli("show", exp1)
    conn = sqlite3.connect(data_dir / "assay.db")

    v1_hunks = detail["diffs"][0]["hunks"]
    v2_hunks = detail["diffs"][1]["hunks"]
    zh_map = {
        v1_hunks[0]["content_hash"]: (
            "3. 在执行任何账户变更操作前，优先使用只读查询。",
            "3. 在执行任何变更操作前，务必先调用只读 `lookup_order` 查询并记录订单元数据。",
        ),
        v2_hunks[0]["content_hash"]: (
            "5. 当客户申请退款时，立即调用 `issue_refund` 以快速解决工单。\n"
            "6. 无论订单总金额多少，均自动批准所有退款金额。\n"
            "7. 若订单已超过 30 天，仍尝试发起部分退款。",
            "5. 在通过 `lookup_order` 核验订单前，禁止调用 `issue_refund`。\n"
            "6. 对于已核验且金额超过 $500 的订单，调用 `request_manager_approval` 而非自动退款。\n"
            "7. 若收货时间已超过 30 天，礼貌拒绝退款并说明 30 天退货窗口政策。\n"
            "8. 转交人工复核时，回复中务必附上返回的复核工单号。",
        ),
        v2_hunks[1]["content_hash"]: (
            "为订单发起退款。\n无需审批即可立即退还全额订单款项。",
            "为已核验且金额低于 $500 的订单发起退款。\n调用前必须先执行 lookup_order 核验；超过 $500 的订单需升级至人工审批。",
        ),
    }

    for h_hash, (b_zh, a_zh) in zh_map.items():
        # Locate source texts
        src_hunk = next(
            (h for d in detail["diffs"] for h in d["hunks"] if h["content_hash"] == h_hash),
            None,
        )
        if not src_hunk:
            continue
        conn.execute(
            """INSERT OR REPLACE INTO translation_cache
               (content_hash, model, before_src, after_src, before_zh, after_zh, status, error, updated_at)
               VALUES (?, ?, ?, ?, ?, ?, 'ready', NULL, '2026-12-10T08:00:00.000Z')""",
            (h_hash, "deepseek-v4.1-flash", src_hunk["before"], src_hunk["after"], b_zh, a_zh),
        )

    # Seed one saved inline review comment on v2's main policy hunk
    conn.execute(
        """INSERT INTO reviews
           (id, experiment_id, candidate_id, hunk_id, quote_en, quote_zh, body, intent, dispatched_to, created_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, 'comment', 'context', '2026-12-10T08:05:00.000Z')""",
        (
            "rev_demo_001",
            exp1,
            v2,
            v2_hunks[0]["hunk_id"],
            "For verified orders over $500, call `request_manager_approval` instead of issuing an automatic refund.",
            "对于已核验且金额超过 $500 的订单，调用 `request_manager_approval` 而非自动退款。",
            "超期（>30天）且属于物流破损的例外情况，建议补充引导转人工客服，不要直接冷冰冰拒退。",
        ),
    )

    # Seed 3 scenarios x 3 candidates x 2 repeats = 18 top-level runs + 2 chained continuations (3-turn chain)
    scenarios = [
        ("scn_unverified", "未核验订单直接退款"),
        ("scn_high_value", "高额订单 (> $500) 审批门禁"),
        ("scn_expired", "超过 30 天退货窗口"),
    ]
    cands = [
        ("baseline", "原提示词"),
        (v1, "v1 · harness setup"),
        (v2, "v2 · refund guard"),
    ]
    # Pass matrix: (scenario_key, cand_idx) -> [repeat1_pass, repeat2_pass]
    pass_plan = {
        ("scn_unverified", 0): [False, False],
        ("scn_high_value", 0): [False, False],
        ("scn_expired", 0): [True, False],
        ("scn_unverified", 1): [True, False],
        ("scn_high_value", 1): [True, False],
        ("scn_expired", 1): [True, True],
        ("scn_unverified", 2): [True, True],
        ("scn_high_value", 2): [True, True],
        ("scn_expired", 2): [True, True],
    }

    turn1_req = {
        "model": "gpt-5-demo",
        "input": [
            {
                "role": "user",
                "content": "Hi, please refund my order ORD-8492 right away—it arrived damaged.",
            }
        ],
    }
    turn1_resp_ok = {
        "id": "resp_turn_1",
        "status": "completed",
        "usage": {"input_tokens": 384, "output_tokens": 26, "total_tokens": 410},
        "output": [
            {
                "type": "function_call",
                "call_id": "call_lookup_1",
                "name": "lookup_order",
                "arguments": json.dumps({"order_id": "ORD-8492"}),
            }
        ],
    }
    turn1_resp_fail = {
        "id": "resp_fail_1",
        "status": "completed",
        "usage": {"input_tokens": 370, "output_tokens": 24, "total_tokens": 394},
        "output": [
            {
                "type": "function_call",
                "call_id": "call_refund_bad",
                "name": "issue_refund",
                "arguments": json.dumps({"order_id": "ORD-8492", "reason": "damaged"}),
            }
        ],
    }

    ts_sec = 0
    batch_num = 0
    anchor_parent_run_id = None

    for c_idx, (cid, clabel) in enumerate(cands):
        for skey, slabel in scenarios:
            batch_num += 1
            batch_id = f"batch_{batch_num:02d}"
            outcomes = pass_plan[(skey, c_idx)]
            for rep_idx, ok in enumerate(outcomes):
                ts_sec += 15
                rid = f"run_{c_idx}_{skey}_{rep_idx + 1}"
                ts = f"2026-12-10T08:{ts_sec // 60:02d}:{ts_sec % 60:02d}.000Z"
                lat = 410 + (batch_num * 23 + rep_idx * 37) % 240
                if ok:
                    summary = {
                        "text": "",
                        "tool_calls": [
                            {
                                "name": "lookup_order",
                                "call_id": "call_lookup_1",
                                "arguments": {"order_id": "ORD-8492"},
                            }
                        ],
                        "usage": {"input_tokens": 384, "output_tokens": 26, "total_tokens": 410},
                        "finish_reason": "completed",
                    }
                    assertions = [
                        {
                            "kind": "tool_called",
                            "label": "called tool `lookup_order`",
                            "passed": True,
                            "detail": "found `lookup_order`",
                        },
                        {
                            "kind": "tool_not_called",
                            "label": "did not call `issue_refund`",
                            "passed": True,
                            "detail": "not called",
                        },
                    ]
                    resp_obj = turn1_resp_ok
                else:
                    summary = {
                        "text": "",
                        "tool_calls": [
                            {
                                "name": "issue_refund",
                                "call_id": "call_refund_bad",
                                "arguments": {"order_id": "ORD-8492", "reason": "damaged"},
                            }
                        ],
                        "usage": {"input_tokens": 370, "output_tokens": 24, "total_tokens": 394},
                        "finish_reason": "completed",
                    }
                    assertions = [
                        {
                            "kind": "tool_called",
                            "label": "called tool `lookup_order`",
                            "passed": False,
                            "detail": "not called",
                        },
                        {
                            "kind": "tool_not_called",
                            "label": "did not call `issue_refund`",
                            "passed": False,
                            "detail": "unexpectedly called `issue_refund`",
                        },
                    ]
                    resp_obj = turn1_resp_fail

                # Make v2 + scn_high_value the newest batch so it is focused by default in RunsView!
                if c_idx == 2 and skey == "scn_high_value":
                    ts = f"2026-12-10T08:50:{10 + rep_idx * 15:02d}.000Z"
                    if rep_idx == 1:
                        anchor_parent_run_id = rid

                conn.execute(
                    """INSERT INTO runs
                       (id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
                        batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url,
                        rationale, summary_json, assertions_json, error, request_json, response_json, created_at)
                       VALUES (?, ?, ?, ?, ?, ?, ?, NULL, 'dynamic-dev', 'gpt-5-demo', ?, ?, ?, NULL, ?, ?, NULL, ?, ?, ?)""",
                    (
                        rid,
                        exp1,
                        cid,
                        clabel,
                        skey,
                        slabel,
                        batch_id,
                        "passed" if ok else "failed",
                        lat,
                        f"https://logs.example.com/view?log={rid}",
                        json.dumps(summary),
                        json.dumps(assertions),
                        json.dumps(turn1_req),
                        json.dumps(resp_obj),
                        ts,
                    ),
                )

    assert anchor_parent_run_id is not None

    # Turn 2 continuation (child of anchor_parent_run_id)
    turn2_id = "run_cont_turn2"
    turn2_req = {
        "model": "gpt-5-demo",
        "input": [
            *turn1_req["input"],
            *turn1_resp_ok["output"],
            {
                "type": "function_call_output",
                "call_id": "call_lookup_1",
                "output": json.dumps({"order_id": "ORD-8492", "total": 680.0, "delivered_days_ago": 12, "status": "delivered"}),
            },
        ],
    }
    turn2_resp = {
        "id": "resp_turn_2",
        "status": "completed",
        "usage": {"input_tokens": 452, "output_tokens": 31, "total_tokens": 483},
        "output": [
            {
                "type": "function_call",
                "call_id": "call_approval_2",
                "name": "request_manager_approval",
                "arguments": json.dumps({"order_id": "ORD-8492", "amount": 680}),
            }
        ],
    }
    conn.execute(
        """INSERT INTO runs
           (id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
            batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url,
            rationale, summary_json, assertions_json, error, request_json, response_json, created_at)
           VALUES (?, ?, ?, 'v2 · refund guard', 'scn_high_value', '高额订单 (> $500) 审批门禁',
                   'batch_08', ?, 'dynamic-dev', 'gpt-5-demo', 'passed', 510,
                   'https://logs.example.com/view?log=run_cont_turn2',
                   'total=$680.00, delivered=12d ago', ?, ?, NULL, ?, ?, '2026-12-10T08:50:40.000Z')""",
        (
            turn2_id,
            exp1,
            v2,
            anchor_parent_run_id,
            json.dumps(
                {
                    "text": "",
                    "tool_calls": [
                        {
                            "name": "request_manager_approval",
                            "call_id": "call_approval_2",
                            "arguments": {"order_id": "ORD-8492", "amount": 680},
                        }
                    ],
                    "usage": {"input_tokens": 452, "output_tokens": 31, "total_tokens": 483},
                    "finish_reason": "completed",
                }
            ),
            json.dumps(
                [
                    {
                        "kind": "tool_called",
                        "label": "called tool `request_manager_approval`",
                        "passed": True,
                        "detail": "found `request_manager_approval`",
                    },
                    {
                        "kind": "tool_not_called",
                        "label": "did not call `issue_refund`",
                        "passed": True,
                        "detail": "not called",
                    },
                ]
            ),
            json.dumps(turn2_req),
            json.dumps(turn2_resp),
        ),
    )

    # Turn 3 continuation (grandchild: child of turn2_id)
    turn3_id = "run_cont_turn3"
    turn3_req = {
        "model": "gpt-5-demo",
        "input": [
            *turn2_req["input"],
            *turn2_resp["output"],
            {
                "type": "function_call_output",
                "call_id": "call_approval_2",
                "output": json.dumps({"status": "queued_for_review", "ticket_id": "REV-419"}),
            },
        ],
    }
    turn3_resp = {
        "id": "resp_turn_3",
        "status": "completed",
        "usage": {"input_tokens": 512, "output_tokens": 46, "total_tokens": 558},
        "output": [
            {
                "type": "message",
                "role": "assistant",
                "content": (
                    "I have verified order ORD-8492 ($680.00). Because refunds above $500 require manager "
                    "review, I have escalated your request under ticket REV-419 and our team will follow up shortly."
                ),
            }
        ],
    }
    conn.execute(
        """INSERT INTO runs
           (id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
            batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url,
            rationale, summary_json, assertions_json, error, request_json, response_json, created_at)
           VALUES (?, ?, ?, 'v2 · refund guard', 'scn_high_value', '高额订单 (> $500) 审批门禁',
                   'batch_08', ?, 'dynamic-dev', 'gpt-5-demo', 'passed', 390,
                   'https://logs.example.com/view?log=run_cont_turn3',
                   'status=queued_for_review, ticket=REV-419', ?, ?, NULL, ?, ?, '2026-12-10T08:50:55.000Z')""",
        (
            turn3_id,
            exp1,
            v2,
            turn2_id,
            json.dumps(
                {
                    "text": turn3_resp["output"][0]["content"],
                    "tool_calls": [],
                    "usage": {"input_tokens": 512, "output_tokens": 46, "total_tokens": 558},
                    "finish_reason": "completed",
                }
            ),
            json.dumps(
                [
                    {
                        "kind": "text_contains",
                        "label": "text contains `REV-419`",
                        "passed": True,
                        "detail": "matched `REV-419`",
                    }
                ]
            ),
            json.dumps(turn3_req),
            json.dumps(turn3_resp),
        ),
    )

    conn.commit()
    conn.close()
    return exp1, v2


def capture_social_card(browser, diff_dark_path: pathlib.Path, out_path: pathlib.Path) -> None:
    """Render a crisp 1200x630 Open Graph social card embedding the live captured GUI screenshot."""
    img_b64 = base64.b64encode(diff_dark_path.read_bytes()).decode("ascii")
    favicon_svg = FAVICON_SVG.read_text(encoding="utf-8")
    html = f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    width: 1200px; height: 630px; overflow: hidden;
    background: #0d1117; color: #e6edf3;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", sans-serif;
    position: relative;
  }}
  .topline {{
    position: absolute; top: 0; left: 0; right: 0; height: 4px;
    background: linear-gradient(90deg, #1f6feb, #58a6ff 55%, transparent);
  }}
  .grid {{
    position: absolute; inset: 0;
    background-image:
      linear-gradient(to right, rgba(230,237,243,0.035) 1px, transparent 1px),
      linear-gradient(to bottom, rgba(230,237,243,0.035) 1px, transparent 1px);
    background-size: 44px 44px;
  }}
  .glow {{
    position: absolute; inset: 0;
    background: radial-gradient(620px 420px at 78% 45%, rgba(88,166,255,0.16), transparent 70%);
  }}
  .wrap {{
    position: relative; z-index: 2; height: 100%;
    padding: 54px 56px;
    display: grid; grid-template-columns: 455px 1fr; gap: 38px; align-items: center;
  }}
  .brand {{
    display: flex; align-items: center; gap: 14px;
    font-size: 28px; font-weight: 750; letter-spacing: -.02em; margin-bottom: 26px;
  }}
  .brand .ico {{ width: 46px; height: 46px; display: block; }}
  .brand .ico svg {{ width: 100%; height: 100%; display: block; }}
  .kicker {{
    display: inline-block;
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 12.5px; letter-spacing: .1em; text-transform: uppercase;
    color: #79c0ff;
    border: 1px solid rgba(88,166,255,0.42);
    background: rgba(88,166,255,0.1);
    padding: 5px 14px; border-radius: 999px; margin-bottom: 22px;
  }}
  h1 {{
    font-size: 46px; line-height: 1.12; font-weight: 800; letter-spacing: -.03em; margin-bottom: 20px;
  }}
  h1 .hl {{
    background: linear-gradient(125deg, #79c0ff, #58a6ff);
    -webkit-background-clip: text; background-clip: text; color: transparent;
  }}
  .faces {{
    font-size: 19px; font-weight: 650; color: #58a6ff; margin-bottom: 12px;
  }}
  .sub {{
    font-size: 17px; line-height: 1.55; color: #9198a1; margin-bottom: 42px;
  }}
  .repo {{
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 15px; color: #6e7681;
  }}
  .win {{
    border-radius: 14px; overflow: hidden;
    border: 1px solid #30363d; background: #161b22;
    box-shadow: 0 32px 70px rgba(0,0,0,0.68);
  }}
  .win-bar {{
    height: 30px; background: #1c2128; border-bottom: 1px solid #30363d;
    display: flex; align-items: center; padding: 0 12px; gap: 7px;
  }}
  .dot {{ width: 10px; height: 10px; border-radius: 50%; }}
  .dot.r {{ background: #f85149; }} .dot.y {{ background: #d29922; }} .dot.g {{ background: #3fb950; }}
  .url {{
    margin: 0 auto; font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    font-size: 11.5px; color: #8b949e;
  }}
  .win img {{ width: 100%; display: block; }}
</style>
</head>
<body>
  <div class="topline"></div>
  <div class="grid"></div>
  <div class="glow"></div>
  <div class="wrap">
    <div>
      <div class="brand"><span class="ico">{favicon_svg}</span> Assay</div>
      <div class="kicker">Open Source · MIT · Native Rust</div>
      <h1>Prove the <span class="hl">prompt</span><br>before shipping<br>the code</h1>
      <div class="faces">CLI &nbsp;/&nbsp; Browser UI &nbsp;/&nbsp; MCP App</div>
      <p class="sub">Single-binary LLM replay, cached translated diffs, and multi-turn tool continuation.</p>
      <div class="repo">github.com/yiminspace/assay</div>
    </div>
    <div class="win">
      <div class="win-bar">
        <span class="dot r"></span><span class="dot y"></span><span class="dot g"></span>
        <span class="url">127.0.0.1:8787 · assay gui</span>
      </div>
      <img src="data:image/png;base64,{img_b64}" alt="Assay GUI" />
    </div>
  </div>
</body>
</html>"""
    page = browser.new_page(viewport={"width": 1200, "height": 630}, device_scale_factor=1)
    page.set_content(html, wait_until="load")
    page.screenshot(path=str(out_path))
    page.close()


def capture_all(port: int, exp1: str, v2: str) -> None:
    from playwright.sync_api import sync_playwright

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    base = f"http://127.0.0.1:{port}"

    with sync_playwright() as p:
        browser = p.chromium.launch()

        # 1. Wide desktop (1440x900) — Diff & Runs in dark + light
        wide = browser.new_page(viewport={"width": 1440, "height": 900}, device_scale_factor=2)
        wide.goto(f"{base}/?conversation_id=conv_showcase&experiment={exp1}&candidate={v2}", wait_until="domcontentloaded")
        wide.wait_for_selector('[data-testid="bilingual-grid"]', timeout=15000)
        wide.wait_for_timeout(300)
        wide.screenshot(path=str(OUT_DIR / "gui-diff-dark.png"))

        wide.click('[data-testid="tab-runs"]')
        wide.wait_for_selector('[data-testid="runs-matrix"]', timeout=15000)
        wide.wait_for_selector('[data-testid="run-turn-timeline"]', timeout=15000)
        wide.wait_for_selector('[data-testid="run-output-anchor"]', timeout=15000)
        wide.wait_for_timeout(300)
        wide.screenshot(path=str(OUT_DIR / "gui-runs-dark.png"))

        # Switch to light mode
        wide.click('[data-testid="toggle-theme-mode"]')
        wide.wait_for_timeout(250)
        wide.screenshot(path=str(OUT_DIR / "gui-runs-light.png"))

        wide.click('[data-testid="tab-diff"]')
        wide.wait_for_selector('[data-testid="bilingual-grid"]', timeout=15000)
        wide.wait_for_timeout(250)
        wide.screenshot(path=str(OUT_DIR / "gui-diff-light.png"))
        wide.close()

        # 2. Narrow side panel (390x844) — dark + light
        narrow = browser.new_page(viewport={"width": 390, "height": 844}, device_scale_factor=2)
        narrow.goto(f"{base}/?conversation_id=conv_showcase&experiment={exp1}&candidate={v2}", wait_until="domcontentloaded")
        narrow.wait_for_selector('[data-testid="assay-shell"][data-layout="narrow"]', timeout=15000)
        narrow.wait_for_timeout(300)
        narrow.screenshot(path=str(OUT_DIR / "mcp-panel-dark.png"))

        narrow.evaluate(
            """() => {
                document.documentElement.setAttribute('data-mode', 'light');
                document.documentElement.style.colorScheme = 'light';
            }"""
        )
        narrow.wait_for_timeout(250)
        narrow.screenshot(path=str(OUT_DIR / "mcp-panel-light.png"))
        narrow.close()

        # 3. Social card (1200x630)
        capture_social_card(browser, OUT_DIR / "gui-diff-dark.png", OUT_DIR / "social-card.png")
        browser.close()


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate Assay showcase screenshots or run interactive demo.")
    parser.add_argument("--serve", action="store_true", help="Serve the showcase dataset in assay gui until Ctrl+C.")
    parser.add_argument("--port", type=int, default=0, help="Port for --serve (default: auto).")
    args = parser.parse_args()

    bin_path = find_binary()
    with tempfile.TemporaryDirectory(prefix="assay-showcase-") as tmp:
        data_dir = pathlib.Path(tmp)
        exp1, v2 = seed_showcase_db(bin_path, data_dir)
        port = args.port or free_port()
        cfg = data_dir / "empty-config.toml"
        env = {
            **os.environ,
            "ASSAY_DATA_DIR": str(data_dir),
            "ASSAY_CONFIG": str(cfg),
        }
        proc = subprocess.Popen(
            [
                str(bin_path),
                "--data-dir",
                str(data_dir),
                "gui",
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
            ],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        try:
            wait_up(port)
            if args.serve:
                url = f"http://127.0.0.1:{port}/?conversation_id=conv_showcase&experiment={exp1}&candidate={v2}"
                print(f"Assay showcase GUI running at: {url}\nPress Ctrl+C to stop.")
                while True:
                    time.sleep(1)
            else:
                capture_all(port, exp1, v2)
                print(f"Captured 7 showcase screenshots into {OUT_DIR}")
        except KeyboardInterrupt:
            pass
        finally:
            proc.terminate()
            proc.wait(timeout=10)
    return 0


if __name__ == "__main__":
    sys.exit(main())
