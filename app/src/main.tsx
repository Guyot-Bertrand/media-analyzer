import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { selectBackend } from "./api/select";
import "./styles/global.css";

const root = document.getElementById("root");
if (root === null) {
  throw new Error("élément #root absent de index.html");
}
const backend = selectBackend(window.location, import.meta.env);
// Journal unique de l'échec (pas de rejet non géré) ; `App` laisse alors le témoin à `down`.
backend.catch((e: unknown) => {
  console.error("engine backend unavailable", e);
});
createRoot(root).render(
  <StrictMode>
    <App backend={backend} />
  </StrictMode>,
);
