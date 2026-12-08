import React from "react";
import ReactDOM from "react-dom/client";
// Layout packs register before the app renders (side effect).
import "./lib/layout-packs";
import App from "./App";
import "./index.css";
import { applyTheme, readStoredTheme } from "./lib/theme";

applyTheme(readStoredTheme());

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
