// Arbre des boîtes (BoxTree.dc.html, UI.BOX.01) : filles lues à l'ouverture d'un nœud, détail en
// modes Champs / Table / Octets, tables paginées par 200, octets par 4 Kio, états en mots (Q3 · A),
// LED d'un champ fautif, clavier (← → replient et déplient, Page préc. / suiv., Entrée → image).
import type { BoxBytesRequest, BoxDetailRequest, BoxesRequest, MsgRef } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { moofChildren, page, segmentTop, syntheticBox as box, syntheticDetail as detail, trafChildren, trunDetail } from "../../test/fixtures/syntheticBoxes";
import { syntheticFrameData } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { BoxTree } from "./BoxTree";

/** Hauteur visible simulée des listes (jsdom ne calcule aucune mise en page) : 10 lignes. */
const VIEWPORT = 220;

let restore: (() => void) | null = null;
beforeEach(() => {
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      const id = this.dataset["testid"] ?? "";
      return id.endsWith("-scroller") || id === "hex-grid" ? VIEWPORT : 0;
    },
  });
  restore = () => {
    if (saved === undefined) Reflect.deleteProperty(proto, "clientHeight");
    else Object.defineProperty(proto, "clientHeight", saved);
  };
});
afterEach(() => {
  restore?.();
  restore = null;
});

const READY = {
  sessionId: 1,
  session: syntheticReadySession(1),
  current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
  selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
};
const SEG3 = { type: "segment", index: 3 } as const;
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const rows = (): HTMLElement[] => screen.queryAllByTestId("box-row");
const kinds = (): string[] => rows().map((r) => r.dataset["kind"] ?? "");
const row = (kind: string): HTMLElement => {
  const r = rows().find((x) => x.dataset["kind"] === kind);
  if (r === undefined) throw new Error(`${kind} absente : ${kinds().join(", ")}`);
  return r;
};
const calls = <T,>(t: FakeTransport, m: string): T[] => t.calls.filter((c) => c.method === m).map((c) => c.request as T);

/** Moteur d'un segment CMAF : premier niveau, filles de `moof` et de `traf`, détails donnés. */
function segmentEngine(details: Record<string, (r: BoxDetailRequest) => ReturnType<typeof detail>> = {}): FakeTransport {
  return new FakeTransport()
    .on("boxes", (r) => {
      const key = r.path.join("/");
      const p = key === "" ? segmentTop() : key === "2" ? moofChildren() : key === "2/1" ? trafChildren() : page([]);
      return { type: "ready", session: r.session, value: p };
    })
    .on("box_detail", (r) => {
      const key = r.path.join("/");
      const make = details[key];
      return { type: "ready", session: r.session, value: make === undefined ? detail("styp", 0, 24) : make(r) };
    });
}

function renderSegment(transport: FakeTransport) {
  return renderWithApp(<BoxTree session={1} scope={SEG3} rootLabel="seg_0003.m4s" initial={segmentTop()} toolbar={false} compact />, {
    transport,
    state: READY,
  });
}

