// Images perdues et dégradées dans la barre des vignettes (LOST.UI.01, LOST.UI.02).
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { ApiError, FrameItem } from "@contract";
import { act, fireEvent, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { contrast, over, themeTokens } from "../../test/contrast";
import { covers } from "../../test/covers";
import { syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { card, cards, currentPres, mockBarWidth, plain, renderBar } from "../../test/fixtures/thumbnailBar";

const LOST: Partial<FrameItem> = {
  picture: "UNKNOWN",
  damaged: true,
  decodable: false,
  size: 0,
  pts_estimated: true,
  param_sets: [],
  lost: { why: "nothing", count: { type: "one" }, packets_min: 15 },
};
const BY_10 = { degraded_by: { pres_idx: 10, decode_idx: 10, lost: true } };

/** Image 10 perdue ; 11 et 13 en dépendent ; 14 abîmée ; 12 (IDR) et les autres saines. */
const engine = () =>
  syntheticNavEngine({
    items: (i) => {
      if (i.pres_idx === 10) return { ...i, ...LOST };
      if (i.pres_idx === 11 || i.pres_idx === 13) return { ...i, ...BY_10 };
      return i.pres_idx === 14 ? { ...i, damaged: true } : i;
    },
  });
const tip = (pres: number): string => plain(card(pres).getAttribute("data-tip"));
const mark = (pres: number): HTMLElement | null => within(card(pres)).queryByTestId("thumb-degraded");

describe("lost and degraded thumbnails", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

  test("a lost picture has its card, its label and its detail", async () => {
    covers("LOST.UI.01");
    renderBar(engine(), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    expect(within(card(10)).getByTestId("thumb-lost")).toHaveTextContent("Perdue");
    expect(within(card(10)).queryByTestId("thumb-undecodable")).toBeNull();
    expect(mark(10)).toBeNull();
    expect(tip(10)).toContain("Déc. 10 · Prés. 10");
    expect(tip(10)).toContain("Au moins 15 paquets perdus\nPTS 147 600 (estimé)");
    // Raison propre à un début de fichier sans point d'accès : fausse ici.
    expect(tip(10)).not.toContain("précède le premier point d’accès");
  });

  test("an unknown pts is never said absent from the stream", async () => {
    covers("LOST.UI.01");
    renderBar(syntheticNavEngine({ items: (i) => (i.pres_idx === 3 ? { ...i, pts: null, pts_estimated: true, pts_unknown: true } : i) }), 3);
    await waitFor(() => expect(cards()).toHaveLength(11));
    expect(tip(3)).toContain("PTS inconnu");
    expect(tip(3)).not.toContain("absent du flux");
  });

  test("unknown_type_badge", async () => {
    covers("LOST.UI.01");
    renderBar(engine(), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    const badge = within(card(10)).getByTestId("thumb-type");
    expect(badge).toHaveTextContent(/^\?$/);
    expect(badge).toHaveClass("thumb-type-unknown");
    expect(tip(10)).toContain("Type d'image inconnu");
    expect(card(10)).toHaveAttribute("aria-label", "Image 10 (Perdue)");
    expect(card(9)).toHaveAttribute("aria-label", "Image 9 (P)");
  });

  test("an unknown type without a lost start is said so", async () => {
    covers("LOST.UI.01");
    renderBar(syntheticNavEngine({ items: (i) => (i.pres_idx === 9 ? { ...i, picture: "UNKNOWN", damaged: true } : i) }), 9);
    await waitFor(() => expect(cards()).toHaveLength(11));
    expect(within(card(9)).getByTestId("thumb-type")).toHaveTextContent(/^\?$/);
    expect(card(9)).toHaveAttribute("aria-label", "Image 9 (type inconnu, dégradée)");
  });

  test("degraded_mark_without_hover", async () => {
    covers("LOST.UI.02");
    renderBar(engine(), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    for (const pres of [11, 13, 14]) {
      expect(mark(pres), String(pres)).toHaveTextContent("Dégradée");
      // Une forme, pas seulement une couleur.
      expect(mark(pres)?.querySelector("svg"), String(pres)).not.toBeNull();
      expect(card(pres).getAttribute("aria-label")).toContain("dégradée");
    }
    expect(tip(11)).toContain("Peut dépendre de l'image 10, dont le début manque");
    expect(tip(14)).toContain("Des octets de cette image ont été perdus");
    // Images saines : inchangées.
    for (const pres of [7, 8, 9, 12, 15, 16, 17]) expect(mark(pres), String(pres)).toBeNull();
    expect(tip(12)).toBe("Déc. 12 · Prés. 12 · Position : 226 164 o · Paquet n° 1 203 · PTS 151 200");
  });

  test("missing_reference_names_the_picture", async () => {
    covers("LOST.UI.02");
    const nav = engine();
    renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests.at(-1)).toContain(11));
    const fail = (pres: number, error: ApiError): void =>
      act(() => nav.transport.emit({ type: "frame", session: 1, ticket: 1000 + pres, outcome: { type: "failed", error } }));
    fail(11, { type: "not_decodable", reason: "missing_reference", missing: 10 });
    fail(14, { type: "decode", message: { id: "decode-failed", params: [] } });
    fail(15, { type: "decode", message: { id: "decode-ambiguous", params: [] } });
    await waitFor(() => expect(within(card(11)).getByTestId("thumb-undecodable")).toHaveTextContent("non décodable"));
    expect(tip(11)).toContain("elle peut dépendre de l’image 10, perdue ou abîmée");
    // Dite une seule fois ; la marque ne vaut que pour une image rendue.
    expect(tip(11).match(/dépendre/g)).toHaveLength(1);
    expect(mark(11)).toBeNull();
    expect(card(11)).toHaveAttribute("aria-label", "Image 11 (B, non décodable)");
    await waitFor(() => expect(within(card(14)).getByTestId("thumb-undecodable")).toBeInTheDocument());
    expect(tip(14)).toContain("Des octets de cette image ont été perdus");
    // Horodatage en double : l'image n'est pas refusée par le décodeur.
    await waitFor(() => expect(tip(15)).toContain("Le décodeur n’a pas pu"));
    expect(within(card(15)).queryByTestId("thumb-undecodable")).toBeNull();
  });

  test("a picture that needs an absent segment says so once", async () => {
    covers("LOST.UI.02", "SEG.MISSING.01");
    const nav = syntheticNavEngine({ items: (i) => (i.pres_idx === 11 || i.pres_idx === 13 ? { ...i, absent_segment: true } : i) });
    renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests.at(-1)).toContain(11));
    expect(mark(11)).toHaveTextContent("Dégradée");
    expect(tip(11)).toContain("Peut dépendre d'images d'un segment absent");
    act(() => nav.transport.emit({ type: "frame", session: 1, ticket: 1011, outcome: { type: "failed", error: { type: "not_decodable", reason: "absent_segment" } } }));
    await waitFor(() => expect(within(card(11)).getByTestId("thumb-undecodable")).toHaveTextContent("non décodable"));
    expect(tip(11)).toContain("elle peut dépendre d’images d’un segment absent");
    expect(tip(11).match(/dépendre/g)).toHaveLength(1);
    expect(mark(13)).toHaveTextContent("Dégradée");
  });

  test("pictures after a cut head do not say it is lost", async () => {
    covers("LOST.UI.02");
    for (const why of ["capture_start", "before_pmt"] as const) {
      const nav = syntheticNavEngine({
        items: (i) => {
          if (i.pres_idx === 0) return { ...i, ...LOST, lost: { why, count: { type: "one" } } };
          return i.pres_idx < 5 ? { ...i, decodable: false, degraded_by: { pres_idx: 0, decode_idx: 0, lost: true } } : i;
        },
      });
      const r = renderBar(nav, 3);
      await waitFor(() => expect(cards()).toHaveLength(11));
      expect(tip(3)).toContain("Peut dépendre de l'image 0, dont le début manque");
      expect(tip(3)).not.toContain("perdue");
      expect(card(3)).toHaveAttribute("aria-label", "Image 3 (P, non décodable)");
      r.unmount();
    }
  });

  test("lost_card_selectable_by_keyboard", async () => {
    covers("LOST.UI.01");
    const { store } = renderBar(engine(), 11);
    await waitFor(() => expect(cards()).toHaveLength(11));
    await waitFor(() => expect(document.querySelector('[data-testid="nav-prev"]')).not.toHaveAttribute("aria-disabled", "true"));
    act(() => card(11).focus());
    fireEvent.keyDown(card(11), { key: "ArrowLeft" });
    await waitFor(() => expect(currentPres(store)).toBe(10));
    // Le focus suit, et l'infobulle de la case s'ouvre avec lui.
    await waitFor(() => expect(card(10)).toHaveFocus());
    expect(card(10)).toHaveAttribute("aria-selected", "true");
    expect(plain(document.querySelector('[role="tooltip"]')?.textContent)).toContain("Au moins 15 paquets perdus");
  });

  test("label and mark reach 4.5 to 1, in both themes", () => {
    covers("LOST.UI.01", "LOST.UI.02");
    const css = readFileSync(resolve(process.cwd(), "src/components/ThumbnailBar/ThumbnailBar.css"), "utf8");
    const rule = (sel: string): string => css.slice(css.indexOf(`${sel} {`)).split("}")[0] ?? "";
    for (const sel of [".thumb-lost-text", ".thumb-degraded"]) {
      expect(rule(sel), sel).toContain("background: var(--overlay-bg)");
      expect(rule(sel), sel).toContain("color: var(--overlay-text)");
    }
    expect(rule(".thumb-type-unknown")).toContain("background: var(--overlay-label-bg)");
    for (const theme of ["dark", "light"] as const) {
      const t = themeTokens()[theme];
      const text = t["overlay-text"] ?? "";
      // Hachures de la case, fond de la vidéo, image blanche (le fond du thème clair).
      for (const back of [t["line"] ?? "", t["video-bg"] ?? "", themeTokens().light["bg-1"] ?? ""]) {
        expect(contrast(text, over(t["overlay-bg"] ?? "", back)), `${theme} ${back}`).toBeGreaterThanOrEqual(4.5);
      }
      for (const back of [t["line"] ?? "", t["video-bg"] ?? ""]) {
        expect(contrast(t["on-type"] ?? "", over(t["overlay-label-bg"] ?? "", back)), `${theme} badge`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });
});
