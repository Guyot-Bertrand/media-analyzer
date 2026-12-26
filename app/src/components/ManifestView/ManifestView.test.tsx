// Vue Manifeste (UI.MANIFEST.01, HLS.RECON.07) : lignes d'origine numérotées, lignes reconstituées
// sans numéro et marquées « R », texte d'origine exact une fois les reconstituées masquées,
// identifiants d'URL montrés tels quels (diagnostic), liste virtualisée d'une longue playlist, choix de la playlist, saut à
// une ligne demandée, marge des messages vers le rapport, blocs repliables.
import type { ManifestRef, ManifestText } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { manifestLine, reconstructedLine, syntheticManifestText } from "../../test/fixtures/syntheticOtt";
import { ottVariant, syntheticOttTree } from "../../test/fixtures/syntheticTree";
import { renderWithApp } from "../../test/render";
import { ManifestView } from "./ManifestView";
import { originalText, playlistKey, TOKENS_MAX_LEN, tokensOf } from "./manifest";

/** Hauteur visible simulée de la liste (jsdom ne calcule aucune mise en page) : 40 lignes. */
const VIEWPORT = 880;

let restore: (() => void) | null = null;
beforeEach(() => {
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return (this.dataset["testid"] ?? "").endsWith("-scroller") ? VIEWPORT : 0;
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
  vi.unstubAllGlobals();
});

const READY = { connection: "up" as const, sessionId: 1, session: syntheticReadySession(1) };

/** Manifeste de l'arbre : variante 1 analysée (1080p), variante 2 (720p), un rendu audio. */
const tree = (): ReturnType<typeof syntheticOttTree>["root"] =>
  syntheticOttTree([ottVariant(1, { analyzed: true, reconstructed: 3 }), ottVariant(2, { resolution: [1280, 720] })]).root;

const MASTER: ManifestText = {
  uri: "https://cdn.example/live/master.m3u8",
  lines: [
    manifestLine(1, "#EXTM3U"),
    manifestLine(2, '#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,CODECS="avc1.640028"'),
    manifestLine(3, "1080p/index.m3u8"),
  ],
};

/** Moteur : texte de chaque playlist (`texts`, par clé), sinon refus `invalid_request`. */
function engine(texts: Record<string, ManifestText> = { master: MASTER, "variant:1": syntheticManifestText() }) {
  return new FakeTransport().on("manifest_text", (r) => {
    const text = texts[playlistKey(r.playlist)];
    if (text === undefined) return { type: "invalid_request", field: "playlist" } as never;
    return { type: "ready", session: r.session, value: text };
  });
}

const lines = (): HTMLElement[] => screen.queryAllByTestId("mf-line");
const shownText = (): string =>
  lines()
    .map((l) => within(l).getByTestId("mf-text").textContent)
    .join("\n");
const activeRow = (): HTMLElement | null =>
  document.getElementById(screen.getByTestId("mf-text-area").getAttribute("aria-activedescendant") ?? "");

