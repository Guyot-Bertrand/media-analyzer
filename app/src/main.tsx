import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { bootBackend } from "./api/boot";
import { EngineClient } from "./api/client";
import { selectBackend } from "./api/select";
import { installPseudo } from "./i18n/bundles";
import { pseudoRequested } from "./i18n/locale";
import { createAppStore } from "./store/app";
import { AppProvider } from "./store/context";
import { browserPrefs, startWhenReady } from "./startup";
import "./styles/global.css";

const root = document.getElementById("root");
if (root === null) {
  throw new Error("élément #root absent de index.html");
}
// Transport choisi en arrière-plan ; un échec (journalisé) laisse la connexion `down`, et
// `reconnect()` du store, `online` ou le retour de la page relancent le choix sans recharger.
const backend = bootBackend(() => selectBackend(window.location, import.meta.env), {
  win: window,
  doc: document,
});
const client = new EngineClient(backend.transport);
const store = createAppStore(client, browserPrefs(window));
// Constantes remplacées à la construction : dans `dist/` (servie par le pont), la condition est
// fausse, le test de `?pseudo=1` et l'`import()` de la pseudo-langue disparaissent (aucun morceau
// `pseudo` n'est construit ; contrôlé par `cargo xtask ci`, étape « mock hors de dist »).
const pseudo =
  (import.meta.env.DEV || import.meta.env.MODE === "mock") &&
  pseudoRequested(window.location.search, import.meta.env);
const ready = pseudo ? import("./i18n/pseudo").then(installPseudo) : Promise.resolve();
void startWhenReady(root, ready, (loaded) => {
  createRoot(root).render(
    <StrictMode>
      <AppProvider client={client} host={backend.host} store={store}>
        <App pseudo={pseudo && loaded} />
      </AppProvider>
    </StrictMode>,
  );
});
