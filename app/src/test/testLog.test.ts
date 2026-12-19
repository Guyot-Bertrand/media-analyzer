// Journal `MA_TEST_LOG` de l'application (une ligne JSON par événement, écrite par
// `ma_desktop::test_log`) lu par le harnais Tauri pendant que l'application y écrit.
import { describe, expect, test } from "vitest";
import { parseTestLog } from "./testLog";

describe("test log", () => {
  test("complete lines are read, in order", () => {
    expect(parseTestLog('{"event":"files_ready"}\n{"event":"drop","paths":["/a.ts"]}\n')).toEqual([
      { event: "files_ready" },
      { event: "drop", paths: ["/a.ts"] },
    ]);
    expect(parseTestLog("")).toEqual([]);
  });

  // Tâche 17c : lecture pendant une écriture (course vue dans `drop.e2e.ts`) : la dernière ligne,
  // sans fin de ligne, est en cours d'écriture ; elle est laissée pour la lecture suivante.
  test("a line being written is left for the next read", () => {
    expect(parseTestLog('{"event":"files_ready"}\n{"event":"drop","pa')).toEqual([{ event: "files_ready" }]);
    expect(parseTestLog('{"event":"files_ready"}\n{"event":"drop","paths":["/a.ts"]}')).toEqual([{ event: "files_ready" }]);
  });
});
