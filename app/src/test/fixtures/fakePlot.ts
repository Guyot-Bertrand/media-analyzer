// `uplot` dessine sur un canevas, absent de jsdom : ce graphe factice garde ses options et ses données, et
// joue les gestes que la vue écoute (clic, molette, glisser). Échelle : `width` px pour la fenêtre `x`.
import type uPlot from "uplot";

const WIDTH = 1000;

export class FakePlot {
  static made: FakePlot[] = [];
  static live(): FakePlot[] {
    return FakePlot.made.filter((p) => !p.destroyed);
  }

  readonly over = document.createElement("div");
  cursor: { left?: number } = {};
  bbox = { left: 64, top: 0, width: WIDTH, height: 200 };
  destroyed = false;
  redraws = 0;
  calls: string[] = [];
  ctx: CanvasRenderingContext2D;

  constructor(
    readonly opts: uPlot.Options,
    public data: uPlot.AlignedData,
    readonly target: HTMLElement,
  ) {
    FakePlot.made.push(this);
    const rec =
      (name: string) =>
      (...a: unknown[]): void =>
        void this.calls.push(`${name}(${a.join(",")})`);
    this.ctx = Object.fromEntries(
      ["save", "restore", "beginPath", "moveTo", "lineTo", "stroke", "fillRect", "setLineDash", "rect", "clip"].map((n) => [n, rec(n)]),
    ) as unknown as CanvasRenderingContext2D;
  }

  range(axis: "x" | "y"): [number, number] {
    const range = this.opts.scales?.[axis]?.range as unknown as () => [number, number];
    return range();
  }
  posToVal(px: number, axis: "x" | "y" = "x"): number {
    const [from, to] = this.range(axis);
    return from + (px / WIDTH) * (to - from);
  }
  /** `canvas` : position dans le canevas, zone tracée décalée de `bbox.left`, comme `uplot`. */
  valToPos(v: number, axis: "x" | "y" = "x", canvas = false): number {
    const [from, to] = this.range(axis);
    return ((v - from) / (to - from)) * WIDTH + (canvas && axis === "x" ? this.bbox.left : 0);
  }
  setData(d: uPlot.AlignedData): void {
    this.data = d;
  }
  setSize(): void {}
  redraw(): void {
    this.redraws++;
  }
  destroy(): void {
    this.destroyed = true;
  }
  /** Dessin : crochets de la vue, appels au canevas relevés. */
  draw(): string[] {
    this.calls.length = 0;
    for (const name of ["drawClear", "draw"] as const) for (const h of this.opts.hooks?.[name] ?? []) h?.(this as unknown as uPlot);
    return [...this.calls];
  }
  click(left: number): void {
    this.over.dispatchEvent(new MouseEvent("mousedown", { clientX: left, button: 0, bubbles: true }));
    window.dispatchEvent(new MouseEvent("mouseup", { clientX: left }));
  }
  drag(from: number, to: number): void {
    this.over.dispatchEvent(new MouseEvent("mousedown", { clientX: from, button: 0, bubbles: true }));
    window.dispatchEvent(new MouseEvent("mousemove", { clientX: to }));
    window.dispatchEvent(new MouseEvent("mouseup", { clientX: to }));
  }
  wheel(left: number, deltaY: number): boolean {
    return this.over.dispatchEvent(new WheelEvent("wheel", { clientX: left, deltaY, cancelable: true, bubbles: true }));
  }
}
