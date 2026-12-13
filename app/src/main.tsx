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
createRoot(root).render(
  <StrictMode>
    <App backend={backend} />
  </StrictMode>,
);
