(() => {
  const root = document.documentElement;
  const storageKey = "assay-site-theme";

  try {
    if (localStorage.getItem(storageKey) === "light") {
      root.dataset.theme = "light";
    }
  } catch {
    // Ignore storage errors in restricted contexts
  }

  document.addEventListener("DOMContentLoaded", () => {
    const themeBtn = document.querySelector(".theme-toggle");
    const heroShot = document.querySelector(".shot-hero");
    const wbShot = document.getElementById("wbShot");
    const wbFrame = document.getElementById("wbFrame");
    const shotThemeBtn = document.getElementById("shotTheme");
    const viewButtons = Array.from(document.querySelectorAll("[data-wb-view]"));
    let previewTheme = root.dataset.theme === "light" ? "dark" : "light";
    let activeViewBtn = viewButtons.find((b) => b.classList.contains("is-active")) || viewButtons[0] || null;

    function opposite(theme) {
      return theme === "light" ? "dark" : "light";
    }

    function renderWorkbenchShot() {
      if (!wbShot || !activeViewBtn) return;
      const src = activeViewBtn.dataset[previewTheme];
      if (src) wbShot.src = src;
      const alt = activeViewBtn.dataset.alt;
      if (alt) wbShot.alt = alt;
      if (wbFrame) {
        wbFrame.classList.toggle("is-narrow-shot", activeViewBtn.dataset.wbView === "mcp");
      }
      if (shotThemeBtn) {
        shotThemeBtn.textContent =
          previewTheme === "light" ? shotThemeBtn.dataset.darkLabel : shotThemeBtn.dataset.lightLabel;
      }
    }

    function syncAllScreenshots() {
      const pageTheme = root.dataset.theme === "light" ? "light" : "dark";
      if (heroShot && heroShot.dataset[pageTheme]) {
        heroShot.src = heroShot.dataset[pageTheme];
      }
      previewTheme = pageTheme;
      renderWorkbenchShot();
    }

    function updateThemeLabel() {
      if (!themeBtn) return;
      const label = root.dataset.theme === "light" ? themeBtn.dataset.darkLabel : themeBtn.dataset.lightLabel;
      themeBtn.setAttribute("aria-label", label);
      themeBtn.title = label;
    }

    updateThemeLabel();
    syncAllScreenshots();

    if (shotThemeBtn) {
      shotThemeBtn.hidden = false;
      shotThemeBtn.addEventListener("click", () => {
        previewTheme = opposite(previewTheme);
        renderWorkbenchShot();
      });
    }

    viewButtons.forEach((btn) => {
      btn.addEventListener("click", () => {
        activeViewBtn = btn;
        viewButtons.forEach((b) => {
          const on = b === btn;
          b.classList.toggle("is-active", on);
          b.setAttribute("aria-selected", on ? "true" : "false");
        });
        renderWorkbenchShot();
      });
    });

    if (themeBtn) {
      themeBtn.hidden = false;
      themeBtn.addEventListener("click", () => {
        const next = opposite(root.dataset.theme === "light" ? "light" : "dark");
        root.dataset.theme = next;
        updateThemeLabel();
        syncAllScreenshots();
        try {
          localStorage.setItem(storageKey, next);
        } catch {
          // Ignore storage errors
        }
      });
    }

    // Hero interactive terminal tabs (CLI / Continue / MCP App)
    const tabs = document.querySelectorAll("[data-showcase-tab]");
    const panes = document.querySelectorAll("[data-showcase-pane]");
    tabs.forEach((tab) => {
      tab.addEventListener("click", () => {
        const target = tab.getAttribute("data-showcase-tab");
        tabs.forEach((item) => {
          const active = item === tab;
          item.setAttribute("aria-selected", active ? "true" : "false");
          item.classList.toggle("is-active", active);
        });
        panes.forEach((pane) => {
          pane.hidden = pane.getAttribute("data-showcase-pane") !== target;
        });
      });
    });

    // Subtle pointer-tracking Primer blue border spotlight on feature cards
    const spotCards = document.querySelectorAll(".spot-card");
    if (spotCards.length && window.matchMedia("(pointer: fine)").matches) {
      document.addEventListener(
        "pointermove",
        (event) => {
          spotCards.forEach((card) => {
            const rect = card.getBoundingClientRect();
            card.style.setProperty("--mx", `${event.clientX - rect.left}px`);
            card.style.setProperty("--my", `${event.clientY - rect.top}px`);
          });
        },
        { passive: true },
      );
    }
  });
})();
