// Aides des tests de la barre des vignettes : rendu, issues des vignettes, molette, temps simulé.
import type { ReportCounts } from "@contract";
import { act, fireEvent, screen } from "@testing-library/react";
import { vi } from "vitest";
import { ThumbnailBar } from "../../components/ThumbnailBar/ThumbnailBar";
import type { SharedRenderer } from "../../video/gl";
import { renderWithApp } from "../render";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "./syntheticEngine";
import { syntheticPlanes } from "./syntheticFrames";
import type { SyntheticNav } from "./syntheticNav";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
export const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

export function renderBar(nav: SyntheticNav, presIdx = 12, unavailable = false, reportCounts: ReportCounts | null = null) {
  const drawInto = vi.fn(() => true);
  const shared: SharedRenderer = { drawInto, dispose: vi.fn() };
  const create = vi.fn((): SharedRenderer => {
    if (unavailable) throw new Error("WebGL2 indisponible : contexte refusé");
    return shared;
  });
  const r = renderWithApp(<ThumbnailBar createRenderer={create} />, {
    transport: nav.transport,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx },
      published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
      reportCounts,
    },
  });
  return { ...r, create, drawInto };
}

/** Issues prêtes des vignettes de l'ensemble `pres` (tickets 1000 + image), octets compris. */
export function emitThumbs(nav: SyntheticNav, pres: readonly number[]): void {
  const bytes = new Map<number, ArrayBuffer>();
  nav.transport.onBytes((_m, req) => bytes.get((req as { ticket: number }).ticket) ?? null);
  act(() => {
    for (const p of pres) {
      const ticket = 1000 + p;
      const planes = syntheticPlanes("planar8", 100, 56, { full: { width: 1280, height: 720 }, pres_idx: p, decode_idx: p });
      bytes.set(ticket, planes.bytes);
      nav.transport.emit({ type: "frame", session: 1, ticket, outcome: { type: "ready", descriptor: { ...planes.descriptor, ticket } } });
    }
  });
}

export const cards = (): HTMLElement[] => screen.queryAllByTestId("thumb");
export const card = (pres: number): HTMLElement => {
  const c = cards().find((el) => el.dataset["pres"] === String(pres));
  if (c === undefined) throw new Error(`vignette ${pres} absente`);
  return c;
};
export const currentPres = (store: { getState(): { current: { presIdx: number } | null } }): number | undefined =>
  store.getState().current?.presIdx;

/** Barre de 1920 px de large (la mise en page n'existe pas sous jsdom). */
export function mockBarWidth(): void {
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
    DOMRect.fromRect({ x: 0, y: 0, width: 1920, height: 132 }),
  );
}

/** Cran de molette sur la barre ; `false` si la page n'a pas défilé (défaut empêché). */
export const wheel = (deltaY: number, deltaMode = 0): boolean => fireEvent.wheel(screen.getByTestId("thumbbar"), { deltaY, deltaMode });
export const shown = (): string[] => cards().map((c) => c.dataset["pres"] ?? "");
export const range = (from: number, to: number): string[] => Array.from({ length: to - from + 1 }, (_, i) => String(from + i));

  /** Temps simulé : les `ms` écoulés, effets compris. */
export const flushTimers = async (ms: number): Promise<void> => {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  };
