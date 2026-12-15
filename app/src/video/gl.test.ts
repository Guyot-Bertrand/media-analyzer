import { afterEach, describe, expect, test, vi } from "vitest";
import { syntheticPlanes } from "../test/fixtures/syntheticFrames";
import { createGlRenderer, createSharedRenderer } from "./gl";

/**
 * Contexte WebGL2 factice (jsdom n'a pas WebGL) : toute méthode est sans effet, sauf la perte du
 * contexte, pilotée par le test, et `WEBGL_lose_context`, espionnée.
 */
function fakeGl() {
  const state = { lost: false };
  const lose = { loseContext: vi.fn(() => (state.lost = true)), restoreContext: vi.fn() };
  const overrides: Record<string, unknown> = {
    isContextLost: () => state.lost,
    getExtension: (name: string) => (name === "WEBGL_lose_context" ? lose : null),
    getShaderParameter: () => true,
    getProgramParameter: () => true,
    getAttribLocation: () => 0,
  };
  const gl = new Proxy(
    {},
    { get: (_t, prop: string) => (prop in overrides ? overrides[prop] : () => ({})) },
  ) as unknown as WebGL2RenderingContext;
  return { gl, lose, state };
}

function canvasWith(gl: WebGL2RenderingContext): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.getContext = (() => gl) as unknown as HTMLCanvasElement["getContext"];
  return canvas;
}

const PLANES = syntheticPlanes("planar8", 16, 8);
const OPTIONS = { zoom: "fit" as const, show: { y: true, u: true, v: true } };

afterEach(() => {
  vi.restoreAllMocks();
});

describe("webgl renderer", () => {
  test("a renderer recreated on the same canvas keeps the context alive", async () => {
    const { gl, lose } = fakeGl();
    const canvas = canvasWith(gl);
    // StrictMode : détaché puis rattaché dans le même commit.
    createGlRenderer(canvas).dispose();
    const second = createGlRenderer(canvas);
    await Promise.resolve();
    expect(lose.loseContext).not.toHaveBeenCalled();
    second.dispose();
    await Promise.resolve();
    expect(lose.loseContext).toHaveBeenCalledTimes(1);
  });

  test("context loss and restoration are reported and the renderer rebuilt", () => {
    const { gl, state } = fakeGl();
    const canvas = canvasWith(gl);
    const events = { lost: vi.fn(), restored: vi.fn() };
    const r = createGlRenderer(canvas, events);
    state.lost = true;
    const lostEvent = new Event("webglcontextlost", { cancelable: true });
    canvas.dispatchEvent(lostEvent);
    expect(lostEvent.defaultPrevented).toBe(true);
    expect(events.lost).toHaveBeenCalledTimes(1);
    state.lost = false;
    canvas.dispatchEvent(new Event("webglcontextrestored"));
    expect(events.restored).toHaveBeenCalledTimes(1);
    expect(() => r.draw(PLANES, OPTIONS, { width: 16, height: 8 })).not.toThrow();
    r.dispose();
  });

  test("the shared renderer copies nothing while its context is lost", () => {
    const { gl, state } = fakeGl();
    const drawImage = vi.fn();
    const ctx2d = { drawImage, imageSmoothingEnabled: true } as unknown as CanvasRenderingContext2D;
    const byId = (id: string): RenderingContext | null => (id === "webgl2" ? gl : id === "2d" ? ctx2d : null);
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
      byId,
    );
    const shared = createSharedRenderer();
    const thumb = document.createElement("canvas");
    expect(shared.drawInto(thumb, PLANES, OPTIONS, { width: 16, height: 8 })).toBe(true);
    expect(drawImage).toHaveBeenCalledTimes(1);
    // Contexte perdu sans que l'événement soit encore réparti : rien n'est recopié.
    state.lost = true;
    expect(shared.drawInto(thumb, PLANES, OPTIONS, { width: 16, height: 8 })).toBe(false);
    expect(drawImage).toHaveBeenCalledTimes(1);
    shared.dispose();
  });
});
