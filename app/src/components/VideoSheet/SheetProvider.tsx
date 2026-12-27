// Une seule lecture de la fiche pour toute l'application : la fiche, la barre d'état et le rapport disent le
// même état du contrôle et les mêmes comptes. Deux lectures séparées s'annuleraient l'une l'autre dans le
// moteur (une requête d'une méthode y remplace la précédente).
import { createContext, useContext, useEffect, useMemo, useState, type JSX, type ReactNode } from "react";
import { useVideoSheet, type SheetState } from "./useVideoSheet";

const StateContext = createContext<SheetState | null>(null);
/** Dit que la fiche est à l'écran ; rend de quoi dire qu'elle ne l'est plus. */
const ShownContext = createContext<(() => () => void) | null>(null);

export function SheetProvider({ children }: { children: ReactNode }): JSX.Element {
  const [shown, setShown] = useState(0);
  const state = useVideoSheet(shown > 0);
  const show = useMemo(
    () => () => {
      setShown((n) => n + 1);
      return () => setShown((n) => n - 1);
    },
    [],
  );
  return (
    <ShownContext.Provider value={show}>
      <StateContext.Provider value={state}>{children}</StateContext.Provider>
    </ShownContext.Provider>
  );
}

/** État partagé de la fiche ; `null` hors d'un `SheetProvider` (composant montré seul). */
export function useSheetState(): SheetState | null {
  return useContext(StateContext);
}

/** Garde la fiche relue au fil du contrôle tant que l'appelant est monté. */
export function useSheetShown(): void {
  const show = useContext(ShownContext);
  useEffect(() => show?.(), [show]);
}
