import type { VoyagePrefs } from "@yiminlab/voyage";
import { VoyageProvider } from "@yiminlab/voyage/react";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@yiminlab/voyage/tokens.css";
import "@yiminlab/voyage/voyage.css";
import "./App.css";
import App from "./App";

const DEFAULTS: VoyagePrefs = {
  theme: "github",
  mode: "dark",
  style: "classic",
  tone: "quiet",
};

const root = document.getElementById("root");
if (!root) throw new Error("Assay root element missing");

createRoot(root).render(
  <StrictMode>
    <VoyageProvider defaults={DEFAULTS}>
      <App />
    </VoyageProvider>
  </StrictMode>,
);
