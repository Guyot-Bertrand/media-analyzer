// Rendu WebGL2 d'une image rendue par le moteur (plans YUV 4:2:0 des quatre dispositions du
// contrat), repris du banc de M1 (`tools/transport-bench/src/gl.ts`) : agrandissement ou réduction
// au plus proche voisin vers toute la surface du canvas, matrice (BT.601, BT.709, BT.2020 à
// luminance non constante) et plage (limitée ou pleine) de l'image rendue, composantes
// masquables (Y masqué : valeur médiane ; U et V masqués : gris). Perte du contexte (pilote,
// mémoire du GPU) : signalée, puis ressources reconstruites à sa restauration. Les vignettes
// partagent un seul contexte (`createSharedRenderer` : canevas hors écran recopié dans le canevas
// 2D de chaque vignette) plutôt qu'un contexte par vignette (le navigateur en limite le nombre).
import type { PlaneDesc } from "@contract";
import { bitDepth, colorTransform, isSemiPlanar, isWide, type Planes, type ViewOptions } from "./pixels";

export interface FrameRenderer {
  /**
   * Dessine `p` sur tout le canvas, mis à la taille `target` (pixels du canvas). Les octets ne sont
   * renvoyés au GPU que si `p` change. Sans effet pendant une perte du contexte.
   */
  draw(p: Planes, o: ViewOptions, target: { width: number; height: number }): void;
  dispose(): void;
}

/** Perte et restauration du contexte WebGL2, signalées à l'appelant. */
export interface ContextEvents {
  lost(): void;
  /** Ressources reconstruites : l'image est à redessiner. */
  restored(): void;
}

/** WebGL2 absent ou refusé par le navigateur. */
export class WebGlUnavailable extends Error {
  constructor(detail: string) {
    super(`WebGL2 indisponible : ${detail}`);
    this.name = "WebGlUnavailable";
  }
}

const VS = `#version 300 es
in vec2 pos;
void main() { gl_Position = vec4(pos, 0.0, 1.0); }`;

// Chaque pixel du canvas lit le texel entier correspondant de la sortie rendue, sans filtrage.
const FS = `#version 300 es
precision highp float;
precision highp int;
precision highp usampler2D;
out vec4 color;
uniform usampler2D texY;
uniform usampler2D texU; // U, ou UV entrelacés (semi-planaire)
uniform usampler2D texV;
uniform int wide;        // 0 : 8 bits ; 1 : 10 bits de poids faible ; 2 : 10 bits de poids fort
uniform int semi;
uniform ivec2 canvasSize;
uniform ivec2 texSize;
uniform ivec2 chromaSize;
uniform bvec3 show;
// Matrice et plage de l'image (colorTransform de pixels.ts, référence rgbOfYuv) :
// range = (décalage de Y, échelle de Y, décalage de Cb/Cr, échelle de Cb/Cr), à l'échelle 8 bits ;
// coef = (Cr → R, Cb → G, Cr → G, Cb → B).
uniform vec4 range;
uniform vec4 coef;
// Valeur ramenée à l'échelle 8 bits.
float to8(uint v) {
  if (wide == 0) return float(v);
  if (wide == 1) return float(v) / 4.0;
  return float(v >> 6u) / 4.0;
}
void main() {
  ivec2 c = ivec2(gl_FragCoord.xy);
  c.y = canvasSize.y - 1 - c.y;
  ivec2 p = min(c * texSize / canvasSize, texSize - 1);
  ivec2 q = min(p / 2, chromaSize - 1);
  float y = to8(texelFetch(texY, p, 0).r);
  // Chroma : échantillon co-situé en haut à gauche (p / 2), comme le banc de M1.
  float u; float v;
  if (semi == 1) {
    uvec2 uv = texelFetch(texU, q, 0).rg;
    u = to8(uv.r); v = to8(uv.g);
  } else {
    u = to8(texelFetch(texU, q, 0).r);
    v = to8(texelFetch(texV, q, 0).r);
  }
  // Composante masquée : valeur médiane (luma moyenne, chroma neutre).
  if (!show.x) y = 128.0;
  if (!show.y) u = 128.0;
  if (!show.z) v = 128.0;
  float Y = (y - range.x) * range.y;
  float Cb = (u - range.z) * range.w;
  float Cr = (v - range.z) * range.w;
  color = vec4(clamp(vec3(Y + coef.x * Cr, Y + coef.y * Cb + coef.z * Cr, Y + coef.w * Cb), 0.0, 1.0), 1.0);
}`;

const UNIFORMS = [
  "texY",
  "texU",
  "texV",
  "wide",
  "semi",
  "canvasSize",
  "texSize",
  "chromaSize",
  "show",
  "range",
  "coef",
] as const;

/** Objets GPU d'un contexte (recréés à sa restauration). */
interface Resources {
  prog: WebGLProgram;
  shaders: WebGLShader[];
  tex: WebGLTexture[];
  buf: WebGLBuffer;
  loc: Record<(typeof UNIFORMS)[number], WebGLUniformLocation | null>;
}

