// Octets d'une AU pour la vue hexadécimale (`syntax_bytes`, hors JSON). Le moteur ne les rend
// qu'après un `syntax_frame` de l'image qui les porte : l'appelant ne les demande qu'une fois la
// syntaxe de l'image courante reçue. Une réponse arrivée pour une autre demande (autre session,
// autre image, autre essai) est ignorée. Une AU plus gardée par le moteur est une erreur
// `NotReady { AuNotLoaded }` : l'appelant relance alors `syntax_frame` avant de relire. Le moteur
// rend toujours un corps pour `syntax_bytes` ; un `null` du transport serait une faute de
// protocole, dite comme une erreur, jamais montrée comme une AU vide.
import type { SessionId } from "@contract";
import { useEffect, useState } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useClient } from "../../store/context";
import type { Failure } from "../EmptyState/EmptyState";

export type BytesState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ready"; bytes: Uint8Array }
  | { status: "error"; error: Failure };

export function useSyntaxBytes(
  request: { session: SessionId; video: number; decode_idx: number } | null,
  attempt: number,
): BytesState {
  const client = useClient();
  const key = request === null ? null : `${request.session}:${request.video}:${request.decode_idx}#${attempt}`;
  const [settled, setSettled] = useState<{ key: string; state: BytesState } | null>(null);
  useEffect(() => {
    if (key === null || request === null) return;
    let live = true;
    client.bytes("syntax_bytes", request).then(
      (b) => {
        if (!live) return;
        setSettled({
          key,
          state:
            b === null
              ? { status: "error", error: new TransportFailure("other", "syntax_bytes: no body") }
              : { status: "ready", bytes: new Uint8Array(b) },
        });
      },
      (e: unknown) => {
        if (!live) return;
        const error = e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
        setSettled({ key, state: { status: "error", error } });
      },
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- la clé résume la demande
  }, [client, key]);
  if (key === null) return { status: "idle" };
  if (settled === null || settled.key !== key) return { status: "loading" };
  return settled.state;
}