describe("box tree", () => {
  test("the first level shows type, offset and size, a node's children are read by its path on opening", async () => {
    covers("UI.BOX.01");
    const transport = segmentEngine();
    renderSegment(transport);
    expect(kinds()).toEqual(["styp", "emsg", "moof", "mdat"]);
    // Premier niveau donné par le détail du segment : aucune lecture.
    expect(calls(transport, "boxes")).toEqual([]);
    expect(within(row("moof")).getByTestId("box-offset")).toHaveTextContent("0x000060");
    expect(plain(within(row("mdat")).getByTestId("box-size").textContent)).toBe("1 466 880");
    expect(row("moof")).toHaveAttribute("aria-expanded", "false");
    expect(row("styp")).not.toHaveAttribute("aria-expanded");
    fireEvent.click(within(row("moof")).getByTestId("box-caret"));
    await waitFor(() => expect(kinds()).toEqual(["styp", "emsg", "moof", "mfhd", "traf", "mdat"]));
    expect(calls<BoxesRequest>(transport, "boxes").at(-1)).toMatchObject({ session: 1, scope: SEG3, path: [2] });
    fireEvent.click(within(row("traf")).getByTestId("box-caret"));
    await waitFor(() => expect(kinds()).toEqual(["styp", "emsg", "moof", "mfhd", "traf", "tfhd", "tfdt", "trun", "mdat"]));
    expect(calls<BoxesRequest>(transport, "boxes").at(-1)).toMatchObject({ scope: SEG3, path: [2, 1] });
    // Note du registre, cadenas d'une boîte chiffrée, losange d'un événement, LED agrégée.
    expect(within(row("traf")).getByText("piste 1")).toBeInTheDocument();
    expect(within(row("traf")).getByRole("img", { name: "Chiffré (pas une erreur)" })).toBeInTheDocument();
    expect(within(row("emsg")).getByRole("img", { name: "Événement" })).toBeInTheDocument();
    expect(within(row("moof")).getByRole("img", { name: "Erreur" })).toBeInTheDocument();
    // Repli : les filles disparaissent, sans nouvelle lecture à la réouverture.
    const before = calls(transport, "boxes").length;
    fireEvent.click(within(row("moof")).getByTestId("box-caret"));
    expect(kinds()).toEqual(["styp", "emsg", "moof", "mdat"]);
    fireEvent.click(within(row("moof")).getByTestId("box-caret"));
    expect(kinds()).toContain("tfdt");
    expect(calls(transport, "boxes").length).toBe(before);
  });

  test("arrow keys move, unfold and fold the tree, and the breadcrumb names the path", async () => {
    covers("UI.BOX.01");
    const transport = segmentEngine();
    renderSegment(transport);
    const tree = screen.getByRole("tree", { name: "Boîtes" });
    tree.focus();
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    expect(row("moof")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    await waitFor(() => expect(kinds()).toContain("traf"));
    // → sur un nœud ouvert : sa 1re fille ; ← sur une fille : son parent ; ← sur un nœud ouvert : repli.
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(row("mfhd")).toHaveAttribute("aria-selected", "true");
    const crumb = screen.getByRole("navigation", { name: "Chemin de la boîte sélectionnée" });
    expect(plain(crumb.textContent)).toContain("seg_0003.m4s›moof›mfhd");
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(row("moof")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(kinds()).toEqual(["styp", "emsg", "moof", "mdat"]);
  });

  test("the trun detail lists its samples by pages of 200 and reads the next page", async () => {
    covers("UI.BOX.01");
    const transport = segmentEngine({ "2/1/2": (r) => trunDetail(r.from, r.count) });
    renderSegment(transport);
    fireEvent.click(within(row("moof")).getByTestId("box-caret"));
    await waitFor(() => expect(kinds()).toContain("traf"));
    fireEvent.click(within(row("traf")).getByTestId("box-caret"));
    await waitFor(() => expect(kinds()).toContain("trun"));
    fireEvent.click(row("trun"));
    // Une table de plus d'une entrée s'ouvre en mode Table.
    const table = await screen.findByRole("table", { name: "trun" });
    expect(screen.getByRole("tab", { name: /Table/ })).toHaveAttribute("aria-selected", "true");
    expect(calls<BoxDetailRequest>(transport, "box_detail").at(-1)).toMatchObject({ scope: SEG3, path: [2, 1, 2], from: 0, count: 200 });
    expect(plain(screen.getByTestId("box-table-range").textContent)).toBe("entrées 1 – 200 sur 450");
    // Fenêtre virtualisée : jamais 200 lignes dans le DOM.
    const shown = within(table).getAllByTestId("box-entry");
    expect(shown.length).toBeLessThan(30);
    expect(shown[0]).toHaveTextContent("30 000");
    fireEvent.click(screen.getByRole("button", { name: "Page suivante" }));
    await waitFor(() => expect(plain(screen.getByTestId("box-table-range").textContent)).toBe("entrées 201 – 400 sur 450"));
    expect(calls<BoxDetailRequest>(transport, "box_detail").at(-1)).toMatchObject({ from: 200, count: 200 });
    expect(within(screen.getByRole("table", { name: "trun" })).getAllByTestId("box-entry")[0]).toHaveTextContent("201");
    // Page suiv. au clavier sur la table : dernière page ; « Aller à l'entrée » 7 : page 1, ligne active.
    fireEvent.keyDown(screen.getByTestId("box-table-scroller"), { key: "PageDown" });
    await waitFor(() => expect(plain(screen.getByTestId("box-table-range").textContent)).toBe("entrées 401 – 450 sur 450"));
    const jump = screen.getByRole("textbox", { name: "Aller à l’entrée" });
    fireEvent.change(jump, { target: { value: "7" } });
    fireEvent.keyDown(jump, { key: "Enter" });
    await waitFor(() => expect(plain(screen.getByTestId("box-table-range").textContent)).toBe("entrées 1 – 200 sur 450"));
    expect(screen.getAllByTestId("box-entry").find((r) => r.getAttribute("aria-selected") === "true")).toHaveTextContent(/^7/);
  });

  test("a faulty field has its led and its interpretation", async () => {
    covers("UI.BOX.01");
    const transport = segmentEngine({
      "2/1/1": () =>
        detail("tfdt", 156, 20, {
          version: 1,
          fields: [
            {
              name: "base_media_decode_time",
              value: { type: "uint", value: 37_350_000 },
              note: { id: "box-field-tfdt-expected", params: [["expected", { type: "uint", value: 37_346_400 }], ["delta", { type: "int", value: 3_600 }]] },
              led: "error",
            },
          ],
          message: 12,
        }),
    });
    renderSegment(transport);
    fireEvent.click(within(row("moof")).getByTestId("box-caret"));
    await waitFor(() => expect(kinds()).toContain("traf"));
    fireEvent.click(within(row("traf")).getByTestId("box-caret"));
    await waitFor(() => expect(kinds()).toContain("tfdt"));
    fireEvent.click(row("tfdt"));
    const field = await screen.findByTestId("box-field");
    expect(field).toHaveAttribute("data-led", "error");
    expect(within(field).getByRole("img", { name: "Erreur" })).toBeInTheDocument();
    expect(plain(field.textContent)).toContain("base_media_decode_time");
    expect(plain(field.textContent)).toContain("37 350 000");
    expect(plain(field.textContent)).toContain("attendu 37 346 400 (écart 3 600)");
    // Le libellé FR/EN du champ en infobulle (le moteur ne rend que la clé).
    expect(screen.getByRole("tab", { name: /Champs/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("button", { name: /Voir le message/ })).toBeInTheDocument();
    const meta = screen.getByTestId("box-meta");
    expect(plain(meta.textContent)).toContain("Offset 0x00009C");
    expect(plain(meta.textContent)).toContain("version 1");
  });

  test("a recognized box shows its name, standard and the « octets » chip, its bytes by 4 KiB pages; an unknown one says « inconnue »", async () => {
    covers("UI.BOX.01");
    const top = page([
      box("free", [0], 0, 10_008, { known: "recognized" }),
      box("zzzz", [1], 10_008, 40, { known: "unknown", name: null, state: "opaque" }),
      box("\\x00\\x00\\x00\\x00", [2], 10_048, 4, { known: "unknown", name: null, state: "invalid" }),
    ]);
    const transport = new FakeTransport()
      .on("boxes", (r) => ({ type: "ready", session: r.session, value: top }))
      .on("box_detail", (r) => ({
        type: "ready",
        session: r.session,
        value:
          r.path[0] === 0
            ? detail("free", 0, 10_008, { known: "recognized", spec: "ISO/IEC 14496-12 § 8.1.2", version: null, flags: null })
            : detail("zzzz", 10_008, 40, { known: "unknown", name: null, spec: null, version: null, flags: null, state: "opaque" }),
      }))
      .on("box_bytes", (r) => {
        const len = Math.min(r.len, 10_008 - r.from);
        const hex = Array.from({ length: len }, (_, i) => (r.from + i === 4 ? "66" : "00")).join("");
        return { type: "ready", session: r.session, value: { from: r.from, total: 10_008, hex } };
      });
    renderWithApp(<BoxTree session={1} scope={{ type: "file" }} rootLabel="film.mp4" />, { transport, state: READY });
    await waitFor(() => expect(kinds()).toEqual(["free", "zzzz", "\\x00\\x00\\x00\\x00"]));
    expect(within(row("free")).getByTestId("box-state")).toHaveTextContent("octets");
    expect(within(row("zzzz")).getByTestId("box-state")).toHaveTextContent("inconnue");
    expect(within(row("\\x00\\x00\\x00\\x00")).getByTestId("box-state")).toHaveTextContent("invalide");
    fireEvent.click(row("free"));
    const head = await screen.findByTestId("box-detail-head");
    await waitFor(() => expect(head).toHaveTextContent("Free Space Box"));
    expect(head).toHaveTextContent("ISO/IEC 14496-12 § 8.1.2");
    expect(head).toHaveTextContent("Reconnue, non décodée");
    // Reconnue non décodée : mode Octets d'office, Champs inactif ; page 1 sur 3 de 4 Kio.
    expect(screen.getByRole("tab", { name: /Octets/ })).toHaveAttribute("aria-selected", "true");
    await waitFor(() => expect(plain(screen.getByTestId("box-bytes-page").textContent)).toContain("Page 1 sur 3"));
    expect(calls<BoxBytesRequest>(transport, "box_bytes").at(-1)).toMatchObject({ scope: { type: "file" }, path: [0], from: 0, len: 4096 });
    expect(screen.getByTestId("hex-view")).toBeInTheDocument();
    // En-tête surligné (8 octets) sur la 1re page.
    await waitFor(() => expect(screen.getAllByTestId("hex-byte").filter((b) => b.dataset["selected"] === "true")).toHaveLength(8));
    fireEvent.click(screen.getByRole("button", { name: "Octets suivants" }));
    await waitFor(() => expect(calls<BoxBytesRequest>(transport, "box_bytes").at(-1)).toMatchObject({ from: 4096, len: 4096 }));
    await waitFor(() => expect(plain(screen.getByTestId("box-bytes-page").textContent)).toContain("Page 2 sur 3"));
    expect(screen.getAllByTestId("hex-byte").filter((b) => b.dataset["selected"] === "true")).toHaveLength(0);
    fireEvent.click(row("zzzz"));
    await waitFor(() => expect(screen.getByTestId("box-detail-head")).toHaveTextContent("Inconnue"));
    expect(screen.getByTestId("box-detail-head")).toHaveTextContent("non enregistrée");
    expect(screen.getByRole("tab", { name: /Champs/ })).toHaveAttribute("aria-disabled", "true");
  });

  test("a cut box and an invalid entry count are visible warnings, not fields", async () => {
    covers("UI.BOX.01");
    const transport = segmentEngine({
      "1": () =>
        detail("emsg", 24, 72, {
          fields: [
            { name: "id", value: { type: "uint", value: 1 }, note: null, led: null },
            { name: "cut", value: { type: "uint", value: 1 }, note: { id: "box-note-cut", params: [] }, led: "warning" },
          ],
        }),
      "0": () =>
        detail("styp", 0, 24, {
          fields: [{ name: "invalid_count", value: { type: "uint", value: 1 }, note: { id: "box-note-invalid-count", params: [] }, led: "error" }],
        }),
    });
    renderSegment(transport);
    fireEvent.click(row("emsg"));
    const warn = await screen.findByTestId("box-warning");
    expect(warn).toHaveAttribute("data-led", "warning");
    expect(warn).toHaveTextContent("Lecture de la boîte coupée");
    expect(screen.getAllByTestId("box-field").map((f) => f.dataset["name"])).toEqual(["id"]);
    fireEvent.click(row("styp"));
    await waitFor(() => expect(screen.getByTestId("box-warning")).toHaveAttribute("data-led", "error"));
    expect(screen.getByTestId("box-warning")).toHaveTextContent("Nombre d'entrées");
    expect(screen.queryAllByTestId("box-field")).toEqual([]);
  });

  test("a stsz row goes to its picture, by click or Enter on the active row", async () => {
    covers("UI.BOX.01");
    const trak: MsgRef = { id: "box-note-track", params: [["id", { type: "uint", value: 1 }]] };
    const levels: Record<string, ReturnType<typeof page>> = {
      "": page([box("ftyp", [0], 0, 32), box("moov", [1], 32, 5_000)]),
      "1": page([box("trak", [1, 0], 40, 4_000, { note: trak })]),
      "1/0": page([box("mdia", [1, 0, 0], 48, 3_000)]),
      "1/0/0": page([box("minf", [1, 0, 0, 0], 56, 2_000)]),
      "1/0/0/0": page([box("stbl", [1, 0, 0, 0, 0], 64, 1_000)]),
      "1/0/0/0/0": page([box("stsz", [1, 0, 0, 0, 0, 0], 72, 800)]),
    };
    const transport = new FakeTransport()
      .on("boxes", (r) => ({ type: "ready", session: r.session, value: levels[r.path.join("/")] ?? page([]) }))
      .on("box_detail", (r) => ({
        type: "ready",
        session: r.session,
        value: detail("stsz", 72, 800, {
          entries: {
            total: 750,
            from: r.from,
            columns: ["entry_size"],
            rows: Array.from({ length: Math.min(r.count, 750 - r.from) }, (_, k) => [{ type: "uint", value: 1000 + r.from + k }]),
          },
        }),
      }))
      .on("frame_data", (r) => ({ type: "ready", session: r.session, value: syntheticFrameData(r.decode_idx, r.video) }));
    const { store } = renderWithApp(
      <BoxTree session={1} scope={{ type: "file" }} rootLabel="film.mp4" trackVideo={(id) => (id === 1 ? SYNTHETIC_VIDEO : null)} />,
      { transport, state: READY },
    );
    await waitFor(() => expect(kinds()).toEqual(["ftyp", "moov"]));
    for (const k of ["moov", "trak", "mdia", "minf", "stbl"]) {
      fireEvent.click(within(row(k)).getByTestId("box-caret"));
      await waitFor(() => expect(rows().length).toBeGreaterThan(kinds().indexOf(k) + 1));
    }
    fireEvent.click(row("stsz"));
    const table = await screen.findByRole("table", { name: "stsz" });
    const link = within(table).getAllByRole("button", { name: /Aller à cette image/ })[3];
    expect(link).toHaveTextContent("3");
    fireEvent.click(link as HTMLElement);
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(syntheticFrameData(3, SYNTHETIC_VIDEO).entry.pres_idx));
    expect(calls(transport, "frame_data").at(-1)).toMatchObject({ video: SYNTHETIC_VIDEO, decode_idx: 3 });
    const scroller = screen.getByTestId("box-table-scroller");
    fireEvent.keyDown(scroller, { key: "ArrowDown" });
    fireEvent.keyDown(scroller, { key: "ArrowDown" });
    fireEvent.keyDown(scroller, { key: "Enter" });
    await waitFor(() => expect(calls(transport, "frame_data").at(-1)).toMatchObject({ decode_idx: 1 }));
  });
});
