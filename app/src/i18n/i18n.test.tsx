import type { ApiError, MsgRef } from "@contract";
import frEngineSource from "@locales/fr/engine.ftl?raw";
import frUiSource from "@locales/fr/ui.ftl?raw";
import type { FluentBundle, FluentResource } from "@fluent/bundle";
import { render, screen } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { TransportFailure, type TransportFailureKind } from "../api/errors";
import { covers } from "../test/covers";
import { makeBundles, uiResource } from "./bundles";
import {
  API_ERROR_REASONS,
  API_ERROR_TYPES,
  TRANSPORT_FAILURE_KINDS,
  errorDetail,
  errorMessage,
} from "./errors";
import { formatBytes, formatDate, formatDecimal, formatIec, formatInt, formatRate } from "./format";
import { I18nProvider, useMsg, useT } from "./I18nProvider";
import { pseudoRequested, resolveLocale, systemLanguages } from "./locale";
import { pseudoize } from "./pseudo";
import { Term } from "./Term";

/** Variables citées par un motif Fluent (sélecteurs et variantes compris). */
function patternVars(p: unknown, out: Set<string>): void {
  if (Array.isArray(p)) {
    for (const e of p) patternVars(e, out);
  } else if (typeof p === "object" && p !== null) {
    const e = p as { type?: string; name?: string } & Record<string, unknown>;
    if (e.type === "var" && typeof e.name === "string") out.add(e.name);
    for (const v of Object.values(e)) if (typeof v === "object") patternVars(v, out);
  }
}

/** Identifiant (et attributs) → variables, pour chaque message d'une ressource. */
function signature(res: FluentResource): Map<string, string> {
  const sig = new Map<string, string>();
  for (const m of res.body) {
    const vars = new Set<string>();
    patternVars(m.value, vars);
    for (const a of Object.values(m.attributes)) patternVars(a, vars);
    const attrs = Object.keys(m.attributes).sort().join(",");
    sig.set(m.id, `${[...vars].sort().join(",")}|${attrs}`);
  }
  return sig;
}

function format(bundles: FluentBundle[], id: string, args?: Record<string, string | number>) {
  for (const b of bundles) {
    const m = b.getMessage(id);
    if (m?.value != null) return b.formatPattern(m.value, args ?? null, []);
  }
  return null;
}

function ShowMsg({ m }: { m: MsgRef }) {
  const msg = useMsg();
  return <p data-testid="msg">{msg(m)}</p>;
}

function ShowT({ id, args }: { id: string; args?: Record<string, string | number> }) {
  const t = useT();
  return <p data-testid="t">{t(id, args)}</p>;
}

