// Banc Playwright de la vue Vidéo sans moteur (construction `mock`) : la vraie `VideoView`, rendue
// en WebGL2 par Chromium, sur un transport factice qui sert une mire synthétique de valeurs connues
// (`syntheticPlanes`). Disposition des plans : `?layout=planar10` (défaut), `planar8`,
// `semi_planar8` ou `semi_planar10` ; taille : `?w=160&h=90` ; couleurs : `?matrix=bt601` (`bt709` par
// défaut, ou `bt2020_ncl`) et `?full=1` (plage pleine). Le banc expose `window.readRgba` (RVB
// d'un pixel du canvas), `window.viewContext` (perte et restauration du contexte) et
// `window.sharedThumb` (rendu partagé des vignettes), et pose `data-drawn` sur `#root` à chaque
// image dessinée.
import type { ColorMatrixName, PixelLayoutName } from "@contract";
import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { EngineClient } from "../../../src/api/client";
import type { Host } from "../../../src/api/types";
import { VideoView } from "../../../src/components/VideoView/VideoView";
import { I18nProvider } from "../../../src/i18n/I18nProvider";
import { createAppStore } from "../../../src/store/app";
import { AppProvider } from "../../../src/store/context";
import { DEFAULT_PREFS, memoryPrefs } from "../../../src/store/prefs";
import "../../../src/styles/global.css";
import { FakeTransport } from "../../../src/test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../../src/test/fixtures/syntheticEngine";
import { syntheticNormalized, syntheticPlanes } from "../../../src/test/fixtures/syntheticFrames";
import {
  createGlRenderer,
  createSharedRenderer,
  type ContextEvents,
  type FrameRenderer,
} from "../../../src/video/gl";

declare global {
  interface Window {
    /** RVB du pixel `(x, y)` du canvas de la vue (origine en haut à gauche). */
    readRgba(x: number, y: number): [number, number, number];
    /** Perte (`lose`) ou restauration du contexte WebGL de la vue (`WEBGL_lose_context`). */
    viewContext(action: "lose" | "restore"): void;
    /**
     * Mire dessinée en `w × h` par le rendu partagé des vignettes dans un canevas 2D ; RVB de ses
     * coins haut gauche et bas droit.
     */
    sharedThumb(w: number, h: number): [[number, number, number], [number, number, number]];
  }
}

const params = new URLSearchParams(window.location.search);
const layout = (params.get("layout") ?? "planar10") as PixelLayoutName;
const full = { width: Number(params.get("w") ?? 160), height: Number(params.get("h") ?? 90) };
const matrix = (params.get("matrix") ?? "bt709") as ColorMatrixName;
const fullRange = params.get("full") === "1";
const root = document.getElementById("root");
if (root === null) throw new Error("#root absent");

const transport = new FakeTransport();
const bytes = new Map<number, ArrayBuffer>();
let ticket = 0;
transport.on("request_frame", (r) => {
  const t = ++ticket;
  // Normalisée comme le moteur : région alignée sur le pair, sortie bornée à la région.
  const n = syntheticNormalized(r.request.region, r.request.out_width, r.request.out_height, full);
  const planes = syntheticPlanes(layout, n.out_width, n.out_height, {
    region: n.region,
    full,
    pres_idx: r.request.pres_idx,
    matrix,
    full_range: fullRange,
  });
  bytes.set(t, planes.bytes);
  void Promise.resolve().then(() =>
    transport.emit({
      type: "frame",
      session: 1,
      ticket: t,
      outcome: { type: "ready", descriptor: { ...planes.descriptor, ticket: t } },
    }),
  );
  return { session: 1, value: t };
});
transport.onBytes((_m, req) => bytes.get((req as { ticket: number }).ticket) ?? null);
transport.on("frame_data", () => ({ type: "not_ready", reason: "not_committed" }));

const client = new EngineClient(transport);
const store = createAppStore(client, memoryPrefs(DEFAULT_PREFS));
store.setState({
  sessionId: 1,
  session: syntheticReadySession(1),
  selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
  current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
});

let gl: WebGL2RenderingContext | null = null;
let drawn = 0;
/** Rendu WebGL2 réel ; chaque image dessinée est signalée au test. */
let lose: WEBGL_lose_context | null = null;
function renderer(canvas: HTMLCanvasElement, events: ContextEvents): FrameRenderer {
  const inner = createGlRenderer(canvas, events);
  gl = canvas.getContext("webgl2");
  lose = gl?.getExtension("WEBGL_lose_context") ?? lose;
  return {
    draw(p, o, target) {
      inner.draw(p, o, target);
      drawn += 1;
      root?.setAttribute("data-drawn", String(drawn));
    },
    dispose: () => inner.dispose(),
  };
}

window.readRgba = (x, y) => {
  if (gl === null) throw new Error("WebGL2 absent");
  const px = new Uint8Array(4);
  gl.readPixels(x, gl.drawingBufferHeight - 1 - y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
  return [px[0] ?? 0, px[1] ?? 0, px[2] ?? 0];
};

window.viewContext = (action) => {
  if (lose === null) throw new Error("WEBGL_lose_context absent");
  if (action === "lose") lose.loseContext();
  else lose.restoreContext();
};

window.sharedThumb = (w, h) => {
  const shared = createSharedRenderer();
  const thumb = document.createElement("canvas");
  const planes = syntheticPlanes(layout, full.width, full.height, { full, matrix, full_range: fullRange });
  const show = { y: true, u: true, v: true };
  if (!shared.drawInto(thumb, planes, { zoom: "fit", show }, { width: w, height: h })) {
    throw new Error("contexte perdu");
  }
  shared.dispose();
  const ctx = thumb.getContext("2d");
  if (ctx === null) throw new Error("2d absent");
  const px = (x: number, y: number): [number, number, number] => {
    const d = ctx.getImageData(x, y, 1, 1).data;
    return [d[0] ?? 0, d[1] ?? 0, d[2] ?? 0];
  };
  return [px(0, 0), px(w - 1, h - 1)];
};

root.style.cssText = "position: fixed; inset: 0;";
const host: Host = {
  kind: "mock",
  canDropFiles: false,
  stat: () => Promise.resolve(null),
  complete: () => Promise.resolve([]),
  list: () => Promise.resolve({ ok: false, reason: "missing" }),
  home: () => Promise.resolve(null),
  info: () => Promise.resolve({ version: "mock", mode: "dev", token: false }),
  quit: () => Promise.resolve(),
};
const view = createElement(VideoView, { createRenderer: renderer });
createRoot(root).render(
  createElement(I18nProvider, {
    locale: "fr",
    children: createElement(AppProvider, { client, host, store, children: view }),
  }),
);
