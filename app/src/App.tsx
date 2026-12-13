import type * as React from "react";

/** Racine de l'interface ; les vues de l'écran principal s'y ajoutent au fil des tâches de M6a. */
export function App(): React.JSX.Element {
  return <div className="app-root" data-testid="app-root" />;
}
