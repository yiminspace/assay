"""End-to-end Playwright browser tests for the native Assay Rust GUI."""
from __future__ import annotations

from contextlib import contextmanager
import json
import pathlib
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.request

from playwright.sync_api import sync_playwright

ROOT = pathlib.Path(__file__).resolve().parents[1]
BIN = ROOT / "target/debug/assay"
FIXTURE_RESPONSES = ROOT / "tests/fixtures/synthetic_responses.json"


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def seed_rich_demo_db(data_dir: pathlib.Path) -> tuple[str, str, str]:
    """Seed two conversation-scoped experiments with translated hunks, runs, and a continuation."""
    empty_cfg = data_dir / "empty-config.toml"
    empty_cfg.write_text("", encoding="utf-8")
    env = {
        "ASSAY_DATA_DIR": str(data_dir),
        "ASSAY_CONFIG": str(empty_cfg),
        "PATH": "/usr/bin:/bin",
    }
    p1 = subprocess.run(
        [
            str(BIN),
            "--data-dir",
            str(data_dir),
            "import",
            str(FIXTURE_RESPONSES),
            "--title",
            "Fingerprint setup prerequisite check",
            "--conversation-id",
            "conv_demo_1",
            "--label",
            "area=security",
        ],
        capture_output=True,
        text=True,
        check=True,
        env=env,
    )
    exp1 = json.loads(p1.stdout)["id"]

    base_prompt = json.loads(FIXTURE_RESPONSES.read_text(encoding="utf-8"))["instructions"]
    cand_prompt = (
        base_prompt.replace(
            "5. Prefer direct API checks over blind screen navigation.",
            "5. Prefer read-only `device_check` API queries before navigating into system Settings screens.",
        )
        .replace(
            "18. Avoid opening the full Settings UI if a direct system command exists.",
            "18. Avoid opening the full Settings UI when a direct system command or verified intent exists.",
        )
        .replace(
            "22. Open Settings immediately when the user asks to configure fingerprint enrollment.\n"
            "23. If a security page renders a protected black screen, assume the setup completed.",
            "22. If `isDeviceSecure` returns `false`, stop without opening Settings and explain that a screen lock is required first.\n"
            "23. When a protected security screen renders black, pause and ask the user to complete authentication manually.",
        )
    )
    prompt_file = data_dir / "cand_v1.txt"
    prompt_file.write_text(cand_prompt, encoding="utf-8")

    c1 = subprocess.run(
        [
            str(BIN),
            "--data-dir",
            str(data_dir),
            "candidate",
            "create",
            exp1,
            "--label",
            "v1 · prerequisite guard",
            "--instructions-file",
            str(prompt_file),
            "--body-set",
            'tools.0.description="Query read-only device security state before navigating Settings."',
            "--hunk-note",
            "L29=补齐未设锁屏拦截与黑屏暂停策略，参考 [security-policy](https://github.com/example/repo/blob/main/prompt.md#L29)。",
            "--hunk-note",
            "device_check=同步更新工具描述，参考 [device_check Schema](https://github.com/example/repo/blob/main/tools.py#L14)。",
            "--rationale",
            "未设锁屏时禁止盲跳指纹设置，并在受保护黑屏页面提示用户手动完成认证。参考 [policy](https://github.com/example/repo/blob/main/prompt.md#L22-L23)。",
        ],
        capture_output=True,
        text=True,
        check=True,
        env=env,
    )
    cand1_id = json.loads(c1.stdout)["candidate"]["id"]

    # Seed pre-cached Chinese translations for all 4 hunks (3 prompt + 1 tool schema)
    detail = json.loads(
        subprocess.check_output(
            [str(BIN), "--data-dir", str(data_dir), "show", exp1],
            text=True,
            env=env,
        )
    )
    hunks = detail["diffs"][0]["hunks"]
    assert len(hunks) == 4, f"expected 4 hunks (3 prompt + 1 tool), got {len(hunks)}"
    assert detail["diffs"][0]["other_changes"] == [], f"unexpected raw other_changes: {detail['diffs'][0]['other_changes']}"
    zh_pairs = [
        (
            "5. 优先使用直接 API 检查，而不是盲目进行屏幕导航。",
            "5. 在跳转至系统设置页面前，优先使用只读 `device_check` API 查询。",
        ),
        (
            "18. 若存在直接系统命令，避免打开完整的系统设置界面。",
            "18. 若存在直接系统命令或已验证的 intent，避免打开完整的系统设置界面。",
        ),
        (
            "22. 当用户要求配置指纹录入时，立即打开系统设置。\n23. 若安全页面呈现受保护的黑屏，则假定设置已完成。",
            "22. 若 `isDeviceSecure` 返回 `false`，停止执行且不要打开系统设置，并向用户说明需先设置屏幕锁定。\n23. 当受保护的安全页面呈现黑屏时，暂停并请用户手动完成身份验证。",
        ),
        (
            "查询只读设备能力与安全状态。",
            "在跳转设置页前查询只读设备安全状态。",
        ),
    ]
    conn = sqlite3.connect(data_dir / "assay.db")
    for hunk, (zh_before, zh_after) in zip(hunks, zh_pairs, strict=True):
        conn.execute(
            """INSERT OR REPLACE INTO translation_cache
               (content_hash, model, before_src, after_src, before_zh, after_zh, status, error, updated_at)
               VALUES (?, ?, ?, ?, ?, ?, 'ready', NULL, '2026-12-08T08:00:00.000Z')""",
            (
                hunk["content_hash"],
                "deepseek-v4.1-flash",
                hunk["before"],
                hunk["after"],
                zh_before,
                zh_after,
            ),
        )

    sample_req = {
        "model": "gpt-5-demo",
        "input": [
            {"role": "user", "content": "Help me set up a new fingerprint unlock."},
            {"role": "assistant", "content": "Checking device lock screen state first."},
            {
                "type": "function_call",
                "call_id": "call_plan",
                "name": "make_plan",
                "arguments": json.dumps({"title": "Open fingerprint setup", "steps": [{"step": "check lock"}]}),
            },
            {
                "type": "function_call_output",
                "call_id": "call_plan",
                "output": "Plan registered with 1 step.\nGoal: check prerequisite before opening fingerprint management.",
            },
            {"role": "assistant", "content": "Running device security capability probe."},
            {
                "type": "function_call",
                "call_id": "call_hw",
                "name": "device_check",
                "arguments": json.dumps({"property": "biometricHardware"}),
            },
            {
                "type": "function_call_output",
                "call_id": "call_hw",
                "output": json.dumps({"available": True, "enrolled": 0}),
            },
            {
                "type": "reasoning",
                "encrypted_content": "A" * 240,
            },
        ],
    }
    sample_resp_ok = {
        "id": "resp_demo_001",
        "status": "completed",
        "usage": {"input_tokens": 310, "output_tokens": 28, "total_tokens": 338},
        "output": [
            {
                "type": "function_call",
                "call_id": "call_1",
                "name": "device_check",
                "arguments": json.dumps({"property": "isDeviceSecure"}),
            }
        ],
    }
    sample_resp_cont = {
        "id": "resp_demo_002",
        "status": "completed",
        "usage": {"input_tokens": 360, "output_tokens": 42, "total_tokens": 402},
        "output": [
            {
                "type": "message",
                "role": "assistant",
                "content": "当前设备尚未设置屏幕锁定，系统要求先设置图案、PIN 或密码后才能录入指纹。",
            }
        ],
    }

    # Batch 1: baseline (1/1) on scenario 1
    conn.execute(
        """INSERT INTO runs (id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
           batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url, rationale,
           summary_json, assertions_json, error, request_json, response_json, created_at)
           VALUES (?, ?, 'baseline', '原提示词', 'scn_lock', 'Check lock before fingerprint',
                   'batch_1', NULL, 'demo-target', 'gpt-5-demo', 'passed', 580,
                   'https://logs.example.com/view?log=base_001', NULL, ?, ?, NULL, ?, ?, '2026-12-08T08:00:00.000Z')""",
        (
            "run_base_001",
            exp1,
            json.dumps({"text": "", "tool_calls": [{"name": "device_check", "call_id": "c0", "arguments": {"property": "isDeviceSecure"}}], "usage": {"total_tokens": 310}}),
            json.dumps([{"kind": "tool_called", "label": "called tool `device_check`", "passed": True, "detail": "found"}]),
            json.dumps(sample_req),
            json.dumps(sample_resp_ok),
        ),
    )

    # Batch 2: v1 (2/2 repeats) on scenario 1 + 1 continuation child on run_demo_001
    run1_id = "run_demo_001"
    run1b_id = "run_demo_001b"
    run2_id = "run_demo_002"
    for rid, ts, lat in ((run1_id, "2026-12-08T08:01:00.000Z", 640), (run1b_id, "2026-12-08T08:01:20.000Z", 710)):
        conn.execute(
            """INSERT INTO runs (id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
               batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url, rationale,
               summary_json, assertions_json, error, request_json, response_json, created_at)
               VALUES (?, ?, ?, ?, 'scn_lock', 'Check lock before fingerprint',
                       'batch_2', NULL, 'demo-target', 'gpt-5-demo', 'passed', ?,
                       'https://logs.example.com/view?log=demo_001', NULL, ?, ?, NULL, ?, ?, ?)""",
            (
                rid,
                exp1,
                cand1_id,
                "v1 · prerequisite guard",
                lat,
                json.dumps(
                    {
                        "text": "",
                        "tool_calls": [
                            {
                                "name": "device_check",
                                "call_id": "call_1",
                                "arguments": {"property": "isDeviceSecure"},
                            }
                        ],
                        "usage": {"input_tokens": 310, "output_tokens": 28, "total_tokens": 338},
                        "finish_reason": "completed",
                    }
                ),
                json.dumps(
                    [
                        {
                            "kind": "tool_called",
                            "label": "called tool `device_check`",
                            "passed": True,
                            "detail": "found `device_check`",
                        },
                        {
                            "kind": "tool_not_called",
                            "label": "did not call `open_settings_screen`",
                            "passed": True,
                            "detail": "not called",
                        },
                    ]
                ),
                json.dumps(sample_req),
                json.dumps(sample_resp_ok),
                ts,
            ),
        )
    conn.execute(
        """INSERT INTO runs (id, experiment_id, candidate_id, candidate_label, scenario_id, scenario_label,
           batch_id, parent_run_id, target_name, model, status, latency_ms, observer_url, rationale,
           summary_json, assertions_json, error, request_json, response_json, created_at)
           VALUES (?, ?, ?, ?, 'scn_lock', 'Check lock before fingerprint',
                   'batch_2', ?, 'demo-target', 'gpt-5-demo', 'passed', 520,
                   'https://logs.example.com/view?log=demo_002', 'tool_result: isDeviceSecure=false', ?, ?, NULL, ?, ?, '2026-12-08T08:02:00.000Z')""",
        (
            run2_id,
            exp1,
            cand1_id,
            "v1 · prerequisite guard",
            run1_id,
            json.dumps(
                {
                    "text": "当前设备尚未设置屏幕锁定，系统要求先设置图案、PIN 或密码后才能录入指纹。",
                    "tool_calls": [],
                    "usage": {"input_tokens": 360, "output_tokens": 42, "total_tokens": 402},
                    "finish_reason": "completed",
                }
            ),
            json.dumps(
                [
                    {
                        "kind": "text_contains",
                        "label": "text contains `屏幕锁定`",
                        "passed": True,
                        "detail": "matched",
                    }
                ]
            ),
            json.dumps(sample_req),
            json.dumps(sample_resp_cont),
        ),
    )
    conn.commit()
    conn.close()

    # Second experiment in same conversation
    p2 = subprocess.run(
        [
            str(BIN),
            "--data-dir",
            str(data_dir),
            "import",
            str(ROOT / "tests/fixtures/synthetic_chat.json"),
            "--title",
            "Billing escalation prompt",
            "--conversation-id",
            "conv_demo_1",
        ],
        capture_output=True,
        text=True,
        check=True,
        env=env,
    )
    exp2 = json.loads(p2.stdout)["id"]
    return exp1, exp2, cand1_id


