// Politique de sécurité du contenu et garde de navigation de la fenêtre, sur l'interface construite
// (`app/dist`) : `eval` refusé (CSP sans `unsafe-eval`), interface rendue sans violation de la CSP
// pour ses propres fichiers (styles et script module chargés), navigation vers une URL externe
// bloquée (la page reste sur l'origine de l'application et l'IPC répond toujours).
import { $, browser, expect } from "@wdio/globals";
import { guardConsole, invoke, until } from "./harness";

/** Origine de l'interface dans la fenêtre (Linux), `ma_desktop::APP_ORIGIN`. */
const APP_ORIGIN = "tauri://localhost";

describe("csp", () => {
  guardConsole();

  before(async () => {
    await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed(), 60_000);
  });

  it("the built ui renders under its csp without violation", async () => {
    // Aucun rapport de violation n'est gardé par WebKitGTK (pas de `ReportingObserver` des
    // violations de la CSP) et l'écouteur ne peut pas précéder le chargement : chaque fichier de
    // l'application est vérifié chargé, ce qu'un refus de la CSP empêcherait.
    const page = await browser.execute(async () => {
      await document.fonts.ready;
      const links = [...document.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')];
      const modules = [...document.querySelectorAll<HTMLScriptElement>('script[type="module"]')].map((s) => s.src);
      const fonts = [...document.fonts];
      return {
        origin: location.origin,
        stylesheets: links.map((l) => ({ href: l.href, loaded: l.sheet !== null && l.sheet.cssRules.length > 0 })),
        modules,
        accent: getComputedStyle(document.documentElement).getPropertyValue("--accent").trim(),
        fontsLoaded: fonts.filter((f) => f.status === "loaded").length,
        fontsFailed: fonts.filter((f) => f.status === "error").map((f) => f.family),
        resources: performance.getEntriesByType("resource").map((r) => r.name),
      };
    });
    expect(page.origin).toBe(APP_ORIGIN);
    // Feuilles de style de l'application chargées, jetons du thème appliqués.
    expect(page.stylesheets.length).toBeGreaterThan(0);
    for (const s of page.stylesheets) {
      expect(s.href.startsWith(`${APP_ORIGIN}/`)).toBe(true);
      expect(s.loaded).toBe(true);
    }
    expect(page.accent).not.toBe("");
    // Script module de l'application, servi par elle : l'écran d'accueil en est le rendu.
    expect(page.modules.length).toBeGreaterThan(0);
    for (const m of page.modules) expect(m.startsWith(`${APP_ORIGIN}/`)).toBe(true);
    // Polices (font-src 'self') : chargées, aucune en échec.
    expect(page.fontsFailed).toEqual([]);
    expect(page.fontsLoaded).toBeGreaterThan(0);
    // Rien d'ailleurs que l'application, l'IPC et frame:// n'a été demandé.
    for (const r of page.resources) expect(r).toMatch(/^(tauri:\/\/localhost\/|ipc:|http:\/\/ipc\.localhost\/|frame:|http:\/\/frame\.localhost\/|data:)/);
  });

  it("eval is refused in the window", async () => {
    const out = await browser.execute(async () => {
      const seen: string[] = [];
      document.addEventListener("securitypolicyviolation", (e) => seen.push(e.effectiveDirective));
      const attempt = (f: () => unknown): string => {
        try {
          f();
          return "allowed";
        } catch (e) {
          return e instanceof Error ? e.name : String(e);
        }
      };
      // Chaînes passées à eval et Function : aucune n'est exécutée.
      const viaEval = attempt(() => (0, eval)("1 + 1"));
      // eslint-disable-next-line @typescript-eslint/no-implied-eval, @typescript-eslint/no-unsafe-call -- c'est le refus de la CSP qui est vérifié
      const viaFunction = attempt(() => new Function("return 1")());
      // Événements de violation, émis après coup.
      await new Promise((r) => setTimeout(r, 200));
      return { viaEval, viaFunction, seen };
    });
    expect(out.viaEval).toBe("EvalError");
    expect(out.viaFunction).toBe("EvalError");
    // Refus dits par la CSP elle-même (directive des scripts).
    expect(out.seen).toEqual(["script-src", "script-src"]);
    // L'interface tourne toujours : l'IPC répond.
    expect((await invoke<{ mode: string }>("host_info")).mode).toBe("window");
  });

  it("navigation to an external url is blocked", async () => {
    await browser.execute(() => {
      (window as unknown as { __maMarker: number }).__maMarker = 42;
      setTimeout(() => {
        location.href = "https://example.invalid/";
      }, 0);
    });
    // Navigation refusée par la garde (`on_navigation`) : rien à attendre qu'un délai borné, au
    // bout duquel la page est la même (marqueur gardé), sur l'origine de l'application.
    await browser.pause(1_500);
    const after = await browser.execute(() => ({
      href: location.href,
      marker: (window as unknown as { __maMarker?: number }).__maMarker ?? null,
    }));
    expect(after.href.startsWith(`${APP_ORIGIN}/`)).toBe(true);
    expect(after.marker).toBe(42);
    expect((await invoke<{ mode: string }>("host_info")).mode).toBe("window");
    expect(await $('[data-testid="welcome"]').isDisplayed()).toBe(true);
  });
});
