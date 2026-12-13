// Banc Playwright de la vue Vidéo sans moteur (construction `mock`) : la vraie `VideoView`, rendue
// en WebGL2 par Chromium, sur un transport factice qui sert une mire synthétique de valeurs connues
// (`syntheticPlanes`). Disposition des plans : `?layout=planar10` (défaut), `planar8`,
// `semi_planar8` ou `semi_planar10` ; taille : `?w=160&h=90`. Le banc expose `window.readRgba` (RVB
// d'un pixel du canvas) et pose `data-ready` sur `#root` à chaque image dessinée.
import type { PixelLayoutName } from "@contract";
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
import { syntheticPlanes } from "../../../src/test/fixtures/syntheticFrames";
import { createGlRenderer, type FrameRenderer } from "../../../src/video/gl";

declare global {
  interface Window {
    /** RVB du pixel `(x, y)` du canvas de la vue (origine en haut à gauche). */
    readRgba(x: number, y: number): [number, number, number];
  }
}

const params = new URLSearchParams(window.location.search);
const layout = (params.get("layout") ?? "planar10") as PixelLayoutName;
const full = { width: Number(params.get("w") ?? 160), height: Number(params.get("h") ?? 90) };
const root = document.getElementById("root");
if (root === null) throw new Error("#root absent");

const transport = new FakeTransport();
const bytes = new Map<number, ArrayBuffer>();
let ticket = 0;
transport.on("request_frame", (r) => {
  const t = ++ticket;
  const region = r.request.region ?? { x: 0, y: 0, ...full };
  const planes = syntheticPlanes(
    layout,
    Math.min(r.request.out_width, region.width),
    Math.min(r.request.out_height, region.height),
    { region, full, pres_idx: r.request.pres_idx },
  );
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
function renderer(canvas: HTMLCanvasElement): FrameRenderer {
  const inner = createGlRenderer(canvas);
  gl = canvas.getContext("webgl2");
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

root.style.cssText = "position: fixed; inset: 0;";
const host: Host = {
  kind: "mock",
  canDropFiles: false,
  stat: () => Promise.resolve(null),
  complete: () => Promise.resolve([]),
};
const view = createElement(VideoView, { createRenderer: renderer });
createRoot(root).render(
  createElement(I18nProvider, {
    locale: "fr",
    children: createElement(AppProvider, { client, host, store, children: view }),
  }),
);