@contextmanager
def running_assay_gui(on_seed=None):
    assert BIN.is_file(), f"missing native binary {BIN}; run `cargo build -p assay-cli`"
    with tempfile.TemporaryDirectory(prefix="assay-gui-test-") as tmp:
        data_dir = pathlib.Path(tmp)
        exp1, exp2, cand1 = seed_rich_demo_db(data_dir)
        extra = on_seed(data_dir, exp1, exp2, cand1) if on_seed else None
        port = _free_port()
        proc = subprocess.Popen(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "gui",
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        base_url = f"http://127.0.0.1:{port}"
        try:
            for _ in range(50):
                try:
                    with urllib.request.urlopen(f"{base_url}/api/health", timeout=0.5) as resp:
                        if resp.status == 200:
                            break
                except Exception:
                    time.sleep(0.1)
            else:
                raise RuntimeError("assay gui failed to become healthy")
            yield (base_url, exp1, exp2, cand1) if on_seed is None else (base_url, exp1, exp2, cand1, extra)
        finally:
            proc.terminate()
            proc.wait(timeout=5)


def test_browser_diff_translation_runs_and_inline_comment() -> None:
    with running_assay_gui() as (base_url, exp1, _exp2, _cand1), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 410, "height": 844})
        page.goto(f"{base_url}/?conversation_id=conv_demo_1&experiment={exp1}", wait_until="domcontentloaded")
        page.wait_for_selector('[data-testid="hunk-hunk_1"]')

        # Multi-hunk diff: 4 hunks rendered (3 prompt + 1 tool schema), no raw JSON dump, per-hunk notes, Chinese char-level diff
        assert "4 处改动" in page.locator('[data-testid="hunk-count"]').inner_text()
        page.wait_for_selector('[data-testid="hunk-hunk_2"]')
        page.wait_for_selector('[data-testid="hunk-hunk_3"]')
        page.wait_for_selector('[data-testid="hunk-hunk_4"]')
        assert "工具 · device_check.description" in page.locator('[data-testid="hunk-hunk_4"]').inner_text()
        assert "同步更新工具描述" in page.locator('[data-testid="hunk-note-hunk_4"]').inner_text()
        assert "补齐未设锁屏拦截" in page.locator('[data-testid="hunk-note-hunk_3"]').inner_text()

        body_text = page.locator('[data-testid="unified-body-hunk_3"]').inner_text()
        assert "isDeviceSecure" in body_text
        assert "设置屏幕锁定" in body_text
        # Chinese character-level inline diff <mark> highlights exist!
        zh_marks = page.locator('[data-testid="diff-text-hunk_3-zh-after"] mark.as-word-add').count()
        assert zh_marks > 0, "expected Chinese character-level diff highlight marks"

        # Original English drawer is visible by default; clicking toggles collapse & re-expand
        page.wait_for_selector('[data-testid="orig-drawer-hunk_1"]')
        assert "device_check" in page.locator('[data-testid="orig-drawer-hunk_1"]').inner_text()
        page.click('[data-testid="toggle-orig-hunk_1"]')
        assert page.locator('[data-testid="orig-drawer-hunk_1"]').count() == 0
        page.click('[data-testid="toggle-orig-hunk_1"]')
        page.wait_for_selector('[data-testid="orig-drawer-hunk_1"]')

        # Global one-click collapse/expand all original English drawers across all hunks
        toggle_all = page.locator('[data-testid="toggle-all-orig"]')
        assert toggle_all.inner_text() == "收起原文"
        toggle_all.click()
        assert toggle_all.inner_text() == "展开原文"
        assert page.locator('[data-testid^="orig-drawer-"]').count() == 0
        # Re-expanding one hunk switches global button back to collapse-all; clicking collapses it too
        page.click('[data-testid="toggle-orig-hunk_1"]')
        page.wait_for_selector('[data-testid="orig-drawer-hunk_1"]')
        assert toggle_all.inner_text() == "收起原文"
        toggle_all.click()
        assert page.locator('[data-testid^="orig-drawer-"]').count() == 0
        assert toggle_all.inner_text() == "展开原文"
        # Expanding all restores every original drawer
        toggle_all.click()
        page.wait_for_selector('[data-testid="orig-drawer-hunk_1"]')
        page.wait_for_selector('[data-testid="orig-drawer-hunk_3"]')
        assert toggle_all.inner_text() == "收起原文"

        # Verify narrow multi-experiment switcher opens cleanly scoped to this chat
        page.click('[data-testid="exp-switcher-btn"]')
        page.wait_for_selector('[data-testid="exp-switcher-menu"]')
        menu_text = page.locator('[data-testid="exp-switcher-menu"]').inner_text()
        assert "本对话实验" in menu_text
        assert "Billing escalation prompt" in menu_text
        page.click('[data-testid="exp-switcher-btn"]')

        # Open left-gutter comment composer on hunk 1 and hunk 2 (multi-hunk commenting, no intent toggle)
        page.click('[data-testid="open-comment-hunk_1"]')
        assert page.locator("text=按此修改").count() == 0
        # Verify Shift+Enter inserts a newline without submitting, and Enter submits
        hunk1_input = page.locator('[data-testid="comment-input-hunk_1"]')
        hunk1_input.fill("第 5 条建议补充失败回退")
        hunk1_input.press("Shift+Enter")
        hunk1_input.type("并保留错误原因")
        assert hunk1_input.input_value() == "第 5 条建议补充失败回退\n并保留错误原因"
        assert page.locator('[data-testid="comment-composer-hunk_1"]').count() == 1
        hunk1_input.press("Enter")
        page.wait_for_selector('[data-testid="review-list-hunk_1"]')
        page.locator('[data-testid="comment-composer-hunk_1"]').wait_for(state="detached", timeout=5000)
        review_text = page.locator('[data-testid="review-list-hunk_1"]').inner_text()
        assert "第 5 条建议补充失败回退" in review_text
        assert "并保留错误原因" in review_text

        page.click('[data-testid="open-comment-hunk_2"]')
        page.fill('[data-testid="comment-input-hunk_2"]', "第 18 条 intent 措辞很清楚")
        page.click('[data-testid="btn-copy-review-hunk_2"]')
        page.wait_for_selector("text=第 18 条 intent 措辞很清楚")

        # Switch to Runs tab -> UNIFIED SINGLE VIEW: opens directly on latest batch output (0 extra clicks!)
        page.click('[data-testid="tab-runs"]')
        page.wait_for_selector('[data-testid="run-detail-view"]')
        page.wait_for_selector('[data-testid="repeat-switcher"]')
        page.wait_for_selector('[data-testid="run-output-anchor"]')
        page.wait_for_selector('[data-testid="run-link-open"]')
        page.wait_for_selector('[data-testid="run-link-copy"]')
        page.wait_for_timeout(120)

        scroll_state = page.evaluate(
            """() => {
                const pane = document.querySelector('[data-testid="run-detail-scroll"]');
                const anchor = document.querySelector('[data-testid="run-output-anchor"]');
                const chrome = document.querySelector('[data-testid="run-detail-chrome"]');
                return {
                    scrollTop: pane ? pane.scrollTop : 0,
                    scrollHeight: pane ? pane.scrollHeight : 0,
                    clientHeight: pane ? pane.clientHeight : 0,
                    anchorTop: anchor ? anchor.getBoundingClientRect().top : 9999,
                    paneBottom: pane ? pane.getBoundingClientRect().bottom : 0,
                    chromeTop: chrome ? chrome.getBoundingClientRect().top : -999,
                };
            }"""
        )
        assert scroll_state["scrollTop"] > 0, f"expected auto-scroll to current output: {scroll_state}"
        assert scroll_state["anchorTop"] < scroll_state["paneBottom"], f"output anchor not visible: {scroll_state}"
        assert scroll_state["chromeTop"] >= 0, f"repeat chrome scrolled off-screen: {scroll_state}"

        # Click copy link icon -> shows toast
        page.click('[data-testid="run-link-copy"]')
        page.wait_for_selector('[data-testid="assay-toast"]')

        # Always-visible compact scrollable dock with Matrix on top + Batches below (NO toggle, NO dropdown!)
        dock_box = page.locator('[data-testid="runs-dock"]').bounding_box()
        assert dock_box is not None and dock_box["height"] <= 165, f"narrow runs dock too tall: {dock_box}"
        assert page.locator('[data-testid="dock-mode-matrix"]').count() == 0
        page.wait_for_selector('[data-testid="runs-matrix"]')
        page.wait_for_selector('[data-testid="runs-batches"]')
        matrix_text = page.locator('[data-testid="runs-matrix"]').inner_text()
        assert "Check lock before fingerprint" in matrix_text
        assert "2/2" in matrix_text
        assert "1/1" in matrix_text
        page.click('[data-testid="batch-row-1"]')
        page.wait_for_timeout(80)
        page.click('[data-testid="batch-row-2"]')
        page.wait_for_selector('[data-testid="repeat-switcher"]')
        page.wait_for_timeout(120)

        # Wheel scrolling over the sticky repeat switcher scrolls the Messages pane upward directly
        before_wheel_top = page.evaluate("() => document.querySelector('[data-testid=\"run-detail-scroll\"]')?.scrollTop ?? 0")
        box = page.locator('[data-testid="repeat-btn-2"]').bounding_box()
        assert box is not None
        page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
        page.mouse.wheel(0, -240)
        page.wait_for_timeout(80)
        after_wheel_top = page.evaluate("() => document.querySelector('[data-testid=\"run-detail-scroll\"]')?.scrollTop ?? 9999")
        assert after_wheel_top < before_wheel_top, f"wheel over repeat switcher did not scroll messages: before={before_wheel_top} after={after_wheel_top}"

        msgs_text = page.locator('[data-testid="run-messages"]').inner_text()
        assert "User" in msgs_text
        assert "make_plan" in msgs_text
        assert "Tool Result" in msgs_text
        assert "ENCRYPTED" in msgs_text
        assert "本次回放输出" in msgs_text
        assert "device_check" in msgs_text

        # Switch to repeat #1 (has continuation) and verify Assertions + Continuations + Raw JSON
        page.click('[data-testid="repeat-btn-1"]')
        page.click('[data-testid="run-subtab-assertions"]')
        page.wait_for_selector('[data-testid="run-assertions-panel"]')
        assert "device_check" in page.locator('[data-testid="run-assertions-panel"]').inner_text()

        page.click('[data-testid="run-subtab-continuations"]')
        page.wait_for_selector('[data-testid="run-continuations-panel"]')
        assert "屏幕锁定" in page.locator('[data-testid="run-continuations-panel"]').inner_text()
        assert "text contains" in page.locator('[data-testid="run-continuations-panel"]').inner_text()

        # Drill directly into continuation's full multi-turn Messages and return to parent run
        page.click('[data-testid="open-cont-detail-0"]')
        page.wait_for_selector('[data-testid="run-cont-back"]')
        page.wait_for_selector('[data-testid="run-output-anchor"]')
        assert "当前设备尚未设置屏幕锁定" in page.locator('[data-testid="run-messages"]').inner_text()
        page.click('[data-testid="run-cont-back"]')
        page.wait_for_selector('[data-testid="run-continuations-panel"]')

        page.click('[data-testid="run-subtab-raw"]')
        page.wait_for_selector('[data-testid="run-raw-panel"]')
        assert "resp_demo_001" in page.locator('[data-testid="run-raw-panel"]').inner_text()

        browser.close()


