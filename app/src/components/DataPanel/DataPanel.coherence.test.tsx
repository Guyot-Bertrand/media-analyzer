// Une seule image à la fois dans le panneau Données : réponses du moteur retenues, dans le désordre, en
// échec, d'une autre piste ou d'un autre fichier. À chaque changement du DOM, toutes les valeurs
// affichées viennent de la même image, et `aria-busy` dit si ce n'est pas l'image courante.
import type { ApiError } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, test } from "vitest";
import { syntheticAlignment, syntheticDataEngine, syntheticFrameData, syntheticSeqStats } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { SYNTHETIC_NAV_FRAMES, syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import { covers } from "../../test/covers";
import { renderWithApp } from "../../test/render";
import { DataPanel } from "./DataPanel";

const OTHER = SYNTHETIC_VIDEO + 1;
type Tab = "seq" | "ts";
type Reader = "frames_window" | "frame_data" | "alignment" | "seq_stats";

/** Valeur affichée (espaces retirées), `null` si la ligne est absente. */
function shown(keyId: string): string | null {
  const text = document.querySelector(`[data-testid="kv"][data-key="${keyId}"] [data-testid="kv-text"]`)?.textContent;
  return text === undefined ? null : text.replace(/\s/g, "");
}

/** Nombre qui suit `prefix` dans la valeur affichée. */
function num(keyId: string, prefix = ""): number | null {
  const m = new RegExp(`${prefix}(\\d+)`).exec(shown(keyId) ?? "");
  return m === null ? null : Number(m[1]);
}

const PRES = Array.from({ length: SYNTHETIC_NAV_FRAMES }, (_, i) => i);
const presOf = (read: (pres: number) => number | null, v: number | null): number | null =>
  v === null ? null : (PRES.find((p) => read(p) === v) ?? -1);

/** Images d'où viennent les valeurs affichées, une par ligne propre à l'image. */
function imagesShown(): number[] {
  const item = syntheticFrameItem;
  const found = [
    num("data-pres"),
    num("data-decode"),
    num("data-poc"),
    presOf((p) => 12_345 + p, num("data-size")),
    presOf((p) => item(p).pts, num("data-pts")),
    presOf((p) => item(p).dts, num("data-dts")),
    presOf((p) => item(p).packet, num("data-packet")),
    presOf((p) => item(p).offset, num("data-offset")),
    presOf((p) => item(p).pts, num("data-track-audio", "PTS")),
    presOf((p) => (item(p).pts ?? 0) + 300, num("data-track-scte35", "arrivée")),
  ];
  return [...new Set(found.filter((p) => p !== null))];
}

const busy = (): boolean => screen.getByRole("tabpanel").getAttribute("aria-busy") === "true";

/** Laisse passer les réponses déjà données (microtâches), sans délai d'horloge. */
async function settle(): Promise<void> {
  await act(async () => {
    for (let i = 0; i < 20; i += 1) await Promise.resolve();
  });
}

const observers: MutationObserver[] = [];
afterEach(() => observers.splice(0).forEach((o) => o.disconnect()));

interface Setup {
  step(pres: number): void;
  /** Répond aux lectures retenues de `method` pour l'image `pres` (les lectures de la piste pour `seq_stats`). */
  answer(method: Reader, pres: number): Promise<void>;
  /** Défauts relevés à chaque changement du DOM. */
  faults: string[];
  store: ReturnType<typeof renderWithApp>["store"];
}

/**
 * Panneau sur l'image 12, onglet `tab` ; ensuite les lectures de `held` attendent `answer`.
 * `refused` : réponse de `alignment` à chaque image (refus du moteur, comme
 * `no_reference_frame`).
 */
async function setup(tab: Tab, held: readonly Reader[], failing: Partial<Record<Reader, number>> = {}, refused: ApiError | null = null): Promise<Setup> {
  const nav = syntheticDataEngine();
  const waiting: { method: Reader; pres: number; go: () => void }[] = [];
  let holding = false;
  // Échec définitif : une lecture partagée remplacée dans le moteur (`cancelled`, `unknown_job`) est relue.
  const error: ApiError = { type: "not_ready", reason: "index_incomplete" };
  function reply<T>(method: Reader, pres: number, value: T): Promise<T | ApiError> {
    const out = failing[method] === pres ? error : method === "alignment" && refused !== null ? refused : value;
    if (!holding || !held.includes(method)) return Promise.resolve(out);
    return new Promise((resolve) => waiting.push({ method, pres, go: () => resolve(out) }));
  }
  nav.transport
    .on("frames_window", (r) =>
      reply("frames_window", r.pres_idx, {
        type: "ready" as const,
        session: r.session,
        value: { video: r.video, mode: r.mode, published: SYNTHETIC_NAV_FRAMES, items: [syntheticFrameItem(r.pres_idx)] },
      }),
    )
    .on("frame_data", (r) => reply("frame_data", r.decode_idx, { type: "ready" as const, session: r.session, value: syntheticFrameData(r.decode_idx, r.video) }))
    .on("seq_stats", (r) => reply("seq_stats", 0, { type: "ready" as const, session: r.session, value: syntheticSeqStats(r.video) }))
    .on("alignment", (r) =>
      reply("alignment", r.pres_idx, { type: "ready" as const, session: r.session, value: syntheticAlignment(r.video, r.pres_idx, { type: "complete" }) }),
    );
  const { store } = renderWithApp(<DataPanel />, {
    transport: nav.transport,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx: 12 },
      published: [{ video: SYNTHETIC_VIDEO, published: SYNTHETIC_NAV_FRAMES }],
      index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
    },
  });
  if (tab === "ts") fireEvent.click(screen.getByRole("tab", { name: /Transport/ }));
  const last = tab === "seq" ? "data-poc" : refused === null ? "data-track-audio" : "data-offset";
  await waitFor(() => expect(shown(last)).not.toBeNull());
  await waitFor(() => expect(shown(tab === "seq" ? "data-frames" : "data-pts-delta")).not.toBe("—"));
  expect(imagesShown()).toEqual([12]);
  expect(busy()).toBe(false);

  const faults: string[] = [];
  const check = (): void => {
    const images = imagesShown();
    const current = store.getState().current?.presIdx ?? -1;
    if (images.length > 1) faults.push(`images mêlées : ${images.join(", ")}`);
    if (images.length > 0 && busy() !== !images.includes(current)) faults.push(`aria-busy ${busy()} : image ${images.join(", ")}, courante ${current}`);
  };
  const obs = new MutationObserver(check);
  obs.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  observers.push(obs);
  holding = true;
  return {
    step: (pres) => act(() => store.getState().setCurrent(pres)),
    answer: async (method, pres) => {
      await settle();
      const ready = waiting.filter((w) => w.method === method && w.pres === pres);
      expect(ready.length, `${method} ${pres} : aucune lecture en attente`).toBeGreaterThan(0);
      for (const w of ready) {
        waiting.splice(waiting.indexOf(w), 1);
        w.go();
      }
      await settle();
      check();
    },
    faults,
    store,
  };
}