describe("catalogs", () => {
  test("ui catalogs have the same keys and variables", () => {
    const fr = signature(uiResource("fr"));
    const en = signature(uiResource("en"));
    expect(fr.size).toBeGreaterThan(0);
    expect([...en.entries()].sort()).toEqual([...fr.entries()].sort());
  });

  test("ui catalogs load without errors and do not reuse engine ids", () => {
    for (const l of ["fr", "en"] as const) {
      const [ui, engine] = makeBundles(l);
      expect(ui).toBeDefined();
      expect(engine).toBeDefined();
      for (const m of uiResource(l).body) {
        expect(engine?.hasMessage(m.id), m.id).toBe(false);
      }
    }
  });

  test("pseudo locale transforms every ui message", () => {
    const fr = makeBundles("fr");
    const pseudo = makeBundles("pseudo");
    for (const m of uiResource("fr").body) {
      const vars = new Set<string>();
      patternVars(m.value, vars);
      const args = Object.fromEntries([...vars].map((v) => [v, 7]));
      const p = format(pseudo, m.id, args);
      expect(p, m.id).not.toBeNull();
      expect(p, m.id).not.toBe(format(fr, m.id, args));
      expect(p, m.id).toContain("⟦");
    }
  });

  test("pseudoize accents, lengthens and keeps placeables", () => {
    const out = pseudoize("Image { $frame } inconnue");
    expect(out.startsWith("⟦")).toBe(true);
    expect(out.endsWith("⟧")).toBe(true);
    expect(out).toContain("{ $frame }");
    expect(out.replace("{ $frame }", "")).not.toMatch(/[aeiou]/);
    expect(out.length).toBeGreaterThanOrEqual(Math.ceil("Image  inconnue".length * 1.3) + 9);
  });
  test("every selector variant of the ui catalogs renders", () => {
    type Select = { type: "select"; selector: { type: string; name?: string }; variants: { key: { value: string | number } }[] };
    const selects = (p: unknown, out: Select[]): void => {
      if (Array.isArray(p)) {
        for (const e of p) selects(e, out);
      } else if (typeof p === "object" && p !== null) {
        const e = p as Record<string, unknown>;
        if (e["type"] === "select") out.push(e as unknown as Select);
        for (const v of Object.values(e)) if (typeof v === "object") selects(v, out);
      }
    };
    for (const l of ["fr", "en"] as const) {
      const [ui] = makeBundles(l);
      for (const m of uiResource(l).body) {
        const found: Select[] = [];
        selects(m.value, found);
        const vars = new Set<string>();
        patternVars(m.value, vars);
        for (const sel of found) {
          const name = sel.selector.name;
          expect(sel.selector.type, m.id).toBe("var");
          if (name === undefined) continue;
          const texts = new Set<string>();
          for (const v of sel.variants) {
            const args = { ...Object.fromEntries([...vars].map((x) => [x, 7])), [name]: v.key.value };
            const errors: Error[] = [];
            const pattern = ui?.getMessage(m.id)?.value;
            expect(pattern, m.id).toBeDefined();
            texts.add(ui?.formatPattern(pattern ?? "", args, errors) ?? "");
            expect(errors, `${m.id} [${String(v.key.value)}]`).toEqual([]);
          }
          // Chaque variante rend son propre texte.
          expect(texts.size, m.id).toBe(sel.variants.length);
        }
      }
    }
  });

  test("french catalogs use non-breaking spaces", () => {
    // Espace simple interdite avant « : ; ? ! » et le guillemet fermant, ou après l'ouvrant
    // (U+00A0 avant « : » et dans les guillemets, U+202F avant « ; ? ! »).
    const bad = / [:;?!\u00bb]|\u00ab /;
    const faults: string[] = [];
    for (const [name, source] of [
      ["ui.ftl", frUiSource],
      ["engine.ftl", frEngineSource],
    ] as const) {
      source.split("\n").forEach((line, i) => {
        if (!line.trimStart().startsWith("#") && bad.test(line)) faults.push(`${name}:${i + 1}: ${line}`);
      });
    }
    expect(faults).toEqual([]);
  });
});

describe("locale", () => {
  test("language follows the system then falls back to french", () => {
    covers("I18N.LANG.01");
    expect(resolveLocale("system", ["en-US"])).toBe("en");
    expect(resolveLocale("system", ["de-DE"])).toBe("fr");
    expect(resolveLocale("system", ["fr-FR", "en-US"])).toBe("fr");
    expect(resolveLocale("system", [])).toBe("fr");
    expect(resolveLocale("en", ["fr-FR"])).toBe("en");
    expect(resolveLocale("fr", ["en-GB"])).toBe("fr");
  });

  test("system locale of the window is read as a language tag, c and empty meaning none", () => {
    covers("I18N.LANG.01");
    expect(systemLanguages("de_DE.UTF-8")).toEqual(["de-DE"]);
    expect(systemLanguages("en_US.UTF-8")).toEqual(["en-US"]);
    expect(systemLanguages("en_GB.ISO-8859-1@euro")).toEqual(["en-GB"]);
    expect(systemLanguages("fr")).toEqual(["fr"]);
    expect(systemLanguages("sr_RS@latin")).toEqual(["sr-RS"]);
    for (const none of ["", "C", "POSIX", "C.UTF-8", "C.utf8", "  "]) expect(systemLanguages(none)).toEqual([]);
    // Langue du système de la fenêtre : C ou vide ⇒ français, anglais seulement s'il est dit.
    expect(resolveLocale("system", systemLanguages("C"))).toBe("fr");
    expect(resolveLocale("system", systemLanguages("de_DE.UTF-8"))).toBe("fr");
    expect(resolveLocale("system", systemLanguages("en_US.UTF-8"))).toBe("en");
  });

  test("pseudo locale is requested by the url only in development and mock builds", () => {
    expect(pseudoRequested("?pseudo=1", { DEV: true, MODE: "development" })).toBe(true);
    expect(pseudoRequested("?mock=1&pseudo=1", { DEV: false, MODE: "mock" })).toBe(true);
    expect(pseudoRequested("?pseudo=1", { DEV: false, MODE: "production" })).toBe(false);
    expect(pseudoRequested("", { DEV: true, MODE: "development" })).toBe(false);
  });
});