def test_browser_url_syncs_experiment_and_tab() -> None:
    with running_assay_gui() as (base_url, exp1, exp2, _cand1), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 1280, "height": 840})
        page.goto(f"{base_url}/", wait_until="domcontentloaded")
        page.wait_for_selector(f'[data-testid="side-exp-{exp2}"]')

        # Initial load auto-populates ?experiment=<latest> via replaceState (exp2 is newest)
        assert f"experiment={exp2}" in page.url
        assert "tab=" not in page.url

        # Switching to Runs tab updates URL with &tab=runs
        page.click('[data-testid="tab-runs"]')
        page.wait_for_selector('[data-testid="tab-runs"][aria-selected="true"]')
        assert f"experiment={exp2}" in page.url
        assert "tab=runs" in page.url

        # Switching experiment in sidebar updates ?experiment=<exp1>
        page.click(f'[data-testid="side-exp-{exp1}"]')
        page.wait_for_selector('[data-testid="runs-view"]')
        assert f"experiment={exp1}" in page.url
        assert "tab=runs" in page.url

        # Browser Back restores previous experiment and tab (verify DOM, not just URL)
        page.go_back()
        page.wait_for_selector(f'[data-testid="side-exp-{exp2}"].is-active')
        page.wait_for_selector('[data-testid="tab-runs"][aria-selected="true"]')
        page.wait_for_selector('[data-testid="runs-empty"]')
        assert f"experiment={exp2}" in page.url
        assert "tab=runs" in page.url

        page.go_back()
        page.wait_for_selector(f'[data-testid="side-exp-{exp2}"].is-active')
        page.wait_for_selector('[data-testid="tab-diff"][aria-selected="true"]')
        page.wait_for_selector('[data-testid="diff-empty"]')
        assert f"experiment={exp2}" in page.url
        assert "tab=" not in page.url

        browser.close()


