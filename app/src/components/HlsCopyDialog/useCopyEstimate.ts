// Plan d'une copie locale, commun aux fenêtres HLS et DASH (revue I2 de M8c) : la liste proposée
// (plan d'un choix vide, rendu même au-delà du budget du manifeste), puis l'estimation du choix
// courant. Chaque plan relit les manifestes sur le serveur (jusqu'à une minute, sans annulation) :
// un seul est donc en vol, demandé `ESTIMATE_DEBOUNCE_MS` après le dernier changement du choix. Une
// réponse ne vaut que pour le choix courant ; sinon, le choix courant est demandé à son tour. En
// attente tant qu'aucune réponse n'estime ce choix.
import type { CopyFolder } from "@contract";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { EngineFailure, asFailure } from "../../api/errors";
import { useMsg } from "../../i18n/I18nProvider";
import { useFailureText } from "../EmptyState/EmptyState";

/**
 * Jour local « AAAA-MM-JJ », qui nomme le dossier d'une copie neuve (M8g). `toISOString` donnerait celui
 * d'UTC : la veille ou le lendemain, près de minuit.
 */
export function localDate(now = new Date()): string {
  const pad = (n: number, width: number): string => String(n).padStart(width, "0");
  return `${pad(now.getFullYear(), 4)}-${pad(now.getMonth() + 1, 2)}-${pad(now.getDate(), 2)}`;
}

/** Délai entre le dernier changement du choix et la demande de son estimation (revue I2). */
export const ESTIMATE_DEBOUNCE_MS = 300;

export type CopyPlanState<V> =
  | { status: "pending" }
  | { status: "ready"; view: V }
  | { status: "failed"; message: string; detail: string | null };

/** Échec d'un plan : un refus du moteur (`download`) se suffit, car rien n'a été lancé qui échoue. */
function usePlanFailure(): (e: unknown) => { message: string; detail: string | null } {
  const failureText = useFailureText();
  const msg = useMsg();
  return (e) => {
    const f = asFailure(e);
    return f instanceof EngineFailure && f.error.type === "download" ? { message: msg(f.error.message), detail: null } : failureText(f);
  };
}

/**
 * Liste proposée : `call()` une fois par `key` ; `onReady` reçoit le plan rendu (cases cochées
 * d'emblée).
 */
export function useCopyList<V>(key: string, call: () => Promise<V>, onReady: (view: V) => void): CopyPlanState<V> {
  const planFailure = usePlanFailure();
  const [list, setList] = useState<CopyPlanState<V>>({ status: "pending" });
  useEffect(() => {
    let live = true;
    call().then(
      (view) => {
        if (!live) return;
        setList({ status: "ready", view });
        onReady(view);
      },
      (e: unknown) => {
        if (live) setList({ status: "failed", ...planFailure(e) });
      },
    );
    return () => {
      live = false;
    };
    // Une seule lecture par fenêtre : `planFailure` change avec la langue, pas le plan.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  return list;
}

/**
 * Estimation de `choice` ; `null` : rien à estimer (liste pas encore rendue, choix vide). `last` : la
 * dernière rendue, même pour un autre choix.
 */
export function useCopyEstimate<C, V>(
  choice: C | null,
  call: (choice: C) => Promise<V>,
): { estimate: CopyPlanState<V>; last: CopyPlanState<V> | null } {
  const planFailure = usePlanFailure();
  /** Dernière estimation rendue, et le choix (`key`) qu'elle estime. */
  const [estimated, setEstimated] = useState<{ key: string; plan: CopyPlanState<V> } | null>(null);
  /** Une estimation est en vol ; choix à estimer maintenant ; fenêtre encore montée. */
  const inFlight = useRef(false);
  const latest = useRef<string | null>(null);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const wanted = choice === null ? null : JSON.stringify(choice);
  const send = useRef<(key: string) => void>(() => undefined);
  useLayoutEffect(() => {
    send.current = (key: string): void => {
      inFlight.current = true;
      const settle = (plan: CopyPlanState<V>): void => {
        inFlight.current = false;
        if (!alive.current) return;
        if (key === latest.current) setEstimated({ key, plan });
        else if (latest.current !== null) send.current(latest.current);
      };
      call(JSON.parse(key) as C).then(
        (view) => settle({ status: "ready", view }),
        (e: unknown) => settle({ status: "failed", ...planFailure(e) }),
      );
    };
  });
  useEffect(() => {
    latest.current = wanted;
    if (wanted === null) return;
    const timer = window.setTimeout(() => {
      if (!inFlight.current) send.current(wanted);
    }, ESTIMATE_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [wanted]);
  return {
    estimate: estimated !== null && estimated.key === wanted ? estimated.plan : { status: "pending" },
    last: estimated?.plan ?? null,
  };
}

/**
 * Dossier à annoncer : celui de la liste, puis celui du dernier plan rendu (gardé pendant l'estimation
 * suivante). Aucun après un plan refusé : rien ne sera ni créé ni complété.
 */
export function announcedFolder<V extends { folder?: CopyFolder | null }>(list: CopyPlanState<V>, last: CopyPlanState<V> | null): CopyFolder | null {
  const first = list.status === "ready" ? (list.view.folder ?? null) : null;
  if (last === null) return first;
  return last.status === "ready" ? (last.view.folder ?? first) : null;
}