/**
 * Dernier moteur de rendu créé sur chaque canevas. `dispose` ne perd le contexte
 * (`WEBGL_lose_context.loseContext`) qu'à la microtâche suivante, et seulement si aucun autre rendu
 * n'a été créé entre-temps sur le même canevas : sous StrictMode, React détache puis rattache le
 * même canevas dans le même commit ; perdre son contexte puis compter sur l'ordre de répartition de
 * `webglcontextlost` / `webglcontextrestored` (asynchrones) pour le nouveau rendu serait fragile.
 * Le nouveau rendu reprend donc le contexte vivant, et seul le dernier `dispose` le libère.
 */
const OWNER = new WeakMap<HTMLCanvasElement, GlRenderer>();

class GlRenderer implements FrameRenderer {
  private readonly gl: WebGL2RenderingContext;
  private res: Resources | null = null;
  /** Image dont les plans sont dans les textures. */
  private uploaded: Planes | null = null;
  private disposed = false;
  private readonly onLost = (e: Event): void => {
    // Sans `preventDefault`, le contexte ne serait jamais restauré.
    e.preventDefault();
    this.res = null;
    this.uploaded = null;
    if (!this.disposed) this.events?.lost();
  };
  private readonly onRestored = (): void => {
    if (this.disposed) return;
    this.res = this.init();
    this.uploaded = null;
    this.events?.restored();
  };

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly events?: ContextEvents,
  ) {
    const gl = canvas.getContext("webgl2", {
      preserveDrawingBuffer: true,
      antialias: false,
      alpha: false,
    });
    if (gl === null) throw new WebGlUnavailable("contexte refusé");
    this.gl = gl;
    OWNER.set(canvas, this);
    canvas.addEventListener("webglcontextlost", this.onLost);
    canvas.addEventListener("webglcontextrestored", this.onRestored);
    // Contexte déjà perdu (pilote) : ressources créées à sa restauration (`onRestored`).
    if (!gl.isContextLost()) this.res = this.init();
  }

  /** Vrai si le contexte est perdu (rien n'est dessiné). */
  isLost(): boolean {
    return this.res === null || this.gl.isContextLost();
  }

  private init(): Resources {
    const gl = this.gl;
    const shader = (type: number, src: string): WebGLShader => {
      const sh = gl.createShader(type);
      if (sh === null) throw new WebGlUnavailable("shader refusé");
      gl.shaderSource(sh, src);
      gl.compileShader(sh);
      if (gl.getShaderParameter(sh, gl.COMPILE_STATUS) !== true) {
        throw new WebGlUnavailable(gl.getShaderInfoLog(sh) ?? "compilation du shader");
      }
      return sh;
    };
    const shaders = [shader(gl.VERTEX_SHADER, VS), shader(gl.FRAGMENT_SHADER, FS)];
    const prog = gl.createProgram();
    for (const sh of shaders) gl.attachShader(prog, sh);
    gl.linkProgram(prog);
    if (gl.getProgramParameter(prog, gl.LINK_STATUS) !== true) {
      throw new WebGlUnavailable(gl.getProgramInfoLog(prog) ?? "édition des liens");
    }
    const tex = [0, 1, 2].map(() => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      return t;
    });
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const pos = gl.getAttribLocation(prog, "pos");
    gl.enableVertexAttribArray(pos);
    gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);
    gl.useProgram(prog);
    const loc = {} as Resources["loc"];
    for (const n of UNIFORMS) loc[n] = gl.getUniformLocation(prog, n);
    gl.uniform1i(loc.texY, 0);
    gl.uniform1i(loc.texU, 1);
    gl.uniform1i(loc.texV, 2);
    return { prog, shaders, tex, buf, loc };
  }

  private upload(res: Resources, unit: number, p: Planes, plane: PlaneDesc, comps: 1 | 2, wide: boolean): void {
    const gl = this.gl;
    const texel = comps * (wide ? 2 : 1);
    if (plane.stride % texel !== 0) throw new Error(`stride ${plane.stride} non multiple de ${texel}`);
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, res.tex[unit] ?? null);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.pixelStorei(gl.UNPACK_ROW_LENGTH, plane.stride / texel);
    const fmt = comps === 1 ? (wide ? gl.R16UI : gl.R8UI) : wide ? gl.RG16UI : gl.RG8UI;
    const ext = comps === 1 ? gl.RED_INTEGER : gl.RG_INTEGER;
    const type = wide ? gl.UNSIGNED_SHORT : gl.UNSIGNED_BYTE;
    let src: ArrayBufferView;
    if (!wide) {
      src = new Uint8Array(p.bytes, plane.offset, plane.len);
    } else if (plane.offset % 2 === 0) {
      src = new Uint16Array(p.bytes, plane.offset, plane.len >> 1);
    } else {
      // Plan 16 bits à un décalage impair : recopié pour l'alignement.
      src = new Uint16Array(p.bytes.slice(plane.offset, plane.offset + plane.len));
    }
    gl.texImage2D(gl.TEXTURE_2D, 0, fmt, plane.width, plane.height, 0, ext, type, src);
    gl.pixelStorei(gl.UNPACK_ROW_LENGTH, 0);
  }

  draw(p: Planes, o: ViewOptions, target: { width: number; height: number }): void {
    const res = this.res;
    if (res === null || this.gl.isContextLost()) return;
    const gl = this.gl;
    const d = p.descriptor;
    const wide = isWide(d.layout);
    const semi = isSemiPlanar(d.layout);
    const [py, pc, pv] = d.planes;
    if (py === undefined || pc === undefined || (!semi && pv === undefined)) {
      throw new Error(`plans manquants pour ${d.layout}`);
    }
    if (this.uploaded !== p) {
      this.upload(res, 0, p, py, 1, wide);
      this.upload(res, 1, p, pc, semi ? 2 : 1, wide);
      if (!semi && pv !== undefined) this.upload(res, 2, p, pv, 1, wide);
      this.uploaded = p;
    }
    const width = Math.max(1, Math.round(target.width));
    const height = Math.max(1, Math.round(target.height));
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    gl.viewport(0, 0, width, height);
    gl.useProgram(res.prog);
    const loc = res.loc;
    // Semi-planaire : texV n'est pas lue ; elle pointe sur l'unité de UV (texture valide).
    gl.uniform1i(loc.texV, semi ? 1 : 2);
    gl.uniform1i(loc.wide, !wide ? 0 : d.layout === "semi_planar10" ? 2 : 1);
    gl.uniform1i(loc.semi, semi ? 1 : 0);
    gl.uniform2i(loc.canvasSize, width, height);
    gl.uniform2i(loc.texSize, py.width, py.height);
    gl.uniform2i(loc.chromaSize, pc.width, pc.height);
    gl.uniform3i(loc.show, o.show.y ? 1 : 0, o.show.u ? 1 : 0, o.show.v ? 1 : 0);
    // Matrice et plage du descripteur (lues sur chaque image) : aucune lecture du moteur en plus.
    const color = colorTransform(d.matrix, d.full_range, bitDepth(d.layout));
    gl.uniform4fv(loc.range, color.range);
    gl.uniform4fv(loc.coef, color.coef);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  /** Libère les objets GPU, puis le contexte (`WEBGL_lose_context`, voir `OWNER`). */
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.canvas.removeEventListener("webglcontextlost", this.onLost);
    this.canvas.removeEventListener("webglcontextrestored", this.onRestored);
    const gl = this.gl;
    const res = this.res;
    if (res !== null && !gl.isContextLost()) {
      for (const t of res.tex) gl.deleteTexture(t);
      gl.deleteBuffer(res.buf);
      for (const sh of res.shaders) {
        gl.detachShader(res.prog, sh);
        gl.deleteShader(sh);
      }
      gl.deleteProgram(res.prog);
    }
    this.res = null;
    this.uploaded = null;
    const canvas = this.canvas;
    queueMicrotask(() => {
      if (OWNER.get(canvas) !== this || gl.isContextLost()) return;
      OWNER.delete(canvas);
      gl.getExtension("WEBGL_lose_context")?.loseContext();
    });
  }
}

