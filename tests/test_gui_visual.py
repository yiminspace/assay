"""Visual geometry & theme regression tests for Assay (narrow side-panel + desktop wide)."""
from __future__ import annotations

import os
import pathlib

from playwright.sync_api import sync_playwright

from test_gui_browser import running_assay_gui


def test_visual_geometry_narrow_and_wide_themes() -> None:
    capture_dir = os.environ.get("ASSAY_SCREENSHOT_DIR")
    with running_assay_gui() as (base_url, exp1, _exp2, _cand1), sync_playwright() as p:
        browser = p.chromium.launch()

        # 1. Narrow side-panel viewport (390x844 — Antigravity side panel target)
        narrow = browser.new_page(viewport={"width": 390, "height": 844})
        narrow.goto(f"{base_url}/?conversation_id=conv_demo_1&experiment={exp1}", wait_until="domcontentloaded")
        narrow.wait_for_selector('[data-testid="hunk-hunk_1"]')

        narrow_metrics = narrow.evaluate(
            """() => ({
                overflowX: document.documentElement.scrollWidth > window.innerWidth,
                layout: document.querySelector('[data-testid="assay-shell"]')?.getAttribute('data-layout'),
                topbarHeight: document.querySelector('[data-testid="assay-topbar"]')?.getBoundingClientRect()?.height ?? 999,
                hasBilingualGrid: !!document.querySelector('[data-testid="bilingual-grid"]'),
                hasSidebar: !!document.querySelector('[data-testid="assay-sidebar"]'),
                hunkWidth: document.querySelector('[data-testid="hunk-hunk_1"]')?.getBoundingClientRect()?.width ?? 0,
            })"""
        )
        assert not narrow_metrics["overflowX"], f"narrow horizontal overflow: {narrow_metrics}"
        assert narrow_metrics["layout"] == "narrow"
        assert narrow_metrics["topbarHeight"] <= 44, f"topbar too tall: {narrow_metrics['topbarHeight']}"
        assert not narrow_metrics["hasBilingualGrid"], "narrow viewport must use unified block diff, not split grid"
        assert not narrow_metrics["hasSidebar"], "narrow viewport must hide sidebar"
        assert narrow_metrics["hunkWidth"] >= 330

        if capture_dir:
            out = pathlib.Path(capture_dir)
            out.mkdir(parents=True, exist_ok=True)
            narrow.screenshot(path=str(out / "assay-narrow-diff-dark.png"))
            narrow.click('[data-testid="open-comment-hunk_1"]')
            narrow.wait_for_selector('[data-testid="comment-composer-hunk_1"]')
            narrow.screenshot(path=str(out / "assay-narrow-comment-dark.png"))
            narrow.click('[data-testid="tab-runs"]')
            narrow.wait_for_selector('[data-testid="runs-dock"]')
            narrow.wait_for_selector('[data-testid="runs-matrix"]')
            narrow.wait_for_selector('[data-testid="runs-batches"]')
            narrow.wait_for_selector('[data-testid="run-output-anchor"]')
            narrow.wait_for_timeout(120)
            assert not narrow.evaluate("() => document.documentElement.scrollWidth > window.innerWidth")
            dock_box = narrow.locator('[data-testid="runs-dock"]').bounding_box()
            assert dock_box is not None and dock_box["height"] <= 165, f"narrow dock too tall: {dock_box}"
            narrow.screenshot(path=str(out / "assay-narrow-run-messages-dark.png"))
            narrow.screenshot(path=str(out / "assay-narrow-runs-dark.png"))
            narrow.click('[data-testid="run-subtab-continuations"]')
            narrow.wait_for_selector('[data-testid="run-continuations-panel"]')
            narrow.screenshot(path=str(out / "assay-narrow-run-continuations-dark.png"))
        narrow.close()

        # 2. Wide desktop viewport (1440x900) — dark & light modes
        wide = browser.new_page(viewport={"width": 1440, "height": 900})
        wide.goto(f"{base_url}/?conversation_id=conv_demo_1&experiment={exp1}", wait_until="domcontentloaded")
        wide.wait_for_selector('[data-testid="bilingual-grid"]')

        wide_metrics = wide.evaluate(
            """() => ({
                overflowX: document.documentElement.scrollWidth > window.innerWidth,
                layout: document.querySelector('[data-testid="assay-shell"]')?.getAttribute('data-layout'),
                sidebarWidth: document.querySelector('[data-testid="assay-sidebar"]')?.getBoundingClientRect()?.width ?? 0,
                mode: document.documentElement.getAttribute('data-mode'),
            })"""
        )
        assert not wide_metrics["overflowX"], f"wide horizontal overflow: {wide_metrics}"
        assert wide_metrics["layout"] == "wide"
        assert wide_metrics["sidebarWidth"] >= 220
        assert wide_metrics["mode"] == "dark"

        if capture_dir:
            out = pathlib.Path(capture_dir)
            wide.screenshot(path=str(out / "assay-wide-diff-dark.png"))
            wide.click('[data-testid="tab-runs"]')
            wide.wait_for_selector('[data-testid="runs-rail"]')
            wide.wait_for_selector('[data-testid="run-output-anchor"]')
            wide.wait_for_timeout(120)
            assert not wide.evaluate("() => document.documentElement.scrollWidth > window.innerWidth")
            rep_box = wide.locator('[data-testid="repeat-btn-2"]').bounding_box()
            assert rep_box is not None and rep_box["width"] >= 110 and rep_box["height"] >= 50, f"wide repeat card too small: {rep_box}"
            wide.screenshot(path=str(out / "assay-wide-runs-dark.png"))
            wide.screenshot(path=str(out / "assay-wide-run-messages-dark.png"))
            wide.click('[data-testid="tab-diff"]')
            wide.wait_for_selector('[data-testid="bilingual-grid"]')

        wide.click('[data-testid="toggle-theme-mode"]')
        wide.wait_for_timeout(120)
        mode_after = wide.evaluate("() => document.documentElement.getAttribute('data-mode')")
        assert mode_after == "light"

        if capture_dir:
            wide.screenshot(path=str(pathlib.Path(capture_dir) / "assay-wide-diff-light.png"))

        wide.close()
        browser.close()