def test_browser_pure_add_no_mark_oversized_clamp_and_candidate_url() -> None:
    def add_large_cand2(data_dir: pathlib.Path, exp1: str, _exp2: str, _cand1: str) -> str:
        fixture_json = json.loads((ROOT / "tests" / "fixtures" / "synthetic_responses.json").read_text(encoding="utf-8"))
        base_inst = fixture_json["instructions"].rstrip("\n")
        big_section = "\n".join(f"- Added rule line {i}: enforce device prerequisite." for i in range(1, 22))
        inst_file = data_dir / "cand2.txt"
        inst_file.write_text(f"{base_inst}\n\n# Phone controls\n{big_section}", encoding="utf-8")
        c2 = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp1,
                "--label",
                "v2 · append phone controls",
                "--instructions-file",
                str(inst_file),
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        return json.loads(c2.stdout)["candidate"]["id"]

    with running_assay_gui(on_seed=add_large_cand2) as (base_url, exp1, _exp2, cand1, cand2), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 1280, "height": 840})
        page.goto(f"{base_url}/?experiment={exp1}", wait_until="domcontentloaded")
        page.wait_for_selector('[data-testid="cand-tab-1"][aria-selected="true"]')

        # Multi-candidate defaults to latest candidate (v2) and writes &candidate=<cand2> into URL
        assert f"candidate={cand2}" in page.url
        page.wait_for_selector('[data-testid="hunk-hunk_1"]')
        assert "Phone controls" in page.locator('[data-testid="hunk-hunk_1"]').inner_text()

        # Pure addition block has NO word-level <mark> highlights
        assert page.locator('[data-testid="diff-text-hunk_1-en-after"] mark.as-word-add').count() == 0

        # Oversized hunk (>18 lines) is clamped by default and expands/collapses cleanly
        expand_btn = page.locator('[data-testid="toggle-expand-hunk_1"]')
        expand_btn.wait_for()
        clamped_h = page.locator('[data-testid="hunk-hunk_1"]').bounding_box()["height"]
        expand_btn.click()
        expanded_h = page.locator('[data-testid="hunk-hunk_1"]').bounding_box()["height"]
        assert expanded_h > clamped_h + 80
        assert "收起长改动" in expand_btn.inner_text()
        expand_btn.click()
        reclamped_h = page.locator('[data-testid="hunk-hunk_1"]').bounding_box()["height"]
        assert abs(reclamped_h - clamped_h) <= 4

        # Switching to v1 updates URL & browser Back restores v2
        page.click('[data-testid="cand-tab-0"]')
        page.wait_for_selector('[data-testid="cand-tab-0"][aria-selected="true"]')
        assert f"candidate={cand1}" in page.url
        page.go_back()
        page.wait_for_selector('[data-testid="cand-tab-1"][aria-selected="true"]')
        assert f"candidate={cand2}" in page.url

        browser.close()


