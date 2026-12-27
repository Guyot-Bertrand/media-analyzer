import type { FramesWindow, LifecycleMessage } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO, syntheticJob, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import { SYNTHETIC_AU_OFFSETS, syntheticAuBytes, syntheticSyntaxEngine } from "../../test/fixtures/syntheticSyntax";
import { renderWithApp } from "../../test/render";
import { SyntaxView } from "./SyntaxView";

/** Hauteurs visibles simulées (jsdom ne calcule aucune mise en page). */
const HEIGHTS: Record<string, number> = { "syntax-tree-params": 2_000, "syntax-tree-au": 2_000, "hex-grid": 90 };

let restore: (() => void) | null = null;
beforeEach(() => {
  window.innerHeight = 1080;
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return HEIGHTS[this.dataset["testid"] ?? ""] ?? 0;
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

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

function renderView(engine = syntheticSyntaxEngine(), locale: RenderLocale = "fr", lifecycle: LifecycleMessage[] = []) {
  return renderWithApp(<SyntaxView />, {
    transport: engine.transport,
    locale,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx: 12 },
      published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      lifecycle,
    },
  });
}

const pane = (p: "params" | "au"): HTMLElement => screen.getByTestId(`syntax-tree-${p}`);
/** Lignes d'un volet. */
const rows = (p: "params" | "au"): HTMLElement[] => within(pane(p)).queryAllByTestId("syntax-row");
const elOf = (r: HTMLElement): string => plain(within(r).getByTestId("syntax-el").textContent);
/** Ligne d'élément `name` (la première, ou celle de rang `nth`) dans le volet `p`. */
function row(p: "params" | "au", name: string, nth = 0): HTMLElement {
  const found = rows(p).filter((r) => elOf(r) === name);
  const r = found[nth];
  if (r === undefined) throw new Error(`ligne ${name} absente de ${p} : ${rows(p).map(elOf).join(", ")}`);
  return r;
}
const cell = (r: HTMLElement, id: "val" | "len" | "off" | "int"): string => plain(within(r).getByTestId(`syntax-${id}`).textContent);

/**
 * Attend les deux arbres chargés : le jeu actif et l'AU jusqu'à sa dernière unité (`last`), le
 * contenu attendu et pas seulement une première ligne (revue finale V-I2).
 */
async function loaded(last = "SEI (6)"): Promise<void> {
  await waitFor(() => {
    expect(rows("params").length).toBeGreaterThan(0);
    expect(rows("au").map(elOf)).toContain(last);
  });
}

/** Déplie tout. */
function expandAll(): void {
  fireEvent.click(screen.getByTestId("syntax-expand"));
}

/** Octets surlignés de la vue hexadécimale. */
const selectedBytes = (): HTMLElement[] => screen.queryAllByTestId("hex-byte").filter((b) => b.dataset["selected"] === "true");

