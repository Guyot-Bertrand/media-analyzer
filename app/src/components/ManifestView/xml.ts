// Coloration du XML d'un MPD (UI.DASH.MANIFEST.01), par automate : un caractère à la fois, sans
// expression rationnelle ni retour arrière (texte hostile, ligne de plusieurs mébioctets). Seules les
// lignes montrées sont découpées en morceaux ; pour savoir où elles commencent (dans une balise, une
// valeur, un commentaire ouverts plus haut), l'état est retenu au début de chaque ligne et tous les
// `STEP` caractères d'une ligne longue, au fur et à mesure des besoins. Les morceaux mis bout à bout
// rendent toujours le texte exact.

export type XmlKind = "tag" | "attr" | "punct" | "value" | "comment" | "text";

export interface XmlToken {
  text: string;
  kind: XmlKind;
}

/** Écart entre deux états retenus dans une ligne longue. */
const STEP = 4096;

// États, d'après ce qui précède le caractère lu.
const TEXT = 0;
/** Après « < ». */
const OPEN = 1;
/** Dans un nom de balise. */
const NAME = 2;
/** Dans une balise, après son nom. */
const TAG = 3;
/** Dans une valeur entre guillemets, entre apostrophes. */
const DOUBLE = 4;
const SINGLE = 5;
/**
 * Instruction de traitement : son nom, son contenu, une valeur entre guillemets (entre apostrophes :
 * `PI_SINGLE`) ; après un « ? » de chacun.
 */
const PI_NAME = 6;
const PI = 7;
const PI_VALUE = 8;
const PI_END = 9;
const PI_VALUE_END = 10;
/** Après « <! », puis « <!- » ; déclaration. */
const BANG = 11;
const BANG_DASH = 12;
const DECL = 13;
/** Commentaire ; après « - », « -- ». */
const COMMENT = 14;
const COMMENT_1 = 15;
const COMMENT_2 = 16;
/** Section CDATA ; après « ] », « ]] ». */
const CDATA = 17;
const CDATA_1 = 18;
const CDATA_2 = 19;
const PI_SINGLE = 20;
const PI_SINGLE_END = 21;
/** Après « <![ » : nom de la section, jusqu'au second « [ ». */
const CDATA_NAME = 22;

const LT = 60;
const GT = 62;
const SLASH = 47;
const QUESTION = 63;
const EXCLAMATION = 33;
const DASH = 45;
const OPEN_BRACKET = 91;
const CLOSE_BRACKET = 93;
const QUOTE = 34;
const APOSTROPHE = 39;
const EQUAL = 61;

const isSpace = (c: number): boolean => c === 32 || (c >= 9 && c <= 13);

/** État après le caractère `c`, lu dans l'état `s`. */
function next(s: number, c: number): number {
  switch (s) {
    case TEXT:
      return c === LT ? OPEN : TEXT;
    case OPEN:
      if (c === EXCLAMATION) return BANG;
      if (c === QUESTION) return PI_NAME;
      return c === GT ? TEXT : NAME;
    case NAME:
      if (c === GT) return TEXT;
      return c === SLASH || isSpace(c) ? TAG : NAME;
    case TAG:
      if (c === GT) return TEXT;
      if (c === QUOTE) return DOUBLE;
      return c === APOSTROPHE ? SINGLE : TAG;
    case DOUBLE:
      return c === QUOTE ? TAG : DOUBLE;
    case SINGLE:
      return c === APOSTROPHE ? TAG : SINGLE;
    case PI_NAME:
      if (c === QUESTION) return PI_END;
      return isSpace(c) ? PI : PI_NAME;
    case PI_END:
      if (c === GT) return TEXT;
      return next(PI, c);
    case PI:
      if (c === QUESTION) return PI_END;
      if (c === APOSTROPHE) return PI_SINGLE;
      return c === QUOTE ? PI_VALUE : PI;
    case PI_VALUE_END:
      if (c === GT) return TEXT;
      return next(PI_VALUE, c);
    case PI_VALUE:
      if (c === QUESTION) return PI_VALUE_END;
      return c === QUOTE ? PI : PI_VALUE;
    case PI_SINGLE_END:
      if (c === GT) return TEXT;
      return next(PI_SINGLE, c);
    case PI_SINGLE:
      if (c === QUESTION) return PI_SINGLE_END;
      return c === APOSTROPHE ? PI : PI_SINGLE;
    case BANG:
      if (c === DASH) return BANG_DASH;
      if (c === OPEN_BRACKET) return CDATA_NAME;
      return c === GT ? TEXT : DECL;
    case BANG_DASH:
      return c === DASH ? COMMENT : DECL;
    case DECL:
      return c === GT ? TEXT : DECL;
    case COMMENT:
      return c === DASH ? COMMENT_1 : COMMENT;
    case COMMENT_1:
      return c === DASH ? COMMENT_2 : COMMENT;
    case COMMENT_2:
      if (c === GT) return TEXT;
      return c === DASH ? COMMENT_2 : COMMENT;
    case CDATA_NAME:
      return c === OPEN_BRACKET ? CDATA : CDATA_NAME;
    case CDATA:
      return c === CLOSE_BRACKET ? CDATA_1 : CDATA;
    case CDATA_1:
      return c === CLOSE_BRACKET ? CDATA_2 : CDATA;
    default:
      if (c === GT) return TEXT;
      return c === CLOSE_BRACKET ? CDATA_2 : CDATA;
  }
}

