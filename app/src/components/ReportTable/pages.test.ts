import { MAX_PAGE, type ReportGroup } from "@contract";
import { describe, expect, test } from "vitest";
import { MAX_SCROLL_PX, groupKey, layoutOf, pagesFor, scrollTopFor, scrollTopForDetail, windowFor } from "./pages";

const group = (id: string, pid: number | null, stored: number): ReportGroup => ({
  id,
  pid,
  severity: "error",
  family: "tr101290",
  stored,
  total: stored,
  first_seq: stored > 0 ? 0 : null,
});

describe("report pages", () => {
  test("pages are aligned on max page", () => {
    expect(pagesFor(0, 0)).toEqual([{ from: 0, limit: MAX_PAGE }]);
    expect(pagesFor(10, 30)).toEqual([{ from: 0, limit: MAX_PAGE }]);
    expect(pagesFor(MAX_PAGE - 5, MAX_PAGE + 5)).toEqual([
      { from: 0, limit: MAX_PAGE },
      { from: MAX_PAGE, limit: MAX_PAGE },
    ]);
    expect(pagesFor(4_999_990, 4_999_999)).toEqual([{ from: 4_999_500, limit: MAX_PAGE }]);
    expect(pagesFor(5, 4)).toEqual([]);
  });

  test("window of a short list follows the scroll position", () => {
    // 100 lignes de 22 px, 220 px visibles : 10 lignes, plus une entamée.
    const w = windowFor(100, 22, 44, 220);
    expect(w).toMatchObject({ first: 2, last: 12, height: 2200 });
    expect(w.top).toBe(44);
    expect(windowFor(0, 22, 0, 220)).toMatchObject({ first: 0, last: -1, height: 0 });
    // Au-delà de la fin : bornée.
    expect(windowFor(100, 22, 99_999, 220)).toMatchObject({ first: 90, last: 99 });
  });

  test("window of five million rows stays under the scroll limit and reaches the last row", () => {
    const count = 5_000_000;
    const top = windowFor(count, 22, 0, 440);
    expect(top.height).toBe(MAX_SCROLL_PX);
    expect(top.first).toBe(0);
    const end = windowFor(count, 22, MAX_SCROLL_PX - 440, 440);
    expect(end.last).toBe(count - 1);
    expect(end.last - end.first).toBeLessThan(30);
    // Dernière ligne alignée sur le bas de la vue.
    expect(end.top + (end.last - end.first + 1) * 22).toBeCloseTo(MAX_SCROLL_PX, 0);
  });

  test("scroll position brings a row into view", () => {
    for (const count of [100, 5_000_000]) {
      for (const row of [0, 37, count - 1]) {
        const st = scrollTopFor(row, count, 22, 0, 220);
        const w = windowFor(count, 22, st, 220);
        expect(row).toBeGreaterThanOrEqual(w.first);
        expect(row).toBeLessThanOrEqual(w.last);
      }
    }
  });

  test("grouped layout lists headers and expanded members", () => {
    const groups = [group("tr-cc-error", 257, 4), group("tr-cc-duplicate", 257, 1), group("tr-cc-error", 256, 1)];
    const closed = layoutOf(groups, new Set());
    expect(closed.count).toBe(3);
    expect(closed.at(1)).toEqual({ kind: "head", group: 1 });
    const open = layoutOf(groups, new Set([groupKey(groups[0] as ReportGroup)]));
    expect(open.count).toBe(7);
    expect(open.at(0)).toEqual({ kind: "head", group: 0 });
    expect(open.at(1)).toEqual({ kind: "member", group: 0, row: 0 });
    expect(open.at(4)).toEqual({ kind: "member", group: 0, row: 3 });
    expect(open.at(5)).toEqual({ kind: "head", group: 1 });
    expect(open.at(6)).toEqual({ kind: "head", group: 2 });
    // Un groupe d'un seul message ne se déplie pas.
    expect(layoutOf(groups, new Set([groupKey(groups[1] as ReportGroup)])).count).toBe(3);
  });
});

describe("detail under a row", () => {
  const [ROW, VIEW, DETAIL] = [22, 220, 48];
  /** Haut d'une ligne à l'écran : les lignes d'après `row` descendent de la hauteur du détail. */
  const screenTop = (i: number, row: number, count: number, scrollTop: number): number => {
    const w = windowFor(count, ROW, scrollTop, VIEW, { row, height: DETAIL });
    return w.top + (i - w.first) * ROW + (i > row ? DETAIL : 0) - scrollTop;
  };

  test("chosen at the bottom, the detail is shown whole and its row stays, in any length of list", () => {
    for (const count of [40, 1_000, 5_000_000]) {
      for (const row of [9, 20, count - 1]) {
        const from = scrollTopFor(row, count, ROW, 0, VIEW);
        const to = scrollTopForDetail(row, count, ROW, from, VIEW, DETAIL);
        const top = screenTop(row, row, count, to);
        // Au pixel de défilement près : dans une liste réduite, il vaut plusieurs pixels de lignes.
        const step = Math.ceil((count * ROW) / windowFor(count, ROW, 0, VIEW).height);
        expect(top + ROW + DETAIL, `${count} ${row}`).toBeLessThanOrEqual(VIEW + 1);
        expect(top + ROW + DETAIL, `${count} ${row}`).toBeGreaterThan(VIEW - step - 1);
        // Déjà visible : rien ne bouge.
        expect(scrollTopForDetail(row, count, ROW, to, VIEW, DETAIL)).toBe(to);
      }
    }
  });

  test("scrolled past the detail, the rows fill the view without a gap, down to the last one", () => {
    for (const count of [40, 1_000, 5_000_000]) {
      const { height } = windowFor(count, ROW, 0, VIEW);
      for (const scrollTop of [0, 100, 150, 200, 260, 500, height + DETAIL - VIEW]) {
        const w = windowFor(count, ROW, scrollTop, VIEW, { row: 5, height: DETAIL });
        const covered = w.first <= 5 ? 0 : screenTop(w.first, 5, count, scrollTop);
        expect(covered, `${count} ${scrollTop}`).toBeLessThanOrEqual(DETAIL);
        if (w.first > 6) expect(covered, `${count} ${scrollTop}`).toBeLessThanOrEqual(0);
        if (w.last < count - 1) expect(screenTop(w.last, 5, count, scrollTop) + ROW).toBeGreaterThanOrEqual(VIEW);
      }
      const end = height + DETAIL - VIEW;
      expect(windowFor(count, ROW, end, VIEW, { row: 5, height: DETAIL }).last).toBe(count - 1);
      expect(screenTop(count - 1, 5, count, end) + ROW).toBeCloseTo(VIEW, 3);
    }
  });
});
