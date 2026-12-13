// Rendu WebGL2 d'une image rendue par le moteur (plans YUV 4:2:0 des quatre dispositions du
// contrat), repris du banc de M1 (`tools/transport-bench/src/gl.ts`) : agrandissement ou réduction
// au plus proche voisin vers toute la surface du canvas, BT.709 en plage limitée, composantes
// masquables (Y masqué : valeur médiane ; U et V masqués : gris). Le même moteur de rendu sert la
// vue Vidéo et les vignettes (dessin d'une image en petit : `target` réduit).
import type { PlaneDesc } from "@contract";
import { isSemiPlanar, isWide, type Planes, type ViewOptions } from "./pixels";

export interface FrameRenderer {
  /**
   * Dessine `p` sur tout le canvas, mis à la taille `target` (pixels du canvas). Les octets ne sont
   * renvoyés au GPU que si `p` change.
   */
  draw(p: Planes, o: ViewOptions, target: { width: number; height: number }): void;
  dispose(): void;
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
  // BT.709, plage limitée.
  float Y = (y - 16.0) / 219.0;
  float Cb = (u - 128.0) / 224.0;
  float Cr = (v - 128.0) / 224.0;
  color = vec4(clamp(vec3(Y + 1.5748 * Cr, Y - 0.1873 * Cb - 0.4681 * Cr, Y + 1.8556 * Cb), 0.0, 1.0), 1.0);
}`;

const UNIFORMS = ["texY", "texU", "texV", "wide", "semi", "canvasSize", "texSize", "chromaSize", "show"] as const;

class GlRenderer implements FrameRenderer {
  private readonly gl: WebGL2RenderingContext;
  private readonly prog: WebGLProgram;
  private readonly tex: WebGLTexture[];
  private readonly buf: WebGLBuffer;
  private readonly loc = {} as Record<(typeof UNIFORMS)[number], WebGLUniformLocation | null>;
  /** Image dont les plans sont dans les textures. */
  private uploaded: Planes | null = null;

  constructor(private readonly canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl2", {
      preserveDrawingBuffer: true,
      antialias: false,
      alpha: false,
    });
    if (gl === null) throw new WebGlUnavailable("contexte refusé");
    this.gl = gl;
    this.prog = this.link();
    this.tex = [0, 1, 2].map(() => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      return t;
    });
    this.buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const pos = gl.getAttribLocation(this.prog, "pos");
    gl.enableVertexAttribArray(pos);
    gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);
    gl.useProgram(this.prog);
    for (const n of UNIFORMS) this.loc[n] = gl.getUniformLocation(this.prog, n);
    gl.uniform1i(this.loc.texY, 0);
    gl.uniform1i(this.loc.texU, 1);
    gl.uniform1i(this.loc.texV, 2);
  }

  private link(): WebGLProgram {
    const gl = this.gl;
    const shader = (type: number, src: string): WebGLShader => {
      const s = gl.createShader(type);
      if (s === null) throw new WebGlUnavailable("shader refusé");
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (gl.getShaderParameter(s, gl.COMPILE_STATUS) !== true) {
        throw new WebGlUnavailable(gl.getShaderInfoLog(s) ?? "compilation du shader");
      }
      return s;
    };
    const p = gl.createProgram();
    gl.attachShader(p, shader(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, shader(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(p);
    if (gl.getProgramParameter(p, gl.LINK_STATUS) !== true) {
      throw new WebGlUnavailable(gl.getProgramInfoLog(p) ?? "édition des liens");
    }
    return p;
  }

  private upload(unit: number, p: Planes, plane: PlaneDesc, comps: 1 | 2, wide: boolean): void {
    const gl = this.gl;
    const texel = comps * (wide ? 2 : 1);
    if (plane.stride % texel !== 0) throw new Error(`stride ${plane.stride} non multiple de ${texel}`);
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, this.tex[unit] ?? null);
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
    const gl = this.gl;
    const d = p.descriptor;
    const wide = isWide(d.layout);
    const semi = isSemiPlanar(d.layout);
    const [py, pc, pv] = d.planes;
    if (py === undefined || pc === undefined || (!semi && pv === undefined)) {
      throw new Error(`plans manquants pour ${d.layout}`);
    }
    if (this.uploaded !== p) {
      this.upload(0, p, py, 1, wide);
      this.upload(1, p, pc, semi ? 2 : 1, wide);
      if (!semi && pv !== undefined) this.upload(2, p, pv, 1, wide);
      this.uploaded = p;
    }
    const width = Math.max(1, Math.round(target.width));
    const height = Math.max(1, Math.round(target.height));
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    gl.viewport(0, 0, width, height);
    gl.useProgram(this.prog);
    // Semi-planaire : texV n'est pas lue ; elle pointe sur l'unité de UV (texture valide).
    gl.uniform1i(this.loc.texV, semi ? 1 : 2);
    gl.uniform1i(this.loc.wide, !wide ? 0 : d.layout === "semi_planar10" ? 2 : 1);
    gl.uniform1i(this.loc.semi, semi ? 1 : 0);
    gl.uniform2i(this.loc.canvasSize, width, height);
    gl.uniform2i(this.loc.texSize, py.width, py.height);
    gl.uniform2i(this.loc.chromaSize, pc.width, pc.height);
    gl.uniform3i(this.loc.show, o.show.y ? 1 : 0, o.show.u ? 1 : 0, o.show.v ? 1 : 0);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  dispose(): void {
    const gl = this.gl;
    for (const t of this.tex) gl.deleteTexture(t);
    gl.deleteBuffer(this.buf);
    gl.deleteProgram(this.prog);
    this.uploaded = null;
  }
}

/** Moteur de rendu WebGL2 sur `canvas` ; `WebGlUnavailable` si le navigateur le refuse. */
export function createGlRenderer(canvas: HTMLCanvasElement): FrameRenderer {
  return new GlRenderer(canvas);
}
