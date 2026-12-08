import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  base: "/",
  define: {
    __ASSAY_SURFACE__: JSON.stringify("spa"),
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
  server: {
    host: "127.0.0.1",
    proxy: {
      "/api": {
        target: process.env.ASSAY_BACKEND_URL || "http://127.0.0.1:18420",
        changeOrigin: true,
      },
    },
  },
});
