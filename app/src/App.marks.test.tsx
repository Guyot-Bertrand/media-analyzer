// Parcours de l'application sur une variante analysée (UI.SEG.MARKS.01, UI.SEG.TRANSPORT.01) :
// losange de la barre de position → onglet Segments, sous-onglet Événements sur l'événement et son
// image, le focus gardé sur le losange ; vue Transport : Page suiv. / Page préc. changent de segment.
// Le faux moteur suit le contrat réel (`events.from` : rang à partir de 1 ; `segments.from` : rang
// à partir de 0 ; `ott_marks` en fractions par octet).
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { EventView, FrameData } from "@contract";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { TransportFailure } from "./api/errors";
import { covers } from "./test/covers";
import { FakeTransport } from "./test/fakeTransport";
import { syntheticFrameData } from "./test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticStructure } from "./test/fixtures/syntheticEngine";
import { SYNTHETIC_NAV_FRAMES, syntheticFrameItem } from "./test/fixtures/syntheticNav";
import { syntheticEvent, syntheticSegment } from "./test/fixtures/syntheticOtt";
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

/** 5 segments de 5 images (25 images) ; le segment 2 est absent, le 4 reconstitué. */
const SEGMENTS = Array.from({ length: 5 }, (_, i) =>
  i === 2
    ? syntheticSegment(i, { state: "missing", error: "404", first_frame: null })
    : syntheticSegment(i, { first_frame: i * 5, reconstructed: i === 4 }),
);
/**
 * 20 événements d'octets : l'événement `seq` est sur l'image `seq` (rang de décodage) ; le 7 a le
 * plus petit instant (1er par temps : la liste est par temps, son rang n'est pas `seq − 1`).
 */
const EVENTS: EventView[] = Array.from({ length: 20 }, (_, k) => ({
  ...syntheticEvent(k + 1),
  frame: k + 1,
  segment: Math.floor((k + 1) / 5),
  ...(k + 1 === 7 ? { time_s: 0.1 } : {}),
}));
/** Ordre par temps (instant, puis `seq`), comme le moteur. */
const BY_TIME = [...EVENTS].sort((a, b) => (a.time_s ?? Infinity) - (b.time_s ?? Infinity) || a.seq - b.seq);

function engine(): QuietTransport {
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
    .on("frame_data", (r) => {
      const fd: FrameData = syntheticFrameData(r.decode_idx, r.video);
      const seg = SEGMENTS[Math.floor(r.decode_idx / 5)];
      return {
        type: "ready",
        session: r.session,
        value: { ...fd, ...(seg === undefined ? {} : { segment: { index: seg.index, seq: seg.seq, uri: seg.uri } }) },
      };
    })
    .on("segments", (r) => ({ type: "ready", session: r.session, value: { total: SEGMENTS.length, rows: SEGMENTS.slice(r.from, r.from + r.count) } }))
    .on("events", (r) => {
      if (r.order !== "time") {
        return { type: "ready", session: r.session, value: { total: EVENTS.length, rows: EVENTS.filter((e) => e.seq >= r.from).slice(0, r.count) } };
      }
      // Par temps : `from` est un rang ; `at_seq`, la page de l'événement et son rang.
      const at = r.at_seq == null ? r.from - 1 : BY_TIME.findIndex((e) => e.seq === r.at_seq);
      const rows = at < 0 ? [] : BY_TIME.slice(at, at + r.count);
      return {
        type: "ready",
        session: r.session,
        value: { total: EVENTS.length, rows, ...(r.at_seq == null || at < 0 ? {} : { from: at + 1 }) },
      };
    })
    .on("ott_marks", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        boundaries: [0.2, 0.4, 0.6, 0.8],
        events: [
          { fraction: 0.1, count: 2, seq: 3, manifest: false },
          { fraction: 0.3, count: 1, seq: 7, manifest: false },
        ],
        reconstructed: [[0.8, 1]],
      },
    }));
  return t;
}

