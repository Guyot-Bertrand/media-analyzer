import { test } from "vitest";
// Ancienne racine `ui/` : plus parcourue depuis M6a (l'application est dans `app/`).
test("old root is ignored", () => {
  covers("OLD.UI.01");
});
