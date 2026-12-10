import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

/**
 * Self-contained single-file HTML inliner for MCP Apps (`ui://assay/app.html`).
 * Zero external runtime dependencies; inlines bundled JS & CSS into `dist-mcp/index.html`.
 */
function inlineSingleFile(): Plugin {
  return {
    name: "assay-inline-singlefile",
    enforce: "post",
    generateBundle(_options, bundle) {
      const htmlAsset = bundle["index.html"];
      if (!htmlAsset || htmlAsset.type !== "asset") return;
      let html = String(htmlAsset.source);

      for (const [fileName, chunk] of Object.entries(bundle)) {
        if (fileName === "index.html") continue;
        if (chunk.type === "chunk" && fileName.endsWith(".js")) {
          const escaped = chunk.code.replace(/<\/script>/gi, "<\\/script>");
          const scriptRe = new RegExp(
            `<script[^>]*src=["'](?:\\./|/)?${escapeRegExp(fileName)}["'][^>]*>\\s*</script>`,
            "i",
          );
          html = html.replace(scriptRe, () => `<script type="module">${escaped}</script>`);
          delete bundle[fileName];
        } else if (chunk.type === "asset" && fileName.endsWith(".css")) {
          const css = String(chunk.source).replace(/<\/style>/gi, "<\\/style>");
          const linkRe = new RegExp(
            `<link[^>]*href=["'](?:\\./|/)?${escapeRegExp(fileName)}["'][^>]*>`,
            "i",
          );
          html = html.replace(linkRe, () => `<style>${css}</style>`);
          delete bundle[fileName];
        }
      }
      // Strip external favicon links so MCP App HTML remains 100% self-contained.
      html = html.replace(/<link[^>]*rel=["']icon["'][^>]*>\s*/gi, "");
      htmlAsset.source = html;
    },
  };
}

function escapeRegExp(str: string): string {
  return str.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export default defineConfig({
  plugins: [react(), inlineSingleFile()],
  base: "./",
  define: {
    __ASSAY_SURFACE__: JSON.stringify("mcp"),
  },
  build: {
    outDir: "dist-mcp",
    emptyOutDir: true,
    assetsInlineLimit: 100_000_000,
    cssCodeSplit: false,
    rollupOptions: {
      output: {
        inlineDynamicImports: true,
      },
    },
  },
});
