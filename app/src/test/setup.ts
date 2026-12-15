// Préparation des tests Vitest : assertions DOM de Testing Library, démontage après chaque test,
// `ResizeObserver` inerte (absent de jsdom, demandé par les panneaux redimensionnables).
import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";
import { installPseudo } from "../i18n/bundles";
import * as pseudo from "../i18n/pseudo";

// Pseudo-langue chargée d'emblée (l'application la charge à part, `main.tsx`).
installPseudo(pseudo);

if (globalThis.ResizeObserver === undefined) {
  globalThis.ResizeObserver = class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  };
}

afterEach(() => {
  cleanup();
});
