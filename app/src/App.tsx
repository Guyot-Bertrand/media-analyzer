import { useEffect, useState } from "react";
import type * as React from "react";
import type { Host, Transport } from "./api/types";

/** Transport et hôte choisis au démarrage (`selectBackend`). */
export interface Backend {
  transport: Transport;
  host: Host;
}

/**
 * Racine de l'interface ; les vues de l'écran principal s'y ajoutent au fil des tâches de M6a.
 * Témoin `connection` (`data-state` : `up` ou `down`) branché sur `Transport.onConnection` ; le
 * store (Tâche 7) le reprend, la barre d'état (Tâche 20) le remplace.
 */
export function App({ backend }: { backend?: Promise<Backend> }): React.JSX.Element {
  const [up, setUp] = useState(false);
  useEffect(() => {
    if (backend === undefined) return;
    let unsubscribe: (() => void) | null = null;
    let live = true;
    backend.then(
      ({ transport }) => {
        if (live) unsubscribe = transport.onConnection(setUp);
      },
      () => {
        // Échec journalisé une fois par `main.tsx` (l'effet tourne deux fois en StrictMode).
      },
    );
    return () => {
      live = false;
      unsubscribe?.();
    };
  }, [backend]);
  return (
    <div className="app-root" data-testid="app-root">
      <span data-testid="connection" data-state={up ? "up" : "down"} hidden />
    </div>
  );
}