describe("manifest view", () => {
  test("original lines carry their file number; reconstructed lines have none and the R mark", async () => {
    covers("UI.MANIFEST.01", "HLS.RECON.07");
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    // Playlist par défaut : la variante analysée.
    await waitFor(() => expect(lines()).toHaveLength(14));
    expect(screen.getByTestId("manifest-view")).toHaveAttribute("data-playlist", "variant:1");
    const original = lines().filter((l) => l.dataset["origin"] === "original");
    expect(original.map((l) => within(l).getByTestId("mf-no").textContent)).toEqual(["1", "2", "3", "4", "5", "6", "7", "8"]);
    const recon = lines().filter((l) => l.dataset["origin"] === "reconstructed");
    expect(recon).toHaveLength(6);
    for (const l of recon) {
      const no = within(l).getByTestId("mf-no");
      expect(no.textContent).toBe("");
      expect(no).toHaveAttribute("aria-hidden", "true");
      expect(l).toHaveClass("mf-recon");
      expect(within(l).getByTestId("mf-recon-mark")).toHaveAccessibleName("reconstitué");
      expect(within(l).getByTestId("mf-recon-mark")).toHaveTextContent("R");
    }
    // Aucune ligne d'origine n'est marquée.
    for (const l of original) expect(within(l).queryByTestId("mf-recon-mark")).toBeNull();
    // Blocs repliables, avec leur nombre de segments (pluriel de Fluent).
    expect(screen.getAllByTestId("mf-block").map((b) => b.querySelector(".mf-block-label")?.textContent)).toEqual(["2 segments reconstitués", "1 segment reconstitué"]);
    // Case cochée par défaut ; texte non modifiable.
    expect(screen.getByTestId("mf-show-recon")).toBeChecked();
    const area = screen.getByTestId("mf-text-area");
    expect(area).toHaveAttribute("aria-readonly", "true");
    expect(area.querySelector("textarea, input, [contenteditable]")).toBeNull();
    expect(screen.getByTestId("mf-lines")).toHaveTextContent("8 lignes");
    // Balises colorées, ligne intacte.
    expect(within(original[1] as HTMLElement).getByText("#EXT-X-VERSION")).toHaveClass("mf-tok-tag");
    // Marge : messages de la ligne 5.
    const five = original[4] as HTMLElement;
    expect(within(five).getByTestId("mf-count")).toHaveTextContent("2");
    expect(within(five).getByTestId("mf-count").getAttribute("data-tip")).toContain("Ligne 5\u00a0: 1 erreur, 1 avertissement, aucune information");
  });

  test("the copy tooltip says what the copy is", async () => {
    covers("UI.MANIFEST.01");
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(0));
    const tip = screen.getByTestId("mf-copy").getAttribute("data-tip") ?? "";
    expect(tip).toContain("sans les lignes reconstituées");
    expect(tip).toContain("identifiants des URL compris");
    expect(tip).toContain("fins de ligne normalisées (LF)");
  });

  test("hiding the reconstructed lines leaves exactly the original text, which is also what Copy copies", async () => {
    covers("UI.MANIFEST.01", "HLS.RECON.07");
    const writeText = vi.fn<(text: string) => Promise<void>>(() => Promise.resolve());
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    const text = syntheticManifestText();
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    await waitFor(() => expect(lines()).toHaveLength(14));
    fireEvent.click(screen.getByTestId("mf-show-recon"));
    expect(screen.getByTestId("mf-show-recon")).not.toBeChecked();
    expect(screen.queryAllByTestId("mf-block")).toEqual([]);
    const expected = ["#EXTM3U", "#EXT-X-VERSION:6", "#EXT-X-TARGETDURATION:6", "#EXT-X-MEDIA-SEQUENCE:412", "#EXTINF:6.600,", "seg_0412.ts", "#EXTINF:6.000,", "seg_0413.ts"].join("\n");
    expect(shownText()).toBe(expected);
    expect(originalText(text.lines)).toBe(expected);
    fireEvent.click(screen.getByTestId("mf-copy"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(expected));
    expect(await screen.findByText("Texte copié")).toBeInTheDocument();
    // Recochée : les lignes reconstituées reviennent à leur place.
    fireEvent.click(screen.getByTestId("mf-show-recon"));
    expect(lines()).toHaveLength(14);
  });

  // Décision du porteur (2026-12-22, M8b Tâche 0b) : l'outil sert au diagnostic, le texte reçu est
  // montré et copié tel quel, identifiants d'URL et jetons de la chaîne de requête compris.
  test("credentials in the URIs of the text are shown as received, on screen and in the copy", async () => {
    covers("UI.MANIFEST.01");
    const writeText = vi.fn<(text: string) => Promise<void>>(() => Promise.resolve());
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    const original = [
      "#EXTM3U",
      '#EXT-X-KEY:METHOD=AES-128,URI="https://user:secret@keys.example/k1?sig=abc"',
      "#EXTINF:6.000,",
      "//user:secret@cdn.example/live/1080p/seg_0412.ts?token=t0k",
    ];
    const text: ManifestText = {
      uri: "https://user:secret@cdn.example/live/1080p/index.m3u8?token=t0k",
      lines: [
        ...original.map((l, k) => manifestLine(k + 1, l)),
        reconstructedLine(1, "https://user:secret@cdn.example/live/1080p/seg_0413.ts"),
      ],
    };
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine({ "variant:1": text }), state: READY });
    await waitFor(() => expect(lines()).toHaveLength(5));
    for (const l of original) expect(shownText()).toContain(l);
    expect(screen.getByTestId("manifest-view").textContent).toContain("https://user:secret@cdn.example/live/1080p/seg_0413.ts");
    expect(screen.getByTestId("mf-url")).toHaveTextContent("https://user:secret@cdn.example/live/1080p/index.m3u8?token=t0k");
    fireEvent.click(screen.getByTestId("mf-copy"));
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    expect((writeText.mock.calls[0]?.[0] ?? "").split("\n")).toEqual(original);
  });

  test("a playlist of 1 800 listed and 1 800 reconstructed segments renders only the visible lines and reaches the last", async () => {
    covers("UI.MANIFEST.01");
    const big: ManifestText = { uri: "https://cdn.example/vod/index.m3u8", lines: [manifestLine(1, "#EXTM3U")] };
    for (let s = 0; s < 1800; s++) big.lines.push(reconstructedLine(s, "#EXTINF:6.000,"), reconstructedLine(s, `seg_${s}.ts`));
    for (let s = 0; s < 1800; s++) big.lines.push(manifestLine(2 + 2 * s, "#EXTINF:6.000,"), manifestLine(3 + 2 * s, `seg_${1800 + s}.ts`));
    big.lines.push(manifestLine(3602, "#EXT-X-ENDLIST"));
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine({ "variant:1": big }), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(0));
    const area = screen.getByTestId("mf-text-area");
    expect(area).toHaveAttribute("aria-rowcount", String(big.lines.length + 1));
    expect(lines().length).toBeLessThan(60);
    act(() => area.focus());
    fireEvent.keyDown(area, { key: "End" });
    await waitFor(() => expect(activeRow()).toHaveAttribute("data-line", "3602"));
    expect(lines().length).toBeLessThan(60);
    expect(area).toHaveFocus();
    // Repli du bloc reconstitué : 3 600 lignes en moins, focus gardé.
    fireEvent.keyDown(area, { key: "Home" });
    fireEvent.keyDown(area, { key: "ArrowDown" });
    expect(activeRow()).toHaveAttribute("data-testid", "mf-block");
    expect(activeRow()).toHaveAttribute("aria-expanded", "true");
    fireEvent.keyDown(area, { key: "ArrowLeft" });
    expect(area).toHaveAttribute("aria-rowcount", String(big.lines.length + 1 - 3600));
    expect(activeRow()).toHaveAttribute("aria-expanded", "false");
    fireEvent.keyDown(area, { key: "Enter" });
    expect(area).toHaveAttribute("aria-rowcount", String(big.lines.length + 1));
    expect(area).toHaveFocus();
  });

  test("the playlist picker follows the store choice and moves with the arrows, focus kept on it", async () => {
    covers("UI.MANIFEST.01");
    const transport = engine({ master: MASTER, "variant:1": syntheticManifestText(), "variant:2": syntheticManifestText("https://cdn.example/live/720p/index.m3u8") });
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(lines()).toHaveLength(14));
    const radios = screen.getAllByTestId("mf-playlist");
    expect(radios.map((r) => r.textContent)).toEqual(["Maître", "1080p", "720p", "Audio fra"]);
    expect(radios.map((r) => r.getAttribute("aria-checked"))).toEqual(["false", "true", "false", "false"]);
    expect(radios.map((r) => r.getAttribute("tabindex"))).toEqual(["-1", "0", "-1", "-1"]);
    // Choix fait ailleurs (arbre) : la vue suit.
    act(() => store.getState().showManifest({ type: "master" }, null));
    await waitFor(() => expect(lines()).toHaveLength(3));
    expect(screen.getByTestId("mf-url")).toHaveTextContent("master.m3u8");
    // Flèche droite : playlist suivante, focus sur elle.
    const master = screen.getAllByTestId("mf-playlist")[0] as HTMLElement;
    act(() => master.focus());
    fireEvent.keyDown(master, { key: "ArrowRight" });
    await waitFor(() => expect(screen.getByTestId("manifest-view")).toHaveAttribute("data-playlist", "variant:1"));
    expect(screen.getAllByTestId("mf-playlist")[1]).toHaveFocus();
    const asked = transport.calls.filter((c) => c.method === "manifest_text").map((c) => (c.request as { playlist: ManifestRef }).playlist);
    expect(asked).toContainEqual({ type: "master" });
    // Rendu sans playlist lisible : refus dit dans la vue, rien d'inventé.
    fireEvent.keyDown(screen.getAllByTestId("mf-playlist")[1] as HTMLElement, { key: "End" });
    await waitFor(() => expect(screen.getByTestId("manifest-view")).toHaveAttribute("data-playlist", "rendition:0"));
    await waitFor(() => expect(screen.queryAllByTestId("mf-line")).toEqual([]));
    expect(screen.getByTestId("manifest-view").querySelector('[role="alert"], .view-error, [data-testid="view-error"]')).not.toBeNull();
  });

  test("a requested line becomes the active line, in view", async () => {
    covers("UI.MANIFEST.01", "RPT.POS.01");
    const big: ManifestText = { uri: "https://cdn.example/vod/index.m3u8", lines: [] };
    for (let k = 1; k <= 600; k++) big.lines.push(manifestLine(k, k % 2 === 0 ? `seg_${k}.ts` : "#EXTINF:6.000,"));
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport: engine({ "variant:1": big }), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(0));
    act(() => store.getState().showManifest({ type: "variant", variant: 1 }, 437));
    await waitFor(() => expect(activeRow()).toHaveAttribute("data-line", "437"));
    expect(lines().some((l) => l.dataset["line"] === "437")).toBe(true);
  });

  test("back to the tab: same playlist, place, active line, folded block and option; a shown request is not replayed, a new one wins", async () => {
    covers("UI.MANIFEST.01", "RPT.POS.01");
    const long = (uri: string): ManifestText => {
      const out: ManifestText = { uri, lines: [reconstructedLine(0, "seg_0.ts"), reconstructedLine(1, "seg_1.ts")] };
      for (let k = 1; k <= 600; k++) out.lines.push(manifestLine(k, k % 2 === 0 ? `seg_${k}.ts` : "#EXTINF:6.000,"));
      return out;
    };
    const transport = engine({ master: MASTER, "variant:1": long("https://cdn.example/1080p.m3u8"), "variant:2": long("https://cdn.example/720p.m3u8") });
    const { store, rerender } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    const back = async (): Promise<void> => {
      rerender(<></>);
      expect(screen.queryByTestId("mf-scroller")).toBeNull();
      rerender(<ManifestView manifest={tree()} />);
      await waitFor(() => expect(lines().length).toBeGreaterThan(0));
      await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
    };
    const scrollTo = (top: number): void => {
      const el = screen.getByTestId("mf-scroller");
      el.scrollTop = top;
      fireEvent.scroll(el);
    };
    const seen = (): unknown => ({
      playlist: screen.getByTestId("manifest-view").dataset["playlist"],
      top: screen.getByTestId("mf-scroller").scrollTop,
      first: lines()[0]?.dataset["line"],
      active: activeRow()?.dataset["line"] ?? null,
      rows: screen.getByTestId("mf-text-area").getAttribute("aria-rowcount"),
      recon: screen.getByTestId<HTMLInputElement>("mf-show-recon").checked,
    });
    act(() => store.getState().showManifest({ type: "variant", variant: 2 }, 437));
    await waitFor(() => expect(activeRow()).toHaveAttribute("data-line", "437"));
    // Bloc replié en haut, puis plus loin dans le texte.
    scrollTo(0);
    fireEvent.click(screen.getByTestId("mf-block"));
    scrollTo(100 * 22 + 9);
    fireEvent.click(lines()[5] as HTMLElement);
    let before = seen();
    await back();
    expect(seen()).toEqual(before);
    fireEvent.click(screen.getByTestId("mf-show-recon"));
    before = seen();
    await back();
    expect(seen()).toEqual(before);
    // Autre playlist choisie pendant l'absence : elle, depuis le début ; puis une ligne demandée.
    act(() => store.getState().showManifest({ type: "variant", variant: 1 }, null));
    await back();
    expect(seen()).toMatchObject({ playlist: "variant:1", top: 0, active: null });
    rerender(<></>);
    act(() => store.getState().showManifest({ type: "variant", variant: 1 }, 300));
    await back();
    expect(activeRow()).toHaveAttribute("data-line", "300");
  });

  test("a long line is read to its end from the keyboard: ← and → scroll it, and still fold a block", async () => {
    covers("UI.MANIFEST.01");
    const long = `#EXT-X-DATERANGE:ID="ad-1",START-DATE="2026-12-18T14:21:30.000Z",SCTE35-OUT=0x${"FC30".repeat(80)}`;
    const text: ManifestText = {
      uri: "https://cdn.example/vod/index.m3u8",
      lines: [manifestLine(1, "#EXTM3U"), manifestLine(2, long), reconstructedLine(0, "seg_0.ts"), manifestLine(3, "seg_1.ts")],
    };
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine({ "variant:1": text }), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(0));
    const grid = screen.getByTestId("mf-text-area");
    const scroller = screen.getByTestId("mf-scroller");
    act(() => grid.focus());
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(activeRow()).toHaveAttribute("data-line", "2");
    for (let k = 0; k < 5; k++) fireEvent.keyDown(grid, { key: "ArrowRight" });
    expect(scroller.scrollLeft).toBe(5 * 64);
    fireEvent.keyDown(grid, { key: "ArrowLeft" });
    expect(scroller.scrollLeft).toBe(4 * 64);
    for (let k = 0; k < 10; k++) fireEvent.keyDown(grid, { key: "ArrowLeft" });
    expect(scroller.scrollLeft).toBe(0);
    // Sur un bloc reconstitué, ← et → le replient et le déplient, sans défilement.
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(activeRow()).toHaveAttribute("data-testid", "mf-block");
    fireEvent.keyDown(grid, { key: "ArrowLeft" });
    expect(activeRow()).toHaveAttribute("aria-expanded", "false");
    fireEvent.keyDown(grid, { key: "ArrowRight" });
    expect(activeRow()).toHaveAttribute("aria-expanded", "true");
    expect(scroller.scrollLeft).toBe(0);
    expect(grid).toHaveFocus();
    expect(grid.getAttribute("data-tip")).toContain("← et → sur une ligne");
  });

  test("the margin counter filters the report on its line, with no page read by the view", async () => {
    covers("UI.MANIFEST.01", "RPT.POS.01");
    const transport = engine();
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, {
      transport,
      state: READY,
      prefs: { hidden: { structure: false, data: false, report: true } },
    });
    await waitFor(() => expect(lines()).toHaveLength(14));
    const five = lines().find((l) => l.dataset["line"] === "5") as HTMLElement;
    fireEvent.click(within(five).getByTestId("mf-count"));
    expect(store.getState().reportLine?.pos).toEqual({ playlist: { type: "variant", variant: 1 }, line: 5 });
    // Rapport replié : rouvert. La vue ne lit aucune page du rapport (le moteur filtre).
    expect(store.getState().prefs.hidden?.report).toBe(false);
    expect(transport.calls.filter((c) => c.method === "report_page")).toHaveLength(0);
    expect(screen.getByTestId("mf-text-area")).toHaveFocus();
    expect(activeRow()).toBe(five);
    // Chaque pose est une nouvelle demande.
    const nonce = store.getState().reportLine?.nonce ?? 0;
    fireEvent.keyDown(screen.getByTestId("mf-text-area"), { key: "Enter" });
    expect(store.getState().reportLine?.nonce).toBe(nonce + 1);
    // Au clavier : Entrée sur une ligne sans message ne pose aucun filtre.
    act(() => store.setState({ reportLine: null }));
    const eight = lines().find((l) => l.dataset["line"] === "8") as HTMLElement;
    fireEvent.click(eight);
    fireEvent.keyDown(screen.getByTestId("mf-text-area"), { key: "Enter" });
    expect(store.getState().reportLine).toBeNull();
  });
});