/**
 * Moteur de rendu WebGL2 sur `canvas` ; `WebGlUnavailable` si le navigateur le refuse. `events` :
 * perte et restauration du contexte.
 */
export function createGlRenderer(canvas: HTMLCanvasElement, events?: ContextEvents): FrameRenderer {
  return new GlRenderer(canvas, events);
}

/** Rendu partagé des vignettes : un seul contexte WebGL2, recopié dans des canevas 2D. */
export interface SharedRenderer {
  /**
   * Dessine `p` dans `target` (canevas 2D mis à la taille `size`) ; faux si le contexte est perdu
   * (rien n'est dessiné : à redemander après `restored`).
   */
  drawInto(target: HTMLCanvasElement, p: Planes, o: ViewOptions, size: { width: number; height: number }): boolean;
  dispose(): void;
}

/** Un contexte WebGL2 sur un canevas hors document, pour toutes les vignettes. */
export function createSharedRenderer(events?: ContextEvents): SharedRenderer {
  const offscreen = document.createElement("canvas");
  let lost = false;
  const gl = new GlRenderer(offscreen, {
    lost: () => {
      lost = true;
      events?.lost();
    },
    restored: () => {
      lost = false;
      events?.restored();
    },
  });
  return {
    drawInto(target, p, o, size) {
      if (lost || gl.isLost()) return false;
      gl.draw(p, o, size);
      // Contexte perdu pendant le tracé : le canevas hors écran n'a rien de valide à recopier.
      if (gl.isLost()) return false;
      const ctx = target.getContext("2d");
      if (ctx === null) return false;
      if (target.width !== offscreen.width) target.width = offscreen.width;
      if (target.height !== offscreen.height) target.height = offscreen.height;
      ctx.imageSmoothingEnabled = false;
      ctx.drawImage(offscreen, 0, 0);
      return true;
    },
    dispose: () => gl.dispose(),
  };
}