let restore: () => void = () => undefined;
beforeEach(() => {
  const panels = installPanelGeometry();
  // Hauteur visible simulée des listes de Segments (jsdom ne met rien en page) : 10 lignes.
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return (this.dataset["testid"] ?? "").endsWith("-scroller") ? 220 : 0;
    },
  });
  restore = () => {
    if (saved === undefined) Reflect.deleteProperty(proto, "clientHeight");
    else Object.defineProperty(proto, "clientHeight", saved);
    panels();
  };
});
afterEach(() => restore());

const PREFS = { layout: { structure: 20, data: 25, report: 30 }, hidden: { structure: false, data: false, report: false } };
const STATE = {
  connection: "up" as const,
  sessionId: 1,
  session: syntheticReadySession(1),
  selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
  current: { video: SYNTHETIC_VIDEO, presIdx: 2 },
  published: [{ video: SYNTHETIC_VIDEO, published: SYNTHETIC_NAV_FRAMES }],
  index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
};

test("a diamond of the position bar opens Segments › Events on its event and goes to its picture, focus kept", async () => {
  covers("UI.SEG.MARKS.01", "HLS.RECON.07");
  const transport = engine();
  const { store } = renderWithApp(<App />, { transport, state: STATE, prefs: PREFS });
  // Marques de la variante sur la barre : losanges, limites, zone reconstituée.
  const diamonds = await screen.findAllByTestId("posbar-event");
  expect(diamonds).toHaveLength(2);
  expect(screen.getByTestId("posbar-bounds")).toHaveAttribute("data-count", "4");
  expect(screen.getAllByTestId("posbar-recon")).toHaveLength(1);
  // Au clavier : Tab amène au losange arrêt, → au suivant, Entrée (clic du bouton natif).
  const second = diamonds[1] as HTMLElement;
  (diamonds[0] as HTMLElement).focus();
  fireEvent.keyDown(document.activeElement as HTMLElement, { key: "ArrowRight" });
  expect(second).toHaveFocus();
  // La flèche n'a pas fait de pas d'image (gardée par la rangée des losanges).
  expect(store.getState().current?.presIdx).toBe(2);
  fireEvent.click(second);
  // Onglet Segments, sous-onglet Événements, l'événement 7 actif (1er par temps : rang 0).
  await waitFor(() => expect(document.getElementById("tab-segments")).toHaveAttribute("aria-selected", "true"));
  expect(screen.getByTestId("seg-sub-events")).toHaveAttribute("aria-selected", "true");
  // Ligne active de la liste (hors fenêtre rendue possible : jsdom ne met rien en page).
  await waitFor(() => {
    const active = within(screen.getByTestId("ev-table")).getAllByTestId("ev-table-row").find((r) => r.getAttribute("aria-selected") === "true");
    expect(active?.dataset["index"]).toBe("0");
  });
  // Son image devient l'image courante (rang de décodage 7 = présentation 7).
  await waitFor(() => expect(store.getState().current?.presIdx).toBe(7));
  // Le focus reste sur le losange (jamais sur body).
  expect(document.activeElement).not.toBe(document.body);
  expect(screen.getAllByTestId("posbar-event")[1]).toHaveFocus();
  // La liste a été lue au contrat réel, par temps : à partir du rang 1 ; le rang de l'événement demandé.
  const reads = transport.calls.filter((c) => c.method === "events").map((c) => c.request as { from: number; order?: string; at_seq?: number });
  expect(reads).toContainEqual(expect.objectContaining({ from: 1, order: "time" }));
  expect(reads).toContainEqual(expect.objectContaining({ order: "time", at_seq: 7 }));
});

test("a click on a segment boundary goes to the first picture of the segment that starts there", async () => {
  covers("UI.SEG.MARKS.01");
  const { store } = renderWithApp(<App />, { transport: engine(), state: STATE, prefs: PREFS });
  await screen.findAllByTestId("posbar-event");
  const bar = screen.getByTestId("posbar");
  // Barre de 1 000 px (jsdom ne met rien en page).
  vi.spyOn(bar, "getBoundingClientRect").mockReturnValue(DOMRect.fromRect({ x: 0, y: 0, width: 1000, height: 14 }));
  // À 1 px de la limite à 60 % (début du segment 3, 1re image 15).
  fireEvent.click(bar, { clientX: 601 });
  await waitFor(() => expect(store.getState().current?.presIdx).toBe(15));
});