describe("manifest model", () => {
  test("coloring keeps every line exact", () => {
    covers("UI.MANIFEST.01");
    for (const line of [
      '#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2",AUDIO="aud"',
      "#EXTINF:6.000,",
      "#EXTM3U",
      "# commentaire",
      "seg_0412.ts",
      "#EXT-X-DATERANGE:ID=\"ad-1\",START-DATE=\"2026-12-18T14:21:30.000Z\",SCTE35-OUT=0xFC30",
      "#EXT-X-KEY:METHOD=NONE,",
      "",
    ]) {
      expect(tokensOf(line).map((t) => t.text).join("")).toBe(line);
    }
    expect(tokensOf("#EXTINF:6.000,")[0]).toEqual({ text: "#EXTINF", kind: "tag" });
    expect(tokensOf("# commentaire")[0]?.kind).toBe("comment");
    expect(tokensOf('#EXT-X-MAP:URI="a,b",BYTERANGE="1@0"').map((t) => t.kind)).toEqual([
      "tag", "punct", "attr", "punct", "value", "punct", "attr", "punct", "value",
    ]);
  });

  test("coloring stays linear on a hostile line of 1 MiB, and is not applied past its cap", () => {
    covers("UI.MANIFEST.01");
    const hostile = [
      `#EXT-X-FOO:${"A".repeat(1 << 20)}`,
      `#EXT-X-FOO:${"A=".repeat(1 << 19)}`,
      `#EXT-X-FOO:${'A="'.repeat(350_000)}`,
      `#EXT-X-FOO:${"A-".repeat(1 << 19)}=`,
    ];
    const t0 = performance.now();
    for (const line of hostile) {
      const toks = tokensOf(line);
      expect(toks.map((t) => t.text).join("")).toBe(line);
      expect(toks).toHaveLength(1);
    }
    expect(performance.now() - t0).toBeLessThan(2000);
    // Sous le plafond, le parcours reste linéaire : 8 Kio de noms sans `=` se découpent vite.
    const near = `#EXT-X-FOO:${"A,".repeat((TOKENS_MAX_LEN - 12) / 2)}`;
    const t1 = performance.now();
    for (let k = 0; k < 50; k++) expect(tokensOf(`${near}${k}`).map((t) => t.text).join("")).toBe(`${near}${k}`);
    expect(performance.now() - t1).toBeLessThan(1000);
  });
});

