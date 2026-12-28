// État des analyses de la session (`analyses`) : dernière analyse de chaque genre, et contrôle de conformité
// de chaque vidéo. Relu quand une tâche change d'état, quand les réglages qui en décident changent, et, tant
// que le contrôle avance sur plusieurs vidéos, une fois par seconde au plus : la réponse vient de la mémoire
// du moteur.
import type { Analyses, SessionId } from "@contract";
import { useEffect, useRef, useState } from "react";
import { useApp, useClient } from "../store/context";

const RUNNING_MS = 1000;

/** `null` : pas de session, pas encore lu, ou lecture en échec. */
export function useAnalyses(session: SessionId | null): Analyses | null {
  const client = useClient();
  // États des tâches de la session (pas leur avancement) : la clé ne change qu'à une transition.
  const jobStates = useApp((s) =>
    Object.values(s.jobs)
      .map((j) => `${j.job}:${j.state}`)
      .join(","),
  );
  const several = useApp((s) => (s.session?.file?.videos.length ?? 0) > 1);
  const indexEnded = useApp((s) => s.index?.complete === true || s.index?.cancelled === true);
  const settings = useApp((s) => (s.settings === null ? "" : JSON.stringify([s.settings.conformance, s.settings.timing, s.settings.analysis.launch])));
  const [ticks, setTicks] = useState(0);
  const readAt = useRef(-RUNNING_MS);
  useEffect(
    () =>
      client.onEvent((e) => {
        if (e.type === "resync" || (e.type === "analysis_available" && e.session === session)) {
          setTicks((n) => n + 1);
        } else if (several && e.type === "job" && e.job.session === session && e.job.kind === "syntax_check") {
          const now = performance.now();
          if (now - readAt.current < RUNNING_MS) return;
          readAt.current = now;
          setTicks((n) => n + 1);
        }
      }),
    [client, session, several],
  );
  const key = [session ?? "", jobStates, indexEnded, settings, ticks].join("|");
  const [read, setRead] = useState<{ session: SessionId; value: Analyses | null } | null>(null);
  useEffect(() => {
    if (session === null) return undefined;
    let live = true;
    client.answer("analyses", { session }).then(
      (value) => {
        if (live) setRead({ session, value });
      },
      // Lecture en échec : aucun état connu, relu à la transition suivante.
      () => {
        if (live) setRead({ session, value: null });
      },
    );
    return () => {
      live = false;
    };
  }, [client, session, key]);
  // Pendant une relecture, la dernière lecture de la même session reste montrée.
  return read !== null && read.session === session ? read.value : null;
}