/** Couleur du caractère `p` de `line`, lu dans l'état `s`. */
function kindOf(s: number, line: string, p: number): XmlKind {
  const c = line.charCodeAt(p);
  switch (s) {
    case TEXT:
      if (c !== LT) return "text";
      return line.charCodeAt(p + 1) === EXCLAMATION ? "comment" : "tag";
    case OPEN:
      return c === EXCLAMATION ? "comment" : "tag";
    case NAME:
    case PI_NAME:
      return isSpace(c) ? "text" : "tag";
    case TAG:
    case PI:
    case PI_END:
      if (isSpace(c)) return "text";
      if (c === GT || c === SLASH || c === QUESTION) return "tag";
      if (c === EQUAL) return "punct";
      return c === QUOTE || c === APOSTROPHE ? "value" : "attr";
    case DOUBLE:
    case SINGLE:
    case PI_VALUE:
    case PI_VALUE_END:
    case PI_SINGLE:
    case PI_SINGLE_END:
      return "value";
    // Contenu d'une section : du texte, sauf « ]]> » qui la ferme.
    case CDATA:
      return line.startsWith("]]>", p) ? "comment" : "text";
    case CDATA_1:
      return line.startsWith("]>", p) || line.startsWith("]]>", p) ? "comment" : "text";
    case CDATA_2:
      return c === GT || line.startsWith("]>", p) || line.startsWith("]]>", p) ? "comment" : "text";
    default:
      return "comment";
  }
}

function run(s: number, line: string, from: number, to: number): number {
  let state = s;
  for (let i = from; i < to; i++) state = next(state, line.charCodeAt(i));
  return state;
}

export class XmlLexer {
  /** État au début de chaque ligne, connu jusqu'à `known` (inclus). */
  private readonly starts: Uint8Array;
  private known = 0;
  /** État tous les `STEP` caractères d'une ligne longue. */
  private readonly inside = new Map<number, Uint8Array>();

  constructor(private readonly lines: readonly string[]) {
    this.starts = new Uint8Array(lines.length + 1);
  }

  /** Morceaux colorés des caractères `from` à `to` (exclu) de la ligne `i` (à partir de 0). */
  tokens(i: number, from: number, to: number): XmlToken[] {
    const line = this.lines[i] ?? "";
    const end = Math.min(to, line.length);
    const out: XmlToken[] = [];
    let state = this.stateAt(i, from);
    let start = from;
    let kind: XmlKind | null = null;
    for (let p = from; p < end; p++) {
      const c = line.charCodeAt(p);
      const k = kindOf(state, line, p);
      if (kind !== null && k !== kind) {
        out.push({ text: line.slice(start, p), kind });
        start = p;
      }
      kind = k;
      state = next(state, c);
    }
    if (kind !== null) out.push({ text: line.slice(start, end), kind });
    return out;
  }

  private stateAt(i: number, at: number): number {
    while (this.known < i) {
      const line = this.lines[this.known] ?? "";
      // Le saut de ligne compte comme un espace.
      this.starts[this.known + 1] = next(this.stateIn(this.known, line, line.length), 10);
      this.known++;
    }
    return this.stateIn(i, this.lines[i] ?? "", at);
  }

  /** État avant le caractère `at` de la ligne `i`, dont le début est connu. */
  private stateIn(i: number, line: string, at: number): number {
    const first = this.starts[i] ?? TEXT;
    if (at < STEP) return run(first, line, 0, at);
    let marks = this.inside.get(i);
    if (marks === undefined) {
      marks = new Uint8Array(Math.floor(line.length / STEP) + 1);
      marks[0] = first;
      for (let k = 1; k < marks.length; k++) marks[k] = run(marks[k - 1] ?? TEXT, line, (k - 1) * STEP, k * STEP);
      this.inside.set(i, marks);
    }
    const k = Math.floor(at / STEP);
    return run(marks[k] ?? TEXT, line, k * STEP, at);
  }
}