// Copie locale (M8c, NET.DL.02, Tâche 9d) : une playlist réécrite par la copie a son original
// (`<nom>.orig`) ; « Voir l'original » le montre, mêmes numéros de ligne.
describe("manifest view of a local copy", () => {
  const COPY: ManifestText = {
    uri: "/home/demo/Téléchargements/cdn.example/live/master.m3u8",
    has_original: true,
    lines: [manifestLine(1, "#EXTM3U"), manifestLine(2, "#EXT-X-STREAM-INF:BANDWIDTH=6000000"), manifestLine(3, "../cdn2.example/1080p/index.m3u8")],
  };
  const ORIG: ManifestText = {
    ...COPY,
    lines: [manifestLine(1, "#EXTM3U"), manifestLine(2, "#EXT-X-STREAM-INF:BANDWIDTH=6000000"), manifestLine(3, "https://cdn2.example/1080p/index.m3u8")],
  };

  test("manifest view shows original", async () => {
    covers("NET.DL.02");
    const transport = new FakeTransport().on("manifest_text", (r) => {
      if (playlistKey(r.playlist) !== "master") return { type: "invalid_request", field: "playlist" } as never;
      return { type: "ready", session: r.session, value: r.original === true ? ORIG : COPY };
    });
    renderWithApp(<ManifestView manifest={syntheticOttTree([ottVariant(1)]).root} />, { transport, state: READY });
    await waitFor(() => expect(shownText()).toContain("../cdn2.example/1080p/index.m3u8"));
    const toggle = screen.getByRole("checkbox", { name: "Voir l’original" });
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);
    await waitFor(() => expect(shownText()).toContain("https://cdn2.example/1080p/index.m3u8"));
    expect(transport.calls.at(-1)?.request).toEqual({ session: 1, playlist: { type: "master" }, original: true });
    // Mêmes numéros de ligne que la copie.
    expect(lines().map((l) => within(l).getByTestId("mf-no").textContent)).toEqual(["1", "2", "3"]);
    fireEvent.click(screen.getByTestId("mf-show-original"));
    await waitFor(() => expect(shownText()).toContain("../cdn2.example/1080p/index.m3u8"));
  });

  test("no original, no button", async () => {
    covers("NET.DL.02");
    renderWithApp(<ManifestView manifest={tree()} />, {
      transport: engine({ master: { ...MASTER, has_original: false }, "variant:1": { ...syntheticManifestText(), has_original: false } }),
      state: READY,
    });
    await waitFor(() => expect(lines().length).toBeGreaterThan(0));
    expect(screen.queryByTestId("mf-show-original")).toBeNull();
  });
});