describe("formats", () => {
  test("numbers and rates follow the language", () => {
    covers("I18N.FORMAT.01");
    expect(formatInt(4016901624, "fr").replace(/\u202f/g, " ")).toBe("4 016 901 624");
    expect(formatInt(4016901624, "en")).toBe("4,016,901,624");
    expect(formatRate(22.4e6, "fr")).toBe("22,4 Mbit/s");
    expect(formatRate(22.4e6, "en")).toBe("22.4 Mbit/s");
  });

  test("decimals, sizes, rate units and dates follow the language", () => {
    expect(formatDecimal(25, 2, "fr")).toBe("25,00");
    expect(formatDecimal(0.5, 1, "en")).toBe("0.5");
    expect(formatBytes(4318467072, "fr")).toBe("4,02 Go");
    expect(formatBytes(4318467072, "en")).toBe("4.02 GB");
    expect(formatBytes(612 * 1024 * 1024, "fr")).toBe("612 Mo");
    expect(formatBytes(188, "fr")).toBe("188 o");
    expect(formatBytes(188, "en")).toBe("188 B");
    expect(formatRate(640e3, "en")).toBe("640.0 kbit/s");
    expect(formatRate(900, "fr")).toBe("900 bit/s");
  });

  test("workspace sizes are in Mio or Gio, non-breaking space before the unit", () => {
    covers("UI.SET.01", "WORK.MAX.01");
    const MIB = 1024 * 1024;
    expect(formatIec(Math.round(3.8 * 1024 * MIB), "fr")).toBe("3,8\u00a0Gio");
    expect(formatIec(20 * 1024 * MIB, "fr")).toBe("20\u00a0Gio");
    expect(formatIec(20 * 1024 * MIB, "en")).toBe("20\u00a0GiB");
    expect(formatIec(612 * MIB, "fr")).toBe("612\u00a0Mio");
    expect(formatIec(MIB / 4, "en")).toBe("0.25\u00a0MiB");
    expect(formatIec(0, "fr")).toBe("0\u00a0Mio");
    // Gio dès que l'arrondi atteint 1 024 Mio ; Tio jamais (1 Tio = 1 024 Gio).
    expect(formatIec(1023.9 * MIB, "fr")).toBe("1\u00a0Gio");
    expect(formatIec(1024 * 1024 * MIB, "fr").replace(/\u202f/g, " ")).toBe("1 024\u00a0Gio");
  });

  test("sizes and rates change unit after rounding", () => {
    expect(formatBytes(1023, "en")).toBe("1,023 B");
    expect(formatBytes(1023.6, "en")).toBe("1.00 KB");
    expect(formatBytes(1048575, "fr")).toBe("1,00 Mo");
    expect(formatBytes(9.996 * 1024, "en")).toBe("10.0 KB");
    expect(formatBytes(99.97 * 1024, "en")).toBe("100 KB");
    expect(formatRate(999.6, "en")).toBe("1.0 kbit/s");
    expect(formatRate(999960, "fr")).toBe("1,0 Mbit/s");
    expect(formatRate(999940, "en")).toBe("999.9 kbit/s");
    const ms = new Date(2026, 11, 13, 14, 5).getTime();
    expect(formatDate(ms, "fr")).toBe("13/12/2026 14:05");
    expect(formatDate(ms, "en")).toBe("12/13/2026, 14:05");
  });
});

