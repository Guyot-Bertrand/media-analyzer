// Préparation des tests Vitest : assertions DOM de Testing Library, démontage après chaque test,
// `ResizeObserver` inerte (absent de jsdom, demandé par les panneaux redimensionnables), et tout
// `console.error` non attendu fait échouer le test (revue finale V-I9) : un test qui attend un
// journal d'erreur le dit (`vi.spyOn(console, "error").mockImplementation(…)`) et le vérifie.
import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";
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

const originalError = console.error.bind(console);
/** `console.error` non attendus du test en cours. */
const unexpected: unknown[][] = [];

beforeEach(() => {
  unexpected.length = 0;
  console.error = (...args: unknown[]): void => {
    unexpected.push(args);
    originalError(...args);
  };
});

afterEach(() => {
  cleanup();
  console.error = originalError;
  if (unexpected.length > 0) {
    const first = unexpected[0]?.map((a) => (a instanceof Error ? a.message : String(a))).join(" ") ?? "";
    throw new Error(`console.error inattendu (${unexpected.length}) : ${first}`);
  }
});