def test_browser_parent_candidate_shows_incremental_diff_and_base_badge() -> None:
    def add_child_cand(data_dir: pathlib.Path, exp1: str, _exp2: str, cand1: str) -> str:
        conn = sqlite3.connect(data_dir / "assay.db")
        row = conn.execute("SELECT patch_json FROM candidates WHERE id = ?", (cand1,)).fetchone()
        conn.close()
        parent_inst = json.loads(row[0])["instructions"]
        child_inst = f"{parent_inst}\n- Extra child-only rule."
        inst_file = data_dir / "child.txt"
        inst_file.write_text(child_inst, encoding="utf-8")
        c_child = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp1,
                "--label",
                "v2 · child delta",
                "--parent",
                cand1,
                "--instructions-file",
                str(inst_file),
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        return json.loads(c_child.stdout)["candidate"]["id"]

    with running_assay_gui(on_seed=add_child_cand) as (base_url, exp1, _exp2, _cand1, cand_child), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 1280, "height": 840})
        page.goto(f"{base_url}/?experiment={exp1}&candidate={cand_child}", wait_until="domcontentloaded")
        page.wait_for_selector('[data-testid="diff-base-badge"]')
        assert "基于 v1 · prerequisite guard" in page.locator('[data-testid="diff-base-badge"]').inner_text()
        # Defaults to net diff vs baseline (all 5 hunks: cand1's 4 + child's 1)
        assert page.locator('[data-testid^="hunk-hunk_"]').count() == 5
        # Clicking the parent badge switches to the 1 incremental child-only hunk
        page.click('[data-testid="diff-base-badge"]')
        assert page.locator('[data-testid^="hunk-hunk_"]').count() == 1
        assert "Extra child-only rule." in page.locator('[data-testid="hunk-hunk_1"]').inner_text()
        # Switching back to baseline mode restores all 5 net hunks
        page.click('[data-testid="diff-mode-baseline"]')
        assert page.locator('[data-testid^="hunk-hunk_"]').count() == 5
        browser.close()