describe("rendering", () => {
  test("engine messages switch language without a new request", () => {
    covers("I18N.SWITCH.01");
    const m: MsgRef = {
      id: "ts-cc-gap",
      params: [
        ["pid", { type: "pid", value: 4097 }],
        ["expected", { type: "uint", value: 7 }],
        ["got", { type: "uint", value: 9 }],
      ],
    };
    const { rerender } = render(
      <I18nProvider locale="fr">
        <ShowMsg m={m} />
      </I18nProvider>,
    );
    expect(screen.getByTestId("msg")).toHaveTextContent(
      "Rupture du compteur de continuité sur le PID 4097 : attendu 7, reçu 9.",
    );
    rerender(
      <I18nProvider locale="en">
        <ShowMsg m={m} />
      </I18nProvider>,
    );
    expect(screen.getByTestId("msg").textContent).toMatch(/^Continuity counter .*4097.*7.*9/);
  });

  test("unknown ids render as themselves and numbers follow the language", () => {
    const { rerender } = render(
      <I18nProvider locale="fr">
        <ShowT id="no-such-id" />
      </I18nProvider>,
    );
    expect(screen.getByTestId("t")).toHaveTextContent("no-such-id");
    rerender(
      <I18nProvider locale="en">
        <ShowT id="err-unknown-video" args={{ video: 12345 }} />
      </I18nProvider>,
    );
    expect(screen.getByTestId("t")).toHaveTextContent("Unknown video track 12,345.");
  });

  test("normative terms are shown untranslated with a translated tooltip", () => {
    covers("I18N.TERMS.01");
    render(
      <I18nProvider locale="fr">
        <Term name="pic_order_cnt_lsb" tipId="term-pic_order_cnt_lsb" />
        <Term name="Continuity_count_error" tipId="term-Continuity_count_error" />
      </I18nProvider>,
    );
    const poc = screen.getByText("pic_order_cnt_lsb");
    expect(poc.textContent).toBe("pic_order_cnt_lsb");
    // Infobulle commune (`Tooltip`, texte porté par `data-tip`), jamais le `title` natif.
    expect(poc.getAttribute("title")).toBeNull();
    expect(poc.getAttribute("data-tip")).toMatch(/ordre de présentation/);
    const cc = screen.getByText("Continuity_count_error");
    expect(cc.getAttribute("data-tip")).toMatch(/compteur de continuité/i);
  });

  test("normative terms stay untransformed in pseudo locale", () => {
    render(
      <I18nProvider locale="pseudo">
        <Term name="pic_order_cnt_lsb" tipId="term-pic_order_cnt_lsb" />
      </I18nProvider>,
    );
    const poc = screen.getByText("pic_order_cnt_lsb");
    expect(poc.getAttribute("data-tip")).toContain("⟦");
  });
});

