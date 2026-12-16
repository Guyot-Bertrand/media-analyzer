// Choix du transport : mock d'enregistrements (construction `--mode mock`, `VITE_MOCK=1`, et
// `?mock=<nom>` dans l'URL), application à fenêtre (Tauri : commandes, `frame://`, événements) ou
// pont local (jeton de `?token=` s'il y en a un, voir `readToken` ; le pont dit par `host/info`
// s'il en exige un, voir `connectBridge`).
//
// Le mock n'est chargé que par un import dynamique sous `import.meta.env.VITE_MOCK === "1"` : la
// construction normale (`dist/`, servie par le pont) l'élague, enregistrements compris
// (`cargo xtask ui check` le vérifie).
import { bridgeBase, connectBridge, readToken } from "./bridge";
import { TransportFailure } from "./errors";
import type { Host, Transport } from "./types";

const loadMock = import.meta.env.VITE_MOCK === "1" ? () => import("./mock") : null;

/** Transport et hôte de l'interface d'après la construction et l'URL. */
export async function selectBackend(
  loc: Location,
  env: ImportMetaEnv,
): Promise<{ transport: Transport; host: Host }> {
  const name = new URLSearchParams(loc.search).get("mock");
  if (env["VITE_MOCK"] === "1" && name !== null && loadMock !== null) {
    const { MockTransport, loadRecordings, mockHost } = await loadMock();
    const rec = (await loadRecordings()).get(name);
    if (rec === undefined) {
      throw new TransportFailure("mock_miss", `enregistrement inconnu : ${name}`);
    }
    return { transport: new MockTransport(rec), host: mockHost };
  }
  // Test de `isTauri` en ligne : `./tauri` (et `@tauri-apps/api`) ne se charge que dans la fenêtre.
  if ("__TAURI_INTERNALS__" in window) {
    const { TauriTransport, tauriHost } = await import("./tauri");
    return { transport: new TauriTransport(), host: tauriHost() };
  }
  const token = readToken(loc, window.history, window.sessionStorage);
  const base = bridgeBase(loc.href, import.meta.env.BASE_URL);
  const { transport, host } = await connectBridge({ base, token });
  transport.watchWake(window, document);
  transport.autoReconnect();
  return { transport, host };
}
