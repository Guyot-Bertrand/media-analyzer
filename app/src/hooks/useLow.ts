// Fenêtre basse (moins de `LOW_HEIGHT` px), suivie.
import { useEffect, useState } from "react";
import { LOW_HEIGHT } from "../components/AppShell/layout";

export function useLow(): boolean {
  const [low, setLow] = useState(() => window.innerHeight < LOW_HEIGHT);
  useEffect(() => {
    const onResize = (): void => setLow(window.innerHeight < LOW_HEIGHT);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return low;
}