describe("errors", () => {
  test("api errors never show system codes", () => {
    const fr = makeBundles("fr");
    const en = makeBundles("en");
    const failures = TRANSPORT_FAILURE_KINDS.map(
      (k) => new TransportFailure(k, "open(): EACCES (os error 13) errno 13"),
    );
    const message: MsgRef = { id: "decode-failed", params: [] };
    const apiErrors: ApiError[] = [
      { type: "no_session" },
      { type: "session_closed", session: 3 },
      ...API_ERROR_REASONS.not_ready.map((reason): ApiError => ({ type: "not_ready", reason })),
      { type: "unknown_video", video: 2 },
      { type: "unknown_frame", video: 0, frame: { order: "pres", pres_idx: 12452 } },
      { type: "unknown_frame", video: 0, frame: { order: "decode", decode_idx: 12450 } },
      { type: "unknown_job", job: 41 },
      { type: "invalid_request", field: "pres_idx" },
      { type: "cancelled" },
      ...API_ERROR_REASONS.io.map((kind): ApiError => ({ type: "io", kind })),
      ...API_ERROR_REASONS.not_decodable.map((reason): ApiError => ({ type: "not_decodable", reason })),
      { type: "decode", message },
      ...API_ERROR_REASONS.unsupported.map((reason): ApiError => ({ type: "unsupported", reason })),
      { type: "workspace", message },
      { type: "settings_changed" },
      { type: "internal", message },
      { type: "init_incompatible", message },
      { type: "download", message },
      { type: "manifest", message },
    ];
    // Chaque type d'`ApiError` du contrat est représenté (table exhaustive de `errors.ts`), et
    // chaque raison des types qui en portent une.
    expect(new Set(apiErrors.map((e) => e.type))).toEqual(new Set(API_ERROR_TYPES));
    const reasonOf = (e: ApiError): string | null =>
      "reason" in e ? e.reason : "kind" in e ? e.kind : null;
    for (const [type, reasons] of Object.entries(API_ERROR_REASONS)) {
      const seen = apiErrors.filter((e) => e.type === type).map(reasonOf);
      expect(new Set(seen), type).toEqual(new Set(reasons));
    }
    const all: (ApiError | TransportFailure)[] = [...apiErrors, ...failures];
    for (const bundles of [fr, en]) {
      const texts = new Set<string>();
      for (const e of all) {
        const { id, args } = errorMessage(e);
        expect(id).toMatch(/^err-/);
        const text = format(bundles.slice(0, 1), id, args);
        expect(text, id).not.toBeNull();
        expect(text, id).not.toMatch(/errno|os error|EACCES|\{/i);
        texts.add(text ?? "");
      }
      // Un texte distinct par erreur (ordres de présentation et de décodage compris).
      expect(texts.size).toBe(all.length);
    }
  });

  test("a missing reference names the lost picture", () => {
    const { id, args } = errorMessage({ type: "not_decodable", reason: "missing_reference", missing: 45 });
    for (const lang of ["fr", "en"] as const) {
      expect(format(makeBundles(lang).slice(0, 1), id, args), lang).toContain("45");
    }
    // La dépendance est possible, pas démontrée.
    expect(format(makeBundles("fr").slice(0, 1), id, args)).toContain("peut dépendre");
    expect(format(makeBundles("en").slice(0, 1), id, args)).toContain("may depend");
  });

  test("a start that was not read is not said to be lost", () => {
    // La même raison couvre un début reçu avant la PMT.
    const { id, args } = errorMessage({ type: "not_decodable", reason: "start_lost" });
    expect(format(makeBundles("fr").slice(0, 1), id, args)).not.toContain("perdu");
    expect(format(makeBundles("en").slice(0, 1), id, args)).not.toContain("lost");
  });

  test("unknown transport kinds and engine details map to generic messages", () => {
    const odd = new TransportFailure("weird" as TransportFailureKind, "EPIPE");
    expect(errorMessage(odd).id).toBe("err-transport-other");
    // Valeurs hors contrat reçues à l'exécution : message générique de leur famille.
    const future = [
      { type: "not_ready", reason: "later" },
      { type: "io", kind: "later" },
      { type: "not_decodable", reason: "later" },
      { type: "unsupported", reason: "later" },
      { type: "later" },
    ] as unknown as ApiError[];
    const fr = makeBundles("fr");
    for (const e of [odd, ...future]) {
      const { id } = errorMessage(e);
      expect(fr[0]?.hasMessage(id), id).toBe(true);
    }
    const message: MsgRef = { id: "store-workdir-unsafe", params: [] };
    expect(errorDetail({ type: "workspace", message })).toBe(message);
    expect(errorDetail({ type: "no_session" })).toBeNull();
    expect(errorDetail(new TransportFailure("disconnected", "x"))).toBeNull();
  });
});