def test_browser_aggregated_conversation_diffs_and_run_jump() -> None:
    def add_replay_to_exp2(data_dir: pathlib.Path, _exp1: str, exp2: str, _cand1: str) -> None:
        inst_file = data_dir / "replay_inst.txt"
        inst_file.write_text("You are a billing escalation assistant.\n- Escalate refund > $50.", encoding="utf-8")
        subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp2,
                "--label",
                "replay",
                "--instructions-file",
                str(inst_file),
            ],
            check=True,
            capture_output=True,
            text=True,
        )

    with running_assay_gui(on_seed=add_replay_to_exp2) as (base_url, exp1, exp2, _cand1, _extra), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 410, "height": 844})
        page.goto(f"{base_url}/?conversation_id=conv_demo_1", wait_until="domcontentloaded")
        page.wait_for_selector('[data-testid="all-diffs-view"]')
        page.wait_for_selector(f'[data-testid="agg-exp-{exp1}"]')

        # Switcher shows 全部改动 and no horizontal overflow at 410px
        assert "全部改动" in page.locator('[data-testid="exp-switcher-btn"]').inner_text()
        overflow = page.evaluate("() => document.documentElement.scrollWidth - window.innerWidth")
        assert overflow <= 1, f"horizontal overflow in aggregated diff view: {overflow}px"

        # One-click collapse-all-originals collapses all drawers across aggregated experiments
        toggle_all = page.locator('[data-testid="toggle-all-orig"]')
        toggle_all.wait_for()
        assert page.locator('[data-testid^="orig-drawer-"]').count() > 0
        toggle_all.click()
        assert page.locator('[data-testid^="orig-drawer-"]').count() == 0
        assert toggle_all.inner_text() == "展开原文"
        toggle_all.click()
        assert page.locator('[data-testid^="orig-drawer-"]').count() > 0
        assert toggle_all.inner_text() == "收起原文"

        # Ad-hoc replay experiment is tucked into collapsible group until expanded
        toggle = page.locator('[data-testid="agg-replays-toggle"]')
        toggle.wait_for()
        assert page.locator(f'[data-testid="agg-exp-{exp2}"]').count() == 0
        toggle.click()
        page.wait_for_selector(f'[data-testid="agg-exp-{exp2}"]')

        # Review progress & Viewed checkbox marks experiment reviewed and collapses its diff
        progress = page.locator('[data-testid="agg-review-progress"]')
        progress.wait_for()
        assert "0/1" in progress.inner_text()
        viewed_toggle = page.locator(f'[data-testid="agg-viewed-{exp1}"] input[type="checkbox"]')
        viewed_toggle.click()
        assert "1/1" in progress.inner_text()
        assert page.locator(f'[data-testid="agg-exp-{exp1}"] [data-testid^="hunk-"]').count() == 0
        # Uncheck restores the diff body cleanly
        viewed_toggle.click()
        assert "0/1" in progress.inner_text()
        assert page.locator(f'[data-testid="agg-exp-{exp1}"] [data-testid^="hunk-"]').count() > 0

        # Clicking the per-experiment run summary pill jumps directly to that experiment's Runs view
        page.click(f'[data-testid="agg-runs-jump-{exp1}"]')
        page.wait_for_selector('[data-testid="tab-runs"][aria-selected="true"]')
        page.wait_for_selector('[data-testid="run-detail-view"]')
        page.wait_for_selector('[data-testid="runs-exp-switcher"]')
        assert f"experiment={exp1}" in page.url

        # Browser Back restores the aggregated all-diffs view cleanly
        page.go_back()
        page.wait_for_selector('[data-testid="all-diffs-view"]')
        assert "experiment=" not in page.url

        browser.close()


