// Entrées du menu Analyse : « Lancer TR 101 290 et débits », « Contrôler la syntaxe »,
// « Interrompre ». Chaque entrée est inactive exactement quand le bouton équivalent de la vue
// l'est ou n'est pas proposé :
// - lancer TR 101 290 et débits : session prête, aucune passe de transport en attente ou en cours
//   (règle de la vue Débits ; la vue Transport propose alors « Interrompre » à la place) ;
// - contrôler la syntaxe : session prête, et aucune tâche `syntax_check` en cours ou terminée (la
//   vue Syntaxe ne propose le lancement qu'à vide, ou après un échec ou une interruption) ;
// - interrompre : une passe de transport en attente ou en cours (`cancel_job`, comme les boutons
//   des vues Transport et Débits).
// Un envoi en cours (`sent`) les rend toutes inactives, comme dans les vues. L'état vient du
// store (tâches de la session), jamais déduit d'une vue montée ou non.
import type { JobInfo } from "@contract";
import { useT } from "../../i18n/I18nProvider";
import { useSessionAction } from "../../hooks/useSessionAction";
import { useApp, useClient } from "../../store/context";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import type { MenuItem } from "./Menu";

/** Genres lancés par la vue Transport : TR 101 290 et débits, une seule passe sur le fichier. */
const TRANSPORT_KINDS = ["tr101290", "bitrate"] as const;

const live = (j: JobInfo): boolean => j.state === "pending" || j.state === "running";

export function useAnalysisMenu(): MenuItem[] {
  const t = useT();
  const client = useClient();
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const jobs = useApp((s) => s.jobs);
  const session = ready ? sessionId : null;
  const action = useSessionAction(session);

  const sent = action.state === "sent";
  const transport = Object.values(jobs).find((j) => j.session === session && j.kind === "transport" && live(j)) ?? null;
  const check = syntaxJob(jobs);
  const checkable = check === null || check.state === "cancelled" || check.state === "failed";

  const tip = (id: string, off: boolean, why: string): string => t(off ? why : id);
  const noFile = session === null;
  const runOff = noFile || sent || transport !== null;
  const syntaxOff = noFile || sent || !checkable;
  const stopOff = noFile || sent || transport === null;
  return [
    {
      id: "run",
      label: t("menu-analysis-run"),
      tip: tip("menu-analysis-run-tip", runOff, noFile ? "menu-analysis-no-file-tip" : "menu-analysis-run-busy-tip"),
      disabled: runOff,
      run: () => action.run((s) => client.answer("start_analysis", { session: s, kinds: [...TRANSPORT_KINDS] })),
    },
    {
      id: "syntax",
      label: t("menu-analysis-syntax"),
      tip: tip("menu-analysis-syntax-tip", syntaxOff, noFile ? "menu-analysis-no-file-tip" : "menu-analysis-syntax-done-tip"),
      disabled: syntaxOff,
      run: () => action.run((s) => client.answer("start_analysis", { session: s, kinds: ["syntax"] })),
    },
    {
      id: "stop",
      label: t("menu-analysis-stop"),
      tip: tip("menu-analysis-stop-tip", stopOff, noFile ? "menu-analysis-no-file-tip" : "menu-analysis-stop-none-tip"),
      disabled: stopOff,
      run: () => {
        if (transport !== null) action.run((s) => client.call("cancel_job", { session: s, job: transport.job }));
      },
    },
  ];
}