test("Transport: Page Down and Page Up change segment, the banner follows", async () => {
  covers("UI.SEG.TRANSPORT.01");
  const { store } = renderWithApp(<App />, { transport: engine(), state: STATE, prefs: PREFS });
  await screen.findAllByTestId("posbar-event");
  fireEvent.click(document.getElementById("tab-transport") as HTMLElement);
  const banner = await screen.findByTestId("tr-seg");
  await waitFor(() => expect(banner).toHaveAttribute("data-index", "0"));
  // Le segment 2 n'a pas d'image : Page suiv. depuis le segment 1 mène au 3.
  act(() => store.getState().setCurrent(6));
  await waitFor(() => expect(screen.getByTestId("tr-seg")).toHaveAttribute("data-index", "1"));
  fireEvent.keyDown(window, { key: "PageDown" });
  await waitFor(() => expect(store.getState().current?.presIdx).toBe(15));
  await waitFor(() => expect(screen.getByTestId("tr-seg")).toHaveAttribute("data-index", "3"));
  fireEvent.keyDown(window, { key: "PageDown" });
  await waitFor(() => expect(screen.getByTestId("tr-seg")).toHaveAttribute("data-index", "4"));
  expect(await screen.findByTestId("tr-seg-origin")).toHaveAttribute("data-origin", "reconstructed");
  fireEvent.keyDown(window, { key: "PageUp" });
  await waitFor(() => expect(screen.getByTestId("tr-seg")).toHaveAttribute("data-index", "3"));
  expect(store.getState().current?.presIdx).toBe(15);
});

/** Ligne active de la liste `testid` (rang), une fois rendue. */
async function activeRow(testid: string, index: number): Promise<void> {
  await waitFor(() => {
    const active = within(screen.getByTestId(testid))
      .getAllByTestId(`${testid}-row`)
      .find((r) => r.getAttribute("aria-selected") === "true");
    expect(active?.dataset["index"]).toBe(String(index));
  });
}

test("each request is served: two diamonds in a row, then « Show in Segments » of the data panel, then a diamond", async () => {
  covers("UI.SEG.MARKS.01", "DATA.SEG.01");
  const { store } = renderWithApp(<App />, { transport: engine(), state: STATE, prefs: PREFS });
  await screen.findAllByTestId("posbar-event");
  const diamond = (k: number): HTMLElement => screen.getAllByTestId("posbar-event")[k] as HTMLElement;
  // 1er losange (événement 7, rang 0 par temps), puis l'autre (événement 3, rang 3) : la 2e demande
  // est servie.
  fireEvent.click(diamond(1));
  await activeRow("ev-table", 0);
  fireEvent.click(diamond(0));
  await activeRow("ev-table", 3);
  await waitFor(() => expect(store.getState().current?.presIdx).toBe(3));
  // Panneau Données : « Voir dans Segments » du segment de l'image 3 (segment 0) → sous-onglet Segments.
  fireEvent.click(await screen.findByTestId("data-seg-show"));
  await waitFor(() => expect(screen.getByTestId("seg-sub-segments")).toHaveAttribute("aria-selected", "true"));
  await activeRow("seg-table", 0);
  // Puis un losange : retour au sous-onglet Événements, sur son événement.
  fireEvent.click(diamond(1));
  await waitFor(() => expect(screen.getByTestId("seg-sub-events")).toHaveAttribute("aria-selected", "true"));
  await activeRow("ev-table", 0);
  expect(store.getState().segmentsTarget).toBeNull();
  // Quatre parcours de l'application montée : plus long que le délai par défaut sous la suite complète.
}, 20_000);