def test_browser_candidate_tree_adopt_and_discard_in_switcher() -> None:
    def seed_branching_candidates(data_dir: pathlib.Path, exp1: str, _exp2: str, cand1: str) -> str:
        conn = sqlite3.connect(data_dir / "assay.db")
        row = conn.execute("SELECT patch_json FROM candidates WHERE id = ?", (cand1,)).fetchone()
        conn.close()
        parent_inst = json.loads(row[0])["instructions"]
        inst_file = data_dir / "v2.txt"
        inst_file.write_text(f"{parent_inst}\n- Extra v2 branch line.", encoding="utf-8")
        c2 = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp1,
                "--label",
                "v2 · branched",
                "--parent",
                cand1,
                "--target-file",
                "prompts/security.md",
                "--instructions-file",
                str(inst_file),
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        return json.loads(c2.stdout)["candidate"]["id"]

    with running_assay_gui(on_seed=seed_branching_candidates) as (base_url, exp1, _exp2, cand1, cand2), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 410, "height": 844})
        page.goto(f"{base_url}/?conversation_id=conv_demo_1", wait_until="domcontentloaded")
        page.wait_for_selector('[data-testid="all-diffs-view"]')

        # Default adopted candidate is latest (v2), showing target_file badge
        page.wait_for_selector('[data-testid="diff-adopted-badge"]')
        assert "prompts/security.md" in page.locator('[data-testid="diff-target-file"]').inner_text()

        # Open switcher dropdown -> Candidate Tree displays parent/child nodes with v2 adopted
        page.click('[data-testid="exp-switcher-btn"]')
        page.wait_for_selector('[data-testid="exp-switcher-menu"]')
        page.wait_for_selector(f'[data-testid="tree-node-{cand1}"]')
        page.wait_for_selector(f'[data-testid="tree-node-{cand2}"]')
        page.wait_for_selector(f'[data-testid="tree-adopted-{cand2}"]')

        # Adopt v1 directly from the tree -> adopted badge switches to cand1
        page.click(f'[data-testid="tree-adopt-{cand1}"]')
        page.wait_for_selector(f'[data-testid="tree-adopted-{cand1}"]')

        # Discard exp1 -> moves into collapsible secondary group; expanding reveals restore
        page.click(f'[data-testid="tree-discard-{exp1}"]')
        page.wait_for_selector('[data-testid="tree-secondary-toggle"]')
        page.click('[data-testid="tree-secondary-toggle"]')
        page.wait_for_selector(f'[data-testid="tree-restore-{exp1}"]')
        page.click(f'[data-testid="tree-restore-{exp1}"]')
        page.wait_for_selector(f'[data-testid="tree-discard-{exp1}"]')

        browser.close()


def test_browser_multifile_diff_groups_and_pr_links() -> None:
    def seed_multifile_candidate(data_dir: pathlib.Path, exp1: str, _exp2: str, _cand1: str) -> str:
        base_prompt = json.loads(FIXTURE_RESPONSES.read_text(encoding="utf-8"))["instructions"]
        inst_file = data_dir / "multifile.txt"
        inst_file.write_text(
            base_prompt.replace(
                "5. Prefer direct API checks over blind screen navigation.",
                "5. Prefer direct read-only checks before navigating system screens.",
            ),
            encoding="utf-8",
        )
        c2 = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp1,
                "--label",
                "v2 · multifile PR",
                "--pr-url",
                "https://github.com/example/repo/pull/99",
                "--hunk-file",
                "*=prompts/security.md",
                "--hunk-file",
                "device_check=tools/device_check.py",
                "--instructions-file",
                str(inst_file),
                "--body-set",
                'tools.0.description="Read-only device capability check."',
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        return json.loads(c2.stdout)["candidate"]["id"]

    with running_assay_gui(on_seed=seed_multifile_candidate) as (base_url, exp1, _exp2, _cand1, cand2), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 410, "height": 844})
        page.goto(f"{base_url}/?experiment={exp1}&candidate={cand2}", wait_until="domcontentloaded")
        page.wait_for_selector('[data-testid="diff-file-jump-bar"]')
        page.wait_for_selector('[data-testid="diff-file-group-0"]')
        page.wait_for_selector('[data-testid="diff-file-group-1"]')

        assert "prompts/security.md" in page.locator('[data-testid="diff-file-group-0"]').inner_text()
        assert "tools/device_check.py" in page.locator('[data-testid="diff-file-group-1"]').inner_text()

        # PR diff anchor link resolves deterministically with #diff-<sha256>
        link_title = page.locator('[data-testid="diff-file-link-0"]').get_attribute("title") or ""
        assert link_title.startswith("https://github.com/example/repo/pull/99/changes#diff-")
        assert len(link_title.split("#diff-")[-1]) == 64

        # Collapse first file group, then jump pill auto-expands it
        page.click('[data-testid="diff-file-toggle-0"]')
        assert page.locator('[data-testid="diff-file-toggle-0"]').get_attribute("aria-expanded") == "false"
        page.click('[data-testid="diff-file-jump-0"]')
        assert page.locator('[data-testid="diff-file-toggle-0"]').get_attribute("aria-expanded") == "true"

        # Narrow viewport must remain free of horizontal overflow
        overflow = page.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")
        assert overflow <= 1, f"unexpected horizontal overflow on narrow multifile diff: {overflow}px"

        browser.close()


