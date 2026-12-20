// Lecture du journal `MA_TEST_LOG` (harnais Tauri, `tests/tauri/harness.ts`) : une ligne JSON par
// événement, ajoutée par l'application pendant que le test lit. Seules les lignes terminées sont
// lues : la dernière, sans fin de ligne, peut être en cours d'écriture (Tâche 17c : `JSON.parse`
// d'une ligne tronquée dans `drop.e2e.ts`) ; elle est lue à la lecture suivante.
export function parseTestLog(text: string): Record<string, unknown>[] {
  const lines = text.split("\n");
  // Après le dernier « \n » : ligne en cours (ou rien).
  lines.pop();
  return lines.filter((l) => l.trim() !== "").map((l) => JSON.parse(l) as Record<string, unknown>);
}