describe("syntax view", () => {
  test("both trees list the active sets and every unit of the access unit in order", async () => {
    covers("SYN.TREE.01");
    renderView();
    await loaded();
    expect(rows("params").map(elOf)).toEqual(["SPS 0"]);
    expect(rows("au").map(elOf)).toEqual(["AUD (9)", "IDR slice (5)", "non-IDR slice (1)", "SEI (6)"]);
    expect(plain(screen.getByTestId("syntax-sub-au").textContent)).toBe("Image 12 (déc. 12) · 4 unités · 64 octets");
    // En-tête d'unité : place dans l'AU, octets, octets d'émulation.
    expect(cell(row("au", "non-IDR slice (1)"), "int")).toBe("octet 20 · 7 octets · 1 octet d’émulation");
  });

  test("columns show value, length, offset and interpretation", async () => {
    covers("SYN.TREE.02");
    renderView();
    await loaded();
    expandAll();
    const p = row("params", "profile_idc");
    expect([cell(p, "val"), cell(p, "len"), cell(p, "off"), cell(p, "int")]).toEqual(["100", "8", "8", "High"]);
    // Interprétation en message du moteur (syn-level) ; indices du champ dans le nom.
    expect(cell(row("params", "level_idc"), "int")).toBe("3.1");
    expect(cell(row("params", "offset_for_ref_frame[1]"), "val")).toBe("−4");
  });

  test("a 3 bit element marks exactly its byte and bits", async () => {
    covers("SYN.VIEW.03");
    const engine = syntheticSyntaxEngine();
    renderView(engine);
    await loaded();
    expandAll();
    // Sans octet d'émulation : slice_type aux bits 9 à 11 de la tranche à l'octet 12 ⇒ octet 13.
    fireEvent.click(row("au", "slice_type", 0));
    await waitFor(() => expect(selectedBytes().map((b) => Number(b.dataset["addr"]))).toEqual([SYNTHETIC_AU_OFFSETS.slice + 1]));
    const bits = (): boolean[] => screen.getAllByTestId("hex-bit").map((b) => b.dataset["marked"] === "true");
    expect(bits()).toEqual([false, true, true, true, false, false, false, false]);
    expect(screen.getAllByTestId("hex-bit").map((b) => b.textContent).join("")).toBe("01110000");
    // Avec un octet d'émulation en position 1 de l'unité (octet 21) : porté par l'octet 22.
    fireEvent.click(row("au", "slice_type", 1));
    await waitFor(() => expect(selectedBytes().map((b) => Number(b.dataset["addr"]))).toEqual([SYNTHETIC_AU_OFFSETS.sliceEmu + 2]));
    expect(bits()).toEqual([false, true, true, true, false, false, false, false]);
    const emu = screen.getAllByTestId("hex-byte").find((b) => Number(b.dataset["addr"]) === SYNTHETIC_AU_OFFSETS.sliceEmu + 1);
    expect(emu?.dataset["emulation"]).toBe("true");
    expect(emu?.dataset["selected"]).toBe("false");
    // Octets demandés pour l'image courante, après sa syntaxe.
    expect(engine.bytesRequests).toContainEqual({ session: 1, video: SYNTHETIC_VIDEO, decode_idx: 12 });
  });

  test("clicking a byte selects the first element starting in it", async () => {
    covers("SYN.VIEW.03");
    renderView();
    await loaded();
    fireEvent.click(row("au", "IDR slice (5)"));
    await waitFor(() => expect(screen.getAllByTestId("hex-byte").length).toBe(6));
    // Octet 14 de l'AU = octet désemballé 2 de la tranche : pic_order_cnt_lsb (bit 16) y commence.
    const byte = screen.getAllByTestId("hex-byte").find((b) => Number(b.dataset["addr"]) === SYNTHETIC_AU_OFFSETS.slice + 2);
    if (byte === undefined) throw new Error("octet absent");
    fireEvent.click(byte);
    await waitFor(() => expect(row("au", "pic_order_cnt_lsb").getAttribute("aria-selected")).toBe("true"));
    // Octet 13 : premier champ qui y commence (first_mb_in_slice, avant le groupe slice_header).
    const b13 = screen.getAllByTestId("hex-byte").find((b) => Number(b.dataset["addr"]) === SYNTHETIC_AU_OFFSETS.slice + 1);
    if (b13 === undefined) throw new Error("octet absent");
    fireEvent.click(b13);
    await waitFor(() => expect(row("au", "first_mb_in_slice").getAttribute("aria-selected")).toBe("true"));
    expect(plain(screen.getByTestId("hex-summary").textContent)).toBe("first_mb_in_slice · bits 8 à 8 · octets 0x0D–0x0D surlignés");
  });

  test("decimal hex switch converts values and keeps interpretations", async () => {
    covers("SYN.VIEW.01");
    renderView();
    await loaded();
    expandAll();
    const read = (): string[][] =>
      ["profile_idc", "constraint_set0_flag", "offset_for_ref_frame[1]", "level_idc"].map((n) => {
        const r = row("params", n);
        return [cell(r, "val"), cell(r, "int"), cell(r, "len"), cell(r, "off")];
      });
    expect(read()).toEqual([
      ["100", "High", "8", "8"],
      ["1", "", "1", "16"],
      ["−4", "", "5", "35"],
      ["31", "3.1", "8", "24"],
    ]);
    fireEvent.click(screen.getByTestId("syntax-base-hex"));
    expect(read()).toEqual([
      ["0x64", "High", "8", "8"],
      ["0x1", "", "1", "16"],
      ["−0x4", "", "5", "35"],
      ["0x1F", "3.1", "8", "24"],
    ]);
    expect(screen.getByTestId("syntax-base-hex")).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByTestId("syntax-base-dec"));
    expect(cell(row("params", "profile_idc"), "val")).toBe("100");
  });

  test("search highlights pic_order_cnt_lsb and expands its parents", async () => {
    covers("SYN.VIEW.02");
    renderView();
    await loaded();
    expect(rows("au").map(elOf)).not.toContain("pic_order_cnt_lsb");
    fireEvent.change(screen.getByTestId("syntax-search"), { target: { value: "pic_order" } });
    // Deux tranches et un champ du SPS : trois correspondances, la première sélectionnée.
    await waitFor(() => expect(screen.getByTestId("syntax-search-count")).toHaveTextContent("1 / 3"));
    const poc = row("au", "pic_order_cnt_lsb");
    expect(poc.dataset["match"]).toBe("true");
    // Parents dépliés : unité et slice_header.
    expect(row("au", "IDR slice (5)").getAttribute("aria-expanded")).toBe("true");
    expect(row("au", "slice_header").getAttribute("aria-expanded")).toBe("true");
    expect(row("params", "log2_max_pic_order_cnt_lsb_minus4").getAttribute("aria-selected")).toBe("true");
    // Suivant (Entrée) : la tranche.
    fireEvent.keyDown(screen.getByTestId("syntax-search"), { key: "Enter" });
    await waitFor(() => expect(row("au", "pic_order_cnt_lsb").getAttribute("aria-selected")).toBe("true"));
    expect(screen.getByTestId("syntax-search-count")).toHaveTextContent("2 / 3");
    // Tout replier, tout déplier.
    fireEvent.click(screen.getByTestId("syntax-collapse"));
    expect(rows("au").map(elOf)).toEqual(["AUD (9)", "IDR slice (5)", "non-IDR slice (1)", "SEI (6)"]);
    expandAll();
    expect(rows("au").length).toBeGreaterThan(20);
  });

  test("omitted units capped trees and unknown offsets are shown", async () => {
    const lifecycle: LifecycleMessage[] = [
      {
        seq: 3,
        severity: "warning",
        message: {
          id: "lifecycle-param-units-unknown",
          params: [
            ["video", { type: "uint", value: SYNTHETIC_VIDEO }],
            ["carrier", { type: "uint", value: 0 }],
            ["cause", { type: "text", value: "io-truncated" }],
          ],
        },
      },
    ];
    renderView(syntheticSyntaxEngine({ omitted: 3, unknownSps: true }), "fr", lifecycle);
    await loaded();
    expect(plain(screen.getByTestId("syntax-note-omitted").textContent)).toBe(
      "3 unités suivantes non détaillées (au-delà des 8 192 premières)",
    );
    // Arbre borné : en-tête et feuille non détaillée en italique, avec son infobulle.
    expect(cell(row("au", "SEI (6)"), "int")).toBe("octet 32 · 4 octets · arbre borné");
    expandAll();
    const capped = row("au", "not_detailed_data");
    expect(capped.dataset["capped"]).toBe("true");
    expect(plain(capped.getAttribute("data-tip"))).toMatch(/^Suite de l’unité non détaillée : l’arbre a atteint sa borne de nœuds/);
    // Offset inconnu : « — », dit par la note et l'infobulle (message du journal), jamais l'octet
    // de l'AU porteuse comme place de l'unité.
    const sps = row("params", "SPS 0");
    expect(cell(sps, "int")).toBe("octet — · 7 octets · 1 octet d’émulation");
    const note = plain(screen.getByTestId("syntax-note-units-unknown").textContent);
    expect(note).toContain("Place des unités dans l’image qui porte le jeu inconnue");
    expect(note).toContain("Unités du jeu de paramètres de l'image 0 (piste 256) non situées dans son image : lecture en échec (io-truncated).");
    expect(plain(sps.getAttribute("data-tip"))).toContain("access unit à l’octet 564 du fichier");
    // Vue hexadécimale : pas d'octets inventés.
    fireEvent.click(row("params", "profile_idc"));
    expect(screen.queryAllByTestId("hex-byte")).toEqual([]);
    expect(plain(screen.getByTestId("hex-status").textContent)).toContain("offsets non montrés");
  });

  test("two faults on the same bit are both listed", async () => {
    covers("SYN.ERR.01");
    renderView();
    await loaded();
    expandAll();
    const r = row("params", "reserved_zero_2bits");
    expect(r.dataset["severity"]).toBe("error");
    const tip = plain(r.getAttribute("data-tip"));
    expect(tip).toContain("SPS : reserved_zero_2bits vaut 3 au lieu de 0 (H.264 §7.4.2.1.1).");
    expect(tip).toContain("SPS : seq_parameter_set_id 33 hors de la plage 0 à 31 (H.264 §7.4.2.1.1).");
    // Règle d'avertissement : couleur de sa gravité ; syn-trailing-bits par son message reformulé.
    const trailing = row("params", "rbsp_trailing_bits");
    expect(trailing.dataset["severity"]).toBe("warning");
    expect(plain(trailing.getAttribute("data-tip"))).toContain("(valeur lue ou octets restants : 2)");
    // Faute suivante : de l'élément en erreur au suivant.
    fireEvent.click(screen.getByTestId("syntax-next-fault"));
    await waitFor(() => expect(row("params", "reserved_zero_2bits").getAttribute("aria-selected")).toBe("true"));
    fireEvent.click(screen.getByTestId("syntax-next-fault"));
    await waitFor(() => expect(row("params", "rbsp_trailing_bits").getAttribute("aria-selected")).toBe("true"));
  });

  test("syntax element names stay untranslated in french", async () => {
    covers("I18N.TERMS.01");
    renderView();
    await loaded();
    expandAll();
    const poc = row("au", "pic_order_cnt_lsb");
    const name = within(poc).getByTestId("syntax-el");
    expect(name.textContent).toBe("pic_order_cnt_lsb");
    expect(name.getAttribute("translate")).toBe("no");
    expect(plain(poc.getAttribute("data-tip"))).toMatch(/^Bits de poids faible du compteur d’ordre de présentation/);
    // Noms de nal_unit_type du moteur tels quels (« IDR slice »), jamais traduits.
    expect(rows("au").map(elOf)).toContain("IDR slice (5)");
    expect(cell(row("au", "nal_unit_type", 1), "int")).toBe("IDR slice");
  });

  test("keyboard moves the active row with one tab stop and describes it", async () => {
    renderView();
    await loaded();
    const tree = pane("au");
    expect(tree).toHaveAttribute("tabindex", "0");
    expect(within(tree).getAllByTestId("syntax-row").every((r) => !r.hasAttribute("tabindex"))).toBe(true);
    act(() => tree.focus());
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    await waitFor(() => expect(row("au", "IDR slice (5)").getAttribute("aria-selected")).toBe("true"));
    expect(tree.getAttribute("aria-activedescendant")).toBe(row("au", "IDR slice (5)").id);
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(row("au", "IDR slice (5)").getAttribute("aria-expanded")).toBe("true");
    const desc = screen.getByTestId("syntax-active-desc-au");
    expect(desc).toBeVisible();
    expect(plain(desc.textContent)).toMatch(/^IDR slice \(5\) · 48 · octet 12 · 6 octets/);
  });

  test("syntax check starts on demand and shows its job", async () => {
    const engine = syntheticSyntaxEngine();
    const calls: unknown[] = [];
    engine.transport.on("start_analysis", (r) => {
      calls.push(r);
      return { session: r.session, value: { jobs: [7] } };
    });
    const { store } = renderView(engine);
    await loaded();
    fireEvent.click(screen.getByTestId("syntax-check-run"));
    await waitFor(() => expect(calls).toEqual([{ session: 1, kinds: ["syntax"] }]));
    act(() => store.setState({ jobs: { 7: { ...syntheticJob(7, "running"), kind: "syntax_check", progress: 0.42 } } }));
    expect(plain(screen.getByTestId("syntax-check").textContent)).toContain("Contrôle de syntaxe : 42 %");
    expect(screen.queryByTestId("syntax-check-run")).toBeNull();
  });

  test("a failed syntax read is shown in the view with retry", async () => {
    const engine = syntheticSyntaxEngine({ frameError: { type: "unsupported", reason: "no_syntax" } });
    renderView(engine);
    expect(await screen.findByText("Syntaxe non disponible pour ce format de fichier.")).toBeInTheDocument();
    expect(within(screen.getByTestId("syntax-raw")).getByRole("button", { name: "Réessayer" })).toBeInTheDocument();
  });

  test("an evicted access unit is read again on retry with its syntax", async () => {
    covers("SYN.VIEW.03");
    // 1re lecture : AU plus gardée par le moteur ; la suivante (après `syntax_frame`) réussit.
    const engine = syntheticSyntaxEngine({
      bytes: (k) => (k === 0 ? { type: "not_ready", reason: "au_not_loaded" } : syntheticAuBytes()),
    });
    renderView(engine);
    await loaded();
    fireEvent.click(row("au", "IDR slice (5)"));
    const status = await screen.findByTestId("hex-status");
    await waitFor(() => expect(plain(status.textContent)).toContain("Octets de l’image pas encore chargés"));
    expect(screen.queryAllByTestId("hex-byte")).toHaveLength(0);
    const frames = engine.frameRequests.length;
    fireEvent.click(screen.getByTestId("hex-retry"));
    await waitFor(() => expect(screen.getAllByTestId("hex-byte").length).toBe(6));
    // « Réessayer » a relu la syntaxe de l'image avant ses octets.
    expect(engine.frameRequests.length).toBeGreaterThan(frames);
    expect(engine.bytesRequests).toHaveLength(2);
  });

  test("bytes shorter than the unit are shown and the shortfall is said", async () => {
    covers("SYN.VIEW.03");
    // AU tronquée au milieu de la 1re tranche (octet 12, 6 octets) : 3 octets reçus sur 6.
    const engine = syntheticSyntaxEngine({ bytes: () => syntheticAuBytes().slice(0, SYNTHETIC_AU_OFFSETS.slice + 3) });
    renderView(engine);
    await loaded();
    fireEvent.click(row("au", "IDR slice (5)"));
    await waitFor(() => expect(screen.getAllByTestId("hex-byte").length).toBe(3));
    expect(plain(screen.getByTestId("hex-short").textContent)).toBe(
      "Octets reçus plus courts que l’unité : 3 octets montrés sur 6, 3 octets manquent.",
    );
  });

  test("the unit header led aggregates information faults too", async () => {
    covers("SYN.ERR.01");
    renderView(syntheticSyntaxEngine({ audInfo: true }));
    await loaded();
    const led = (r: HTMLElement): string | null => r.querySelector(".led")?.getAttribute("data-state") ?? null;
    // AUD : une information seule ; SPS : erreur et avertissement, l'erreur l'emporte ; tranche : rien.
    expect(led(row("au", "AUD (9)"))).toBe("info");
    expect(led(row("params", "SPS 0"))).toBe("err");
    expect(led(row("au", "IDR slice (5)"))).toBeNull();
  });

  test("stepping keeps the previous trees until the next frame is read and restarts the match counter", async () => {
    covers("SYN.VIEW.02");
    const engine = syntheticSyntaxEngine();
    const { store } = renderView(engine);
    await loaded();
    fireEvent.change(screen.getByTestId("syntax-search"), { target: { value: "pic_order" } });
    fireEvent.keyDown(screen.getByTestId("syntax-search"), { key: "Enter" });
    fireEvent.keyDown(screen.getByTestId("syntax-search"), { key: "Enter" });
    await waitFor(() => expect(screen.getByTestId("syntax-search-count")).toHaveTextContent("3 / 3"));
    // Image suivante : la fenêtre d'images ne la contient pas encore (réponse retenue).
    let release: (() => void) | null = null;
    engine.transport.on(
      "frames_window",
      (r) =>
        new Promise((resolve) => {
          const value: FramesWindow = { video: r.video, mode: r.mode, published: 25, items: [syntheticFrameItem(r.pres_idx)] };
          release = () => resolve({ type: "ready", session: r.session, value });
        }),
    );
    act(() => store.setState({ current: { video: SYNTHETIC_VIDEO, presIdx: 13 } }));
    // Pas d'à-coup : les arbres de l'image 12 restent, marqués en cours.
    expect(rows("au").map(elOf)).toContain("IDR slice (5)");
    expect(pane("au")).toHaveAttribute("aria-busy", "true");
    expect(plain(screen.getByTestId("syntax-sub-au").textContent)).toContain("Image 12");
    await waitFor(() => expect(release).not.toBeNull());
    act(() => release?.());
    await waitFor(() => expect(plain(screen.getByTestId("syntax-sub-au").textContent)).toContain("Image 13"));
    expect(pane("au")).not.toHaveAttribute("aria-busy");
    // Autre image : le compteur et la sélection repartent de la première correspondance.
    expect(screen.getByTestId("syntax-search-count")).toHaveTextContent("1 / 3");
    expect(row("params", "log2_max_pic_order_cnt_lsb_minus4").getAttribute("aria-selected")).toBe("true");
    expect(row("au", "pic_order_cnt_lsb", 1).getAttribute("aria-selected")).toBe("false");
  });

  test("the base switch is one tab stop moved by arrows", async () => {
    covers("SYN.VIEW.01");
    renderView();
    await loaded();
    const dec = screen.getByTestId("syntax-base-dec");
    const hexB = screen.getByTestId("syntax-base-hex");
    expect([dec.tabIndex, hexB.tabIndex]).toEqual([0, -1]);
    dec.focus();
    fireEvent.keyDown(dec, { key: "ArrowRight" });
    expect(hexB).toHaveAttribute("aria-checked", "true");
    expect([dec.tabIndex, hexB.tabIndex]).toEqual([-1, 0]);
    expect(document.activeElement).toBe(hexB);
    fireEvent.keyDown(hexB, { key: "ArrowLeft" });
    expect(dec).toHaveAttribute("aria-checked", "true");
    expect(document.activeElement).toBe(dec);
  });

  test("a frame missing from the window is said not indexed and read again when the index grows", async () => {
    const engine = syntheticSyntaxEngine();
    const { store } = renderView(engine);
    await loaded();
    // Fenêtre lue sans l'image 30 (pas encore publiée, ou détail de son AU pas encore en base).
    let indexed = false;
    let windowReads = 0;
    engine.transport.on("frames_window", (r) => {
      windowReads++;
      const items = indexed ? [syntheticFrameItem(r.pres_idx)] : [];
      return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: 25, items } };
    });
    act(() => store.setState({ current: { video: SYNTHETIC_VIDEO, presIdx: 30 } }));
    expect(await screen.findByText("Image 30 pas encore indexée")).toBeInTheDocument();
    // Les arbres de l'image 12 ne sont plus montrés comme ceux de l'image courante.
    expect(screen.queryByTestId("syntax-tree-au")).toBeNull();
    expect(screen.queryByTestId("hex-view")).toBeNull();
    // L'index avance : la fenêtre est relue, l'image 30 se lit.
    const reads = windowReads;
    indexed = true;
    act(() => store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: 31 }] }));
    await waitFor(() => expect(plain(screen.getByTestId("syntax-sub-au").textContent)).toContain("Image 30"));
    expect(windowReads).toBeGreaterThan(reads);
    expect(screen.queryByText("Image 30 pas encore indexée")).toBeNull();
  });

  test("the head frame of a track not yet published waits for the index", async () => {
    const engine = syntheticSyntaxEngine();
    let indexed = false;
    engine.transport.on("frames_window", (r) => {
      const items = indexed ? [syntheticFrameItem(r.pres_idx)] : [];
      return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: 0, items } };
    });
    const { store } = renderWithApp(<SyntaxView />, {
      transport: engine.transport,
      locale: "fr",
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
        published: [{ video: SYNTHETIC_VIDEO, published: 0 }],
        lifecycle: [],
      },
    });
    expect(await screen.findByText("Image 0 pas encore indexée")).toBeInTheDocument();
    indexed = true;
    act(() => store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: 1 }] }));
    await waitFor(() => expect(plain(screen.getByTestId("syntax-sub-au").textContent)).toContain("Image 0"));
  });

  test("a failed read of the next frame hides the previous trees behind the error", async () => {
    const engine = syntheticSyntaxEngine();
    const { store } = renderView(engine);
    await loaded();
    fireEvent.click(row("au", "IDR slice (5)"));
    await waitFor(() => expect(screen.getAllByTestId("hex-byte").length).toBe(6));
    engine.transport.on("syntax_frame", () => ({ type: "unsupported", reason: "no_syntax" }));
    act(() => store.setState({ current: { video: SYNTHETIC_VIDEO, presIdx: 13 } }));
    expect(await screen.findByText("Syntaxe non disponible pour ce format de fichier.")).toBeInTheDocument();
    expect(within(screen.getByTestId("syntax-raw")).getByRole("button", { name: "Réessayer" })).toBeInTheDocument();
    // Ni arbres de l'image 12 ni vue hexadécimale en chargement.
    expect(screen.queryByTestId("syntax-tree-au")).toBeNull();
    expect(screen.queryByTestId("hex-view")).toBeNull();
  });

  test("a frame the failed indexing never reached is said so instead of waiting forever", async () => {
    const engine = syntheticSyntaxEngine();
    engine.transport.on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 25, items: [] },
    }));
    const { store } = renderView(engine);
    act(() => store.setState({ current: { video: SYNTHETIC_VIDEO, presIdx: 30 } }));
    expect(await screen.findByText("Image 30 pas encore indexée")).toBeInTheDocument();
    act(() =>
      store.setState({
        index: { bytes_done: 900_000, bytes_total: 1_880_000, complete: false, cancelled: false },
        jobs: { 3: { ...syntheticJob(3, "failed"), kind: "index" } },
      }),
    );
    expect(await screen.findByText("Image 30 non indexée")).toBeInTheDocument();
  });
});