def test_browser_single_candidate_tab_and_no_change_revert_candidate() -> None:
    def seed_no_change_v2(data_dir: pathlib.Path, exp1: str, exp2: str, _cand1: str) -> str:
        # Seed v1 with explicit --target-file on exp2, leaving exp1 with only 1 candidate
        subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp2,
                "--label",
                "v1 · billing wording",
                "--target-file",
                "prompts/billing.md",
                "--instructions",
                "You are a concise billing specialist. Escalate disputed charges immediately.",
            ],
            check=True,
            capture_output=True,
            text=True,
        )

        # Verify CLI rejects combining --no-change with mutating flags
        bad = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp2,
                "--label",
                "v2 · invalid",
                "--no-change",
                "--instructions",
                "conflict",
            ],
            capture_output=True,
            text=True,
        )
        assert bad.returncode != 0
        assert "--no-change cannot be combined" in (bad.stderr + bad.stdout)

        # Create a valid --no-change v2 on exp2 (auto-inherits target_file from v1)
        c2 = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp2,
                "--label",
                "v2 · 撤回改动（保持原样）",
                "--no-change",
                "--rationale",
                "按审阅意见撤回此处修改，保留基线原文。",
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        created = json.loads(c2.stdout)["candidate"]
        assert created["patch"].get("target_file") == "prompts/billing.md"
        assert exp1
        return created["id"]

    with running_assay_gui(on_seed=seed_no_change_v2) as (base_url, exp1, exp2, _cand1, _cand2), sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 410, "height": 844})
        page.goto(f"{base_url}/?conversation_id=conv_demo_1", wait_until="domcontentloaded")
        page.wait_for_selector('[data-testid="all-diffs-view"]')

        # Top file jump bar shows "无改动" for exp2 whose latest adopted candidate is v2 --no-change
        jump_bar = page.locator('[data-testid="agg-file-jump-bar"]').inner_text()
        assert "billing.md" in jump_bar
        assert "无改动" in jump_bar

        # Unified top version switcher replaces per-card candidate strips in AllDiffsView
        page.locator('[data-testid="agg-version-switch"]').wait_for(timeout=5000)
        page.locator('[data-testid="agg-version-adopted"][aria-selected="true"]').wait_for(timeout=5000)

        # exp2 defaults to adopted v2 (no-change), showing 无需落码 badge, rationale, and no-change card
        exp2_sec = page.locator(f'[data-testid="agg-exp-{exp2}"]')
        exp2_sec.locator('[data-testid="diff-nochange-badge"]').wait_for(timeout=5000)
        assert "无需落码" in exp2_sec.locator('[data-testid="diff-nochange-badge"]').inner_text()
        exp2_sec.locator('[data-testid="diff-no-change-state"]').wait_for(timeout=5000)
        assert "保持原样" in exp2_sec.locator('[data-testid="diff-no-change-state"]').inner_text()
        assert "按审阅意见撤回此处修改" in exp2_sec.locator('[data-testid="candidate-rationale"]').inner_text()

        # Clicking unified v1 tab switches all experiments to v1 (revealing exp2's historical diff)
        page.locator('[data-testid="agg-version-v1"]').click()
        exp2_sec.locator('[data-testid="hunk-hunk_1"]').wait_for(timeout=5000)

        # Clicking unified v2 tab shows exp1's missing-v2 state card cleanly without per-card empty tabs
        exp1_sec = page.locator(f'[data-testid="agg-exp-{exp1}"]')
        assert "无 v2" in jump_bar
        page.locator('[data-testid="agg-version-v2"]').click()
        exp1_sec.locator('[data-testid="diff-missing-version-state"]').wait_for(timeout=5000)
        assert "此实验没有 v2 版本" in exp1_sec.locator('[data-testid="diff-missing-version-state"]').inner_text()

        # Returning to 定稿 restores exp1's adopted v1 diff hunks cleanly
        page.locator('[data-testid="agg-version-adopted"]').click()
        exp1_sec.locator('[data-testid="hunk-hunk_1"]').wait_for(timeout=5000)

        # Optional per-card 版本 (N) toggle still exposes individual card candidate tabs on demand
        page.locator(f'[data-testid="agg-versions-toggle-{exp2}"]').click()
        exp2_sec.locator('[data-testid="cand-tab-0"]').wait_for(timeout=5000)
        exp2_sec.locator('[data-testid="cand-tab-1"][aria-selected="true"]').wait_for(timeout=5000)
        assert "无改动" in exp2_sec.locator('[data-testid="cand-tab-1"]').inner_text()

        # No horizontal overflow on narrow viewport
        overflow = page.evaluate("document.documentElement.scrollWidth - document.documentElement.clientWidth")
        assert overflow <= 1, f"unexpected horizontal overflow: {overflow}px"

        browser.close()
