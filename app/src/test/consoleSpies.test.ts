// Garde des tests eux-mêmes : un espion de `console.error` rend le journal muet ; il doit donc
// vérifier ses appels (sinon une erreur inattendue passerait sans bruit, revue finale V-I9).
import { readFileSync, readdirSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { expect, test } from "vitest";

const SRC = resolve(__dirname, "..");

function testFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const path = join(dir, e.name);
    if (e.isDirectory()) return testFiles(path);
    return /\.test\.tsx?$/.test(e.name) ? [path] : [];
  });
}

const SPY = /vi\.spyOn\(\s*console\s*,\s*"error"\s*\)/g;
/** Début du test suivant : fin de la portée d'un espion. */
const NEXT_TEST = /\n\s*(?:test|it)(?:\.\w+)?\(/g;

/** Espions muets : `fichier:ligne` de chaque espion sans nom ou dont aucun `expect(nom)` ne suit. */
function muteSpies(file: string, text: string): string[] {
  const found: string[] = [];
  for (const m of text.matchAll(SPY)) {
    const at = m.index;
    const line = text.slice(0, at).split("\n").length;
    const lineStart = text.lastIndexOf("\n", at) + 1;
    const name = /(?:const|let)\s+(\w+)\s*=\s*$/.exec(text.slice(lineStart, at))?.[1];
    NEXT_TEST.lastIndex = at;
    const end = NEXT_TEST.exec(text)?.index ?? text.length;
    const scope = text.slice(at, end);
    const asserted = name !== undefined && new RegExp(`expect\\(\\s*${name}\\s*[).]`).test(scope);
    if (!asserted) found.push(`${file}:${line}`);
  }
  return found;
}

test("console_error_spies_assert_their_calls", () => {
  // La règle elle-même, sur deux exemples.
  expect(muteSpies("a", 'const e = vi.spyOn(console, "error");\nrun();\nexpect(e).toHaveBeenCalledTimes(1);')).toEqual([]);
  expect(muteSpies("b", 'const e = vi.spyOn(console, "error");\nrun();\ne.mockRestore();\ntest("x", () => expect(e));')).toEqual(["b:1"]);
  expect(muteSpies("c", 'vi.spyOn(console, "error").mockImplementation(() => undefined);')).toEqual(["c:1"]);

  const files = testFiles(SRC).filter((f) => !f.endsWith("consoleSpies.test.ts"));
  expect(files.length).toBeGreaterThan(50);
  const mute = files.flatMap((f) => muteSpies(relative(SRC, f), readFileSync(f, "utf8")));
  expect(mute).toEqual([]);
});