describe("data panel shows one picture at a time", () => {
  const cases: readonly { tab: Tab; first: Reader; then: Reader }[] = [
    { tab: "seq", first: "frames_window", then: "frame_data" },
    { tab: "ts", first: "frames_window", then: "alignment" },
    { tab: "ts", first: "alignment", then: "frames_window" },
  ];
  for (const { tab, first, then } of cases) {
    test(`${tab} tab keeps the whole previous picture until the next one is complete, ${first} answering first`, async () => {
      const s = await setup(tab, [first, then]);
      const rows = screen.getAllByTestId("kv");
      s.step(13);
      expect([imagesShown(), busy()]).toEqual([[12], true]);
      await s.answer(first, 13);
      expect([imagesShown(), busy()]).toEqual([[12], true]);
      await s.answer(then, 13);
      expect([imagesShown(), busy()]).toEqual([[13], false]);
      // Lignes jamais démontées.
      expect(screen.getAllByTestId("kv")).toEqual(rows);
      expect(s.faults).toEqual([]);
    });
  }

  const single: readonly [Tab, Reader][] = [["seq", "frames_window"], ["seq", "frame_data"], ["ts", "frames_window"], ["ts", "alignment"]];
  for (const [tab, held] of single) {
    test(`${tab} tab with ${held} held and late answers of skipped pictures`, async () => {
      const s = await setup(tab, [held]);
      s.step(13);
      await settle();
      expect([imagesShown(), busy()]).toEqual([[12], true]);
      s.step(14);
      await settle();
      expect([imagesShown(), busy()]).toEqual([[12], true]);
      await s.answer(held, 14);
      expect([imagesShown(), busy()]).toEqual([[14], false]);
      // Réponse de l'image sautée, après coup : sans effet.
      await s.answer(held, 13);
      expect([imagesShown(), busy()]).toEqual([[14], false]);
      expect(s.faults).toEqual([]);
    });

    test(`${tab} tab coming back to the kept picture is not busy, ${held} held`, async () => {
      const s = await setup(tab, [held]);
      s.step(13);
      s.step(12);
      expect([imagesShown(), busy()]).toEqual([[12], false]);
      expect(s.faults).toEqual([]);
    });
  }

  const failures: readonly [Tab, Reader][] = [["seq", "frames_window"], ["seq", "frame_data"], ["ts", "frames_window"], ["ts", "alignment"]];
  for (const [tab, method] of failures) {
    test(`${tab} tab never keeps the previous picture when ${method} fails, nor brings it back`, async () => {
      const s = await setup(tab, [method], { [method]: 13 });
      s.step(13);
      await s.answer(method, 13);
      expect(screen.getAllByRole("alert").length).toBeGreaterThan(0);
      expect(imagesShown()).not.toContain(12);
      expect(busy()).toBe(false);
      s.step(14);
      expect(imagesShown()).not.toContain(12);
      await s.answer(method, 14);
      expect([imagesShown(), busy()]).toEqual([[14], false]);
      expect(s.faults).toEqual([]);
    });
  }

  // Tâche 17c, A1, revue en M7 (3e partie, Tâche 6) : un refus d'alignement (`unsupported`, ici
  // `no_reference_frame`, gardée au contrat bien que le moteur ne la rende plus depuis M8-0) ne retire
  // pas l'image gardée : réponse complète (paquets de l'image, note à la place des autres pistes),
  // jamais un « Chargement » à chaque pas.
  test("ts tab on pictures whose alignment is refused keeps one picture per step", async () => {
    const refused: ApiError = { type: "unsupported", reason: "no_reference_frame" };
    const s = await setup("ts", ["frames_window", "alignment"], {}, refused);
    const note = (): string | null | undefined => screen.getByTestId("data-group-tracks").querySelector(".dp-note")?.textContent;
    expect(note()).toMatch(/même instant/);
    expect(screen.queryAllByRole("alert")).toEqual([]);
    for (const pres of [13, 14, 15]) {
      s.step(pres);
      expect(screen.queryByText(/Chargement/)).toBeNull();
      expect([imagesShown(), busy()]).toEqual([[pres - 1], true]);
      await s.answer("alignment", pres);
      expect([imagesShown(), busy()]).toEqual([[pres - 1], true]);
      await s.answer("frames_window", pres);
      expect([imagesShown(), busy()]).toEqual([[pres], false]);
      expect(note()).toMatch(/même instant/);
      expect(screen.queryAllByRole("alert")).toEqual([]);
    }
    expect(s.faults).toEqual([]);
  });

  test("seq tab never shows values of another track, even after its window", async () => {
    const s = await setup("seq", ["frames_window", "frame_data", "seq_stats"]);
    act(() => s.store.setState({ current: { video: OTHER, presIdx: 12 }, published: [{ video: OTHER, published: 25 }] }));
    expect(screen.queryAllByTestId("kv")).toEqual([]);
    await s.answer("frames_window", 12);
    // Même rang d'image, autre piste : ni données d'image ni séquence de l'ancienne.
    expect(shown("data-poc")).toBeNull();
    expect(shown("data-codec")).toBeNull();
    await s.answer("frame_data", 12);
    expect(shown("data-poc")).toBe("12");
    // Statistiques de l'ancienne piste : jamais sous la nouvelle.
    expect(shown("data-frames")).toBe("—");
    await s.answer("seq_stats", 0);
    expect(shown("data-frames")).toBe("25");
  });

  // M8-0, Tâche 9 : toute vidéo d'un programme est alignée dans son propre repère ; la vidéo
  // secondaire montre ses paquets et la piste audio alignée, sans note de refus.
  test("ts tab of a secondary video shows its alignment without any refusal note", async () => {
    covers("DATA.ALIGN.01");
    const s = await setup("ts", ["frames_window", "alignment"]);
    act(() => s.store.setState({ current: { video: OTHER, presIdx: 12 }, published: [{ video: OTHER, published: 25 }] }));
    await s.answer("frames_window", 12);
    await s.answer("alignment", 12);
    expect(shown("data-pid")).toContain("0x0101");
    expect(shown("data-track-audio")).not.toBeNull();
    expect(screen.queryByTestId("data-tracks-refused")).toBeNull();
    expect(screen.queryAllByRole("alert")).toEqual([]);
    expect(s.faults).toEqual([]);
  });

  test("ts tab never shows values of another track, even after its window", async () => {
    const s = await setup("ts", ["frames_window", "alignment"]);
    act(() => s.store.setState({ current: { video: OTHER, presIdx: 12 }, published: [{ video: OTHER, published: 25 }] }));
    expect(screen.queryAllByTestId("kv")).toEqual([]);
    await s.answer("frames_window", 12);
    expect(shown("data-pid")).toContain("0x0101");
    expect(shown("data-track-audio")).toBeNull();
    // Première image de l'ancienne piste : pas d'écart calculé avec elle.
    expect(shown("data-pts-delta")).toBe("—");
    await s.answer("alignment", 12);
    expect(shown("data-track-audio")).not.toBeNull();
  });

  test("values of another file are never kept", async () => {
    const s = await setup("seq", ["frames_window", "frame_data"]);
    act(() => s.store.setState({ sessionId: 2, session: syntheticReadySession(2) }));
    expect(screen.queryAllByTestId("kv")).toEqual([]);
    await s.answer("frames_window", 12);
    expect(shown("data-poc")).toBeNull();
  });
});
