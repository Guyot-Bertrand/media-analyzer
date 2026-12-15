// Action d'une vue sur la session (lancer une analyse, l'interrompre) : « envoyée » jusqu'à la
// réponse, puis rien (réussie) ou l'échec, dit dans la vue. Propre à la session : une réponse
// tardive d'une session remplacée ne touche jamais l'état de la suivante (revue finale V-m2 : un
// seul motif pour les vues Débit, Transport, Syntaxe et le bandeau des analyses).
import type { SessionId } from "@contract";
import { useState } from "react";
import { asFailure } from "../api/errors";
import type { Failure } from "../components/EmptyState/EmptyState";

export interface SessionAction {
  /** `sent` pendant l'envoi, l'échec de la dernière action, ou `null`. */
  state: "sent" | Failure | null;
  /** Envoie `send` pour la session courante ; `onDone` à la réussite (même session). */
  run(send: (session: SessionId) => Promise<unknown>, onDone?: (session: SessionId) => void): void;
}

export function useSessionAction(session: SessionId | null): SessionAction {
  const [action, setAction] = useState<{ session: SessionId; state: "sent" | Failure } | null>(null);
  const state = action !== null && action.session === session ? action.state : null;
  const run = (send: (s: SessionId) => Promise<unknown>, onDone?: (s: SessionId) => void): void => {
    if (session === null) return;
    const s = session;
    setAction({ session: s, state: "sent" });
    send(s).then(
      () => {
        setAction((x) => (x !== null && x.session === s ? null : x));
        onDone?.(s);
      },
      (e: unknown) => {
        const error = asFailure(e);
        setAction((x) => (x !== null && x.session === s ? { session: s, state: error } : x));
      },
    );
  };
  return { state, run };
}
