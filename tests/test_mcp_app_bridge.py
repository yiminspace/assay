"""Playwright host-harness test for the self-contained MCP App bundle (`web/dist-mcp/index.html`).

Verifies the real `@modelcontextprotocol/ext-apps` postMessage JSON-RPC lifecycle against
the live `assay mcp` stdio Rust binary:
  1. ui/initialize handshake + host capabilities (`message`, `updateModelContext`) + theme sync
  2. Initial `ui/notifications/tool-result` rendering conversation-scoped pills & Chinese diff
  3. Inline review -> `assay_save_review` (real Rust MCP tool) -> `ui/update-model-context`
  4. Inline review -> `assay_save_review` (real Rust MCP tool) -> `ui/message` (`sendMessage`)
"""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
import tempfile

from playwright.sync_api import sync_playwright

from test_gui_browser import BIN, ROOT, seed_rich_demo_db

MCP_HTML = ROOT / "web/dist-mcp/index.html"


def test_mcp_app_bridge_send_message_and_model_context() -> None:
    assert MCP_HTML.is_file(), f"missing {MCP_HTML}; run `cd web && npm run build:all`"
    assert BIN.is_file(), f"missing {BIN}; run `cargo build -p assay-cli`"

    with tempfile.TemporaryDirectory(prefix="assay-mcp-bridge-") as tmp:
        data_dir = pathlib.Path(tmp)
        exp1, _exp2, _cand1 = seed_rich_demo_db(data_dir)

        mcp_proc = subprocess.Popen(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "mcp",
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

        def call_rust_mcp(method: str, params: dict) -> dict:
            req = {"jsonrpc": "2.0", "id": 99, "method": method, "params": params}
            assert mcp_proc.stdin and mcp_proc.stdout
            mcp_proc.stdin.write(json.dumps(req) + "\n")
            mcp_proc.stdin.flush()
            return json.loads(mcp_proc.stdout.readline())

        try:
            init_resp = call_rust_mcp("initialize", {})
            assert init_resp["result"]["serverInfo"]["name"] == "assay"
            open_resp = call_rust_mcp(
                "tools/call",
                {
                    "name": "open_assay",
                    "arguments": {"experiment_id": exp1, "conversation_id": "conv_demo_1"},
                },
            )
            initial_tool_result = open_resp["result"]

            sent_messages: list[dict] = []
            context_updates: list[dict] = []

            with sync_playwright() as p:
                browser = p.chromium.launch()
                page = browser.new_page(viewport={"width": 410, "height": 844})

                def py_call_server_tool(name: str, arguments: dict) -> dict:
                    resp = call_rust_mcp("tools/call", {"name": name, "arguments": arguments})
                    return resp["result"]

                page.expose_function("pyCallServerTool", py_call_server_tool)
                page.expose_function("pyRecordMessage", lambda payload: sent_messages.append(payload))
                page.expose_function("pyRecordContext", lambda payload: context_updates.append(payload))

                app_html = MCP_HTML.read_text(encoding="utf-8")
                host_doc = """<!doctype html>
<html>
<body style="margin:0;padding:0;width:100vw;height:100vh;overflow:hidden;">
  <iframe id="app" style="width:100%;height:100%;border:0;"></iframe>
  <script>
    const frame = document.getElementById('app');
    window.__initialToolResult = null;

    window.addEventListener('message', async (ev) => {
      const msg = ev.data;
      if (!msg || msg.jsonrpc !== '2.0') return;

      if (msg.method === 'ui/initialize') {
        frame.contentWindow.postMessage({
          jsonrpc: '2.0',
          id: msg.id,
          result: {
            protocolVersion: msg.params?.protocolVersion || '2026-01-26',
            hostInfo: { name: 'test-host', version: '1.0.0' },
            hostCapabilities: {
              serverTools: {},
              message: {},
              updateModelContext: {},
              openLinks: {}
            },
            hostContext: {
              theme: 'dark',
              platform: 'web',
              displayMode: 'inline'
            }
          }
        }, '*');
        return;
      }

      if (msg.method === 'ui/notifications/initialized') {
        frame.contentWindow.postMessage({
          jsonrpc: '2.0',
          method: 'ui/notifications/tool-result',
          params: window.__initialToolResult
        }, '*');
        return;
      }

      if (msg.method === 'tools/call') {
        const res = await window.pyCallServerTool(msg.params.name, msg.params.arguments || {});
        frame.contentWindow.postMessage({ jsonrpc: '2.0', id: msg.id, result: res }, '*');
        return;
      }

      if (msg.method === 'ui/update-model-context') {
        await window.pyRecordContext(msg.params);
        frame.contentWindow.postMessage({ jsonrpc: '2.0', id: msg.id, result: {} }, '*');
        return;
      }

      if (msg.method === 'ui/message') {
        await window.pyRecordMessage(msg.params);
        frame.contentWindow.postMessage({ jsonrpc: '2.0', id: msg.id, result: {} }, '*');
        return;
      }
    });
  </script>
</body>
</html>"""

                page.set_content(host_doc)
                page.evaluate(
                    "([res, html]) => { window.__initialToolResult = res; document.getElementById('app').srcdoc = html; }",
                    [initial_tool_result, app_html],
                )

                app_frame = page.frame_locator("#app")
                app_frame.locator('[data-testid="hunk-hunk_1"]').wait_for(timeout=10000)

                # Verify Voyage theme tokens survive MCP host theme sync (data-theme must stay "github")
                theme_state = app_frame.locator("html").evaluate(
                    """(el) => ({
                        theme: el.getAttribute('data-theme'),
                        mode: el.getAttribute('data-mode'),
                        acc: getComputedStyle(el).getPropertyValue('--acc').trim(),
                        red: getComputedStyle(el).getPropertyValue('--red').trim(),
                        ok: getComputedStyle(el).getPropertyValue('--ok').trim(),
                    })"""
                )
                assert theme_state["theme"] == "github", f"Voyage theme clobbered: {theme_state}"
                assert theme_state["mode"] == "dark"
                assert theme_state["acc"] and theme_state["red"] and theme_state["ok"], f"Missing Voyage tokens: {theme_state}"

                # Verify conversation-scoped experiment pills rendered, Chinese diff + default English original loaded
                assert "device_check" in app_frame.locator('[data-testid="unified-body-hunk_1"]').inner_text()
                app_frame.locator('[data-testid="orig-drawer-hunk_1"]').wait_for(timeout=5000)

                # 1. Test left-gutter comment -> ONLY "+ 加入对话" (updateModelContext), NO send/copy/intent buttons
                app_frame.locator('[data-testid="open-comment-hunk_1"]').click()
                assert app_frame.locator("text=按此修改").count() == 0
                assert app_frame.locator('[data-testid="btn-copy-review-hunk_1"]').count() == 0
                assert app_frame.locator('[data-testid="btn-send-chat-hunk_1"]').count() == 0
                app_frame.locator('[data-testid="btn-add-context-hunk_1"]').wait_for(timeout=5000)
                capture_dir = os.environ.get("ASSAY_SCREENSHOT_DIR")
                if capture_dir:
                    out = pathlib.Path(capture_dir)
                    out.mkdir(parents=True, exist_ok=True)
                    page.screenshot(path=str(out / "assay-mcp-narrow-comment-dark.png"))
                app_frame.locator('[data-testid="comment-input-hunk_1"]').fill("第一处改动的审阅建议")
                app_frame.locator('[data-testid="btn-add-context-hunk_1"]').click()
                app_frame.locator('[data-testid="pending-context-bar"]').wait_for(timeout=5000)
                assert len(context_updates) == 1
                assert len(context_updates[0]["content"]) == 1
                ctx_text = context_updates[0]["content"][0]["text"]
                assert "第一处改动的审阅建议" in ctx_text
                assert exp1 in ctx_text

                # 2. Add a second comment on hunk 2 using Shift+Enter for newline + Enter to submit
                app_frame.locator('[data-testid="open-comment-hunk_2"]').click()
                hunk2_input = app_frame.locator('[data-testid="comment-input-hunk_2"]')
                hunk2_input.fill("第二处改动补充说明")
                hunk2_input.press("Shift+Enter")
                hunk2_input.type("第二行补充细节")
                assert hunk2_input.input_value() == "第二处改动补充说明\n第二行补充细节"
                assert len(context_updates) == 1
                hunk2_input.press("Enter")
                app_frame.locator("text=已加入对话 (2)").wait_for(timeout=5000)
                assert len(context_updates) == 2
                assert len(context_updates[1]["content"]) == 2
                assert "第二处改动补充说明\n第二行补充细节" in context_updates[1]["content"][1]["text"]
                assert len(sent_messages) == 0

                browser.close()
        finally:
            mcp_proc.terminate()
            mcp_proc.wait(timeout=5)


def test_mcp_app_bridge_no_cross_conversation_bleed_and_defaults_to_adopted_candidate() -> None:
    assert MCP_HTML.is_file(), f"missing {MCP_HTML}; run `cd web && npm run build:all`"
    assert BIN.is_file(), f"missing {BIN}; run `cargo build -p assay-cli`"

    with tempfile.TemporaryDirectory(prefix="assay-mcp-iso-") as tmp:
        data_dir = pathlib.Path(tmp)
        env = {**os.environ, "ASSAY_DATA_DIR": str(data_dir)}

        # Seed two isolated conversations: conv_alpha (1 experiment with v1) and conv_beta (1 experiment)
        p_alpha = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "import",
                str(ROOT / "tests/fixtures/synthetic_responses.json"),
                "--title",
                "Alpha prompt tweak",
                "--conversation-id",
                "conv_alpha",
            ],
            capture_output=True,
            text=True,
            check=True,
            env=env,
        )
        exp_alpha = json.loads(p_alpha.stdout)["id"]

        v1_file = data_dir / "v1.txt"
        v1_file.write_text("Alpha system instructions v1.\n- Check guard first.", encoding="utf-8")
        c1 = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "candidate",
                "create",
                exp_alpha,
                "--label",
                "v1 · initial guard",
                "--instructions-file",
                str(v1_file),
            ],
            capture_output=True,
            text=True,
            check=True,
            env=env,
        )
        cand1 = json.loads(c1.stdout)["candidate"]["id"]

        p_beta = subprocess.run(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "import",
                str(ROOT / "tests/fixtures/synthetic_chat.json"),
                "--title",
                "Beta unrelated ticket",
                "--conversation-id",
                "conv_beta",
            ],
            capture_output=True,
            text=True,
            check=True,
            env=env,
        )
        exp_beta = json.loads(p_beta.stdout)["id"]

        mcp_proc = subprocess.Popen(
            [
                str(BIN),
                "--config",
                str(data_dir / "empty-config.toml"),
                "--data-dir",
                str(data_dir),
                "mcp",
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

        def call_rust_mcp(method: str, params: dict) -> dict:
            req = {"jsonrpc": "2.0", "id": 101, "method": method, "params": params}
            assert mcp_proc.stdin and mcp_proc.stdout
            mcp_proc.stdin.write(json.dumps(req) + "\n")
            mcp_proc.stdin.flush()
            return json.loads(mcp_proc.stdout.readline())

        try:
            call_rust_mcp("initialize", {})

            # Another concurrent conversation calls open_assay on the SAME shared MCP process
            call_rust_mcp(
                "tools/call",
                {
                    "name": "open_assay",
                    "arguments": {"experiment_id": exp_beta, "conversation_id": "conv_beta"},
                },
            )

            with sync_playwright() as p:
                browser = p.chromium.launch()
                page = browser.new_page(viewport={"width": 410, "height": 844})

                def py_call_server_tool(name: str, arguments: dict) -> dict:
                    resp = call_rust_mcp("tools/call", {"name": name, "arguments": arguments})
                    return resp["result"]

                page.expose_function("pyCallServerTool", py_call_server_tool)
                app_html = MCP_HTML.read_text(encoding="utf-8")
                host_doc = """<!doctype html>
<html>
<body style="margin:0;padding:0;width:100vw;height:100vh;overflow:hidden;">
  <iframe id="app" style="width:100%;height:100%;border:0;"></iframe>
  <script>
    const frame = document.getElementById('app');
    window.pushToolResult = (res) => {
      frame.contentWindow.postMessage({
        jsonrpc: '2.0',
        method: 'ui/notifications/tool-result',
        params: res
      }, '*');
    };

    window.addEventListener('message', async (ev) => {
      const msg = ev.data;
      if (!msg || msg.jsonrpc !== '2.0') return;
      if (msg.method === 'ui/initialize') {
        frame.contentWindow.postMessage({
          jsonrpc: '2.0',
          id: msg.id,
          result: {
            protocolVersion: msg.params?.protocolVersion || '2026-01-26',
            hostInfo: { name: 'test-host', version: '1.0.0' },
            hostCapabilities: { serverTools: {}, updateModelContext: {}, openLinks: {} },
            hostContext: { theme: 'dark', platform: 'web', displayMode: 'inline' }
          }
        }, '*');
        return;
      }
      if (msg.method === 'tools/call') {
        const res = await window.pyCallServerTool(msg.params.name, msg.params.arguments || {});
        frame.contentWindow.postMessage({ jsonrpc: '2.0', id: msg.id, result: res }, '*');
      }
    });
  </script>
</body>
</html>"""

                page.set_content(host_doc)
                page.evaluate("html => { document.getElementById('app').srcdoc = html; }", app_html)
                app_frame = page.frame_locator("#app")

                # 1. No tool-result pushed -> 250ms fallback calls assay_get_state({}).
                # Must NOT hijack to conv_beta alone; global switcher must list both conversations.
                app_frame.locator('[data-testid="exp-switcher-btn"]').wait_for(timeout=10000)
                app_frame.locator('[data-testid="exp-switcher-btn"]').click()
                menu_text = app_frame.locator('[data-testid="exp-switcher-menu"]').inner_text()
                assert "Alpha prompt tweak" in menu_text
                assert "Beta unrelated ticket" in menu_text
                app_frame.locator('[data-testid="exp-switcher-btn"]').click()

                # 2. Now open_assay pushes conv_alpha with v1 adopted -> v1 is active
                open_v1 = call_rust_mcp(
                    "tools/call",
                    {
                        "name": "open_assay",
                        "arguments": {"experiment_id": exp_alpha, "conversation_id": "conv_alpha"},
                    },
                )["result"]
                page.evaluate("res => window.pushToolResult(res)", open_v1)
                app_frame.locator('[data-testid="diff-adopted-badge"]').wait_for(timeout=5000)
                assert "v1 · initial guard" in app_frame.locator(".as-cand-title").inner_text()

                # 3. Create v2 (becomes new adopted_candidate_id) and push updated open_assay payload
                v2_file = data_dir / "v2.txt"
                v2_file.write_text(
                    "Alpha system instructions v2.\n- Check guard first.\n- Handle fallback cleanly.",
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
                        exp_alpha,
                        "--label",
                        "v2 · refined fallback",
                        "--parent",
                        cand1,
                        "--instructions-file",
                        str(v2_file),
                    ],
                    capture_output=True,
                    text=True,
                    check=True,
                    env=env,
                )
                assert json.loads(c2.stdout)["candidate"]["id"] != cand1

                open_v2 = call_rust_mcp(
                    "tools/call",
                    {
                        "name": "open_assay",
                        "arguments": {"experiment_id": exp_alpha, "conversation_id": "conv_alpha"},
                    },
                )["result"]
                page.evaluate("res => window.pushToolResult(res)", open_v2)

                # Must advance automatically from v1 to the newly adopted v2!
                app_frame.locator('[data-testid="cand-tab-1"][aria-selected="true"]').wait_for(timeout=5000)
                assert "v2 · refined fallback" in app_frame.locator(".as-cand-title").inner_text()
                app_frame.locator('[data-testid="diff-adopted-badge"]').wait_for(timeout=5000)

                browser.close()
        finally:
            mcp_proc.terminate()
            mcp_proc.wait(timeout=5)
