// Export d'une vue pendant l'analyse du transport : le résumé TR 101 290 (`tr_summary`) et les
// débits (`bitrates`) ne contiennent que ce que la passe a déjà mesuré. L'état « en cours » est celui
// de la tâche `transport` de la session (en attente ou en cours), tel que le moteur le rend.
import type { JobInfo } from "@contract";
import type { ExportSource } from "../ExportDialog/ExportDialog";

/** Une passe `transport` de la session est en attente ou en cours. */
export function transportRunning(jobs: Record<number, JobInfo>): boolean {
  return Object.values(jobs).some((j) => j.kind === "transport" && (j.state === "pending" || j.state === "running"));
}

/** Contenu exporté que la passe du transport remplit : partiel tant qu'elle tourne. */
export function fedByTransport(source: ExportSource): boolean {
  return source.kind === "view" && (source.view.type === "tr_summary" || source.view.type === "bitrates");
}
