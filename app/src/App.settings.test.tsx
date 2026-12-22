// Parcours de l'application : marque « Certificat ignoré » de la barre d'état → Réglages › Réseau
// (HANDOFF, StatusBar.dc.html), « Ignorer les erreurs de certificat » coché et son avertissement,
// fermeture : focus rendu à la marque. Onglet Segments → réglages ouverts sur OTT. Le faux moteur
// suit le contrat réel (`tls_insecure` de la session ouverte, `settings` sans sections M8a quand
// elles sont absentes, `set_settings` rend la valeur gardée).
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { Settings } from "@contract";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { TransportFailure } from "./api/errors";
import { covers } from "./test/covers";
import { FakeTransport } from "./test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticSettings, syntheticStructure } from "./test/fixtures/syntheticEngine";
import { SYNTHETIC_NAV_FRAMES, syntheticFrameItem } from "./test/fixtures/syntheticNav";
import { ottVariant, syntheticOttTree } from "./test/fixtures/syntheticTree";
import { installPanelGeometry } from "./test/panelGeometry";
import { renderWithApp } from "./test/render";

vi.mock("./video/gl", () => import("./test/fakeGl"));

/** Transport dont les méthodes sans gestionnaire restent sans réponse (vues sans rapport avec le test). */
class QuietTransport extends FakeTransport {
  override async call<M extends Parameters<FakeTransport["call"]>[0]>(
    method: M,
    request: Parameters<FakeTransport["call"]>[1],
  ): ReturnType<FakeTransport["call"]> {
    try {
      return await super.call(method, request as never);
    } catch (e) {
      if (e instanceof TransportFailure && e.kind === "unknown_method") return new Promise(() => undefined);
      throw e;
    }
  }
}

function engine(): { t: QuietTransport; saved: Settings[] } {
  const saved: Settings[] = [];
  let value = syntheticSettings();
  const t = new QuietTransport();
  t.on("structure", (r) => ({
    type: "ready",
    session: r.session,
    value: syntheticOttTree([ottVariant(0, { analyzed: true }, "ok", syntheticStructure().root.children)]),
  }))
    .on("session", () => syntheticReadySession(1))
    .on("select_video", (r) => ({ session: r.session, value: null }))
    .on("frames_window", (r) => {
      const items = [];
      for (let p = r.pres_idx; p < SYNTHETIC_NAV_FRAMES && items.length < r.count; p++) items.push(syntheticFrameItem(p));
      return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: SYNTHETIC_NAV_FRAMES, items } };
    })
    .on("settings", () => value)
    .on("set_settings", (r) => {
      saved.push(r.settings);
      value = r.settings;
      return value;
    })
    .on("workspace_usage", () => ({ used_bytes: 0, max_bytes: 20 * 1024 ** 3, free_disk_bytes: null, can_empty: false }));
  return { t, saved };
}

let restore: () => void = () => undefined;
beforeEach(() => {
  restore = installPanelGeometry();
});
afterEach(() => restore());

const PREFS = { layout: { structure: 20, data: 25, report: 30 }, hidden: { structure: false, data: false, report: false } };
const STATE = {
  connection: "up" as const,
  sessionId: 1,
  session: syntheticReadySession(1),
  settings: syntheticSettings(),
  selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
  current: { video: SYNTHETIC_VIDEO, presIdx: 2 },
  published: [{ video: SYNTHETIC_VIDEO, published: SYNTHETIC_NAV_FRAMES }],
  index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
};

test("the « certificate ignored » mark opens Settings › Network and gets the focus back when they close", async () => {
  covers("UI.SET.01", "NET.TLS.02");
  const { t, saved } = engine();
  renderWithApp(<App />, { transport: t, state: STATE, prefs: PREFS });
  // Contenu ouvert et barre d'état rendue, sans marque tant que le moteur n'a rien dit.
  await waitFor(() => expect(document.getElementById("tab-segments")).not.toBeNull());
  expect(screen.queryByTestId("status-cert-ignored")).toBeNull();
  act(() => t.emit({ type: "tls_insecure", session: 1, host: "packager-lab.local" }));
  const mark = await screen.findByTestId("status-cert-ignored");
  expect(mark.tagName).toBe("BUTTON");
  expect(mark).toHaveAttribute("aria-haspopup", "dialog");
  // Au clavier : focus sur la marque, Entrée (clic du bouton natif).
  mark.focus();
  fireEvent.click(mark);
  const d = await screen.findByRole("dialog", { name: "Réglages" });
  await within(d).findByRole("tabpanel");
  const tab = within(d).getByRole("tab", { name: "Réseau" });
  expect(tab).toHaveAttribute("aria-selected", "true");
  expect(tab).toHaveFocus();
  // L'option qui a mené à la marque, réglée sur place : son avertissement en ligne.
  const insecure = within(d).getByRole("checkbox", { name: "Ignorer les erreurs de certificat" });
  expect(insecure).not.toBeChecked();
  fireEvent.click(insecure);
  expect(within(d).getByTestId("set-net-insecure-warn")).toBeInTheDocument();
  fireEvent.click(insecure);
  // Échap : fermé sans rien écrire, focus rendu à la marque (jamais sur body).
  fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Réglages" })).toBeNull());
  await waitFor(() => expect(screen.getByTestId("status-cert-ignored")).toHaveFocus());
  expect(saved).toEqual([]);
  // Rouverte et fermée par OK : même retour.
  fireEvent.click(screen.getByTestId("status-cert-ignored"));
  const again = await screen.findByRole("dialog", { name: "Réglages" });
  await within(again).findByRole("tabpanel");
  fireEvent.click(within(again).getByRole("button", { name: "OK" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Réglages" })).toBeNull());
  await waitFor(() => expect(screen.getByTestId("status-cert-ignored")).toHaveFocus());
  expect(document.activeElement).not.toBe(document.body);
});

test("settings opened from the Segments tab show the OTT section", async () => {
  covers("UI.SET.01");
  const { t } = engine();
  renderWithApp(<App />, { transport: t, state: STATE, prefs: PREFS });
  await waitFor(() => expect(document.getElementById("tab-segments")).not.toBeNull());
  fireEvent.click(document.getElementById("tab-segments") as HTMLElement);
  await waitFor(() => expect(document.getElementById("tab-segments")).toHaveAttribute("aria-selected", "true"));
  fireEvent.click(screen.getByTestId("toolbar-settings"));
  const d = await screen.findByRole("dialog", { name: "Réglages" });
  await within(d).findByRole("tabpanel");
  expect(within(d).getByRole("tab", { name: "OTT" })).toHaveAttribute("aria-selected", "true");
  expect(within(d).getByRole("checkbox", { name: "Reconstituer les segments non listés d’un direct" })).toBeChecked();
});
