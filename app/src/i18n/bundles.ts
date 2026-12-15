// Catalogues Fluent : textes de l'interface (`locales/*/ui.ftl`) et messages du moteur
// (`locales/*/engine.ftl`, partagés avec le moteur, qui en garde la complétude côté Rust).
import enEngine from "@locales/en/engine.ftl?raw";
import enUi from "@locales/en/ui.ftl?raw";
import frEngine from "@locales/fr/engine.ftl?raw";
import frUi from "@locales/fr/ui.ftl?raw";
import { FluentBundle, FluentResource, type FluentVariable } from "@fluent/bundle";
import type { RenderLocale, UiLocale } from "./locale";

/**
 * Transformations de la pseudo-langue (`./pseudo`), chargées à part (`import()` dans `main.tsx`,
 * seulement en développement et dans la construction `mock`) : jamais dans `dist/`.
 */
export interface PseudoKit {
  bracket: (text: string) => string;
  stretch: (text: string) => string;
}

let pseudoKit: PseudoKit | null = null;

/** Installe la pseudo-langue chargée ; à faire avant tout rendu en pseudo-langue. */
export function installPseudo(kit: PseudoKit): void {
  pseudoKit = kit;
}

const SOURCES: Record<UiLocale, { ui: string; engine: string }> = {
  fr: { ui: frUi, engine: frEngine },
  en: { ui: enUi, engine: enEngine },
};

/** Ressource `ui.ftl` d'une langue (lue une fois). */
const uiResources = new Map<UiLocale, FluentResource>();
export function uiResource(l: UiLocale): FluentResource {
  let r = uiResources.get(l);
  if (r === undefined) {
    r = new FluentResource(SOURCES[l].ui);
    uiResources.set(l, r);
  }
  return r;
}

/**
 * Catalogue de la pseudo-langue : le texte de chaque motif (hors placeables) est accentué et
 * allongé par `transform`, et chaque message formaté est encadré de ⟦…⟧ (une fois, au niveau du
 * message entier ; les messages référencés par un autre ne sont pas encadrés une seconde fois).
 */
class PseudoBundle extends FluentBundle {
  constructor(
    tag: string,
    private readonly kit: PseudoKit,
  ) {
    super(tag, { useIsolating: false, transform: kit.stretch });
  }

  override formatPattern(
    pattern: Parameters<FluentBundle["formatPattern"]>[0],
    args?: Record<string, FluentVariable> | null,
    errors?: Error[] | null,
  ): string {
    return this.kit.bracket(super.formatPattern(pattern, args, errors));
  }
}

function bundle(tag: string, source: string, pseudo: boolean): FluentBundle {
  // Pas de marques d'isolation bidirectionnelle : les deux langues s'écrivent de gauche à
  // droite, et le texte rendu reste comparable tel quel (tests, recherche).
  let b: FluentBundle;
  if (pseudo) {
    if (pseudoKit === null) throw new Error("pseudo-langue non chargée (installPseudo)");
    b = new PseudoBundle(tag, pseudoKit);
  } else {
    b = new FluentBundle(tag, { useIsolating: false });
  }
  const errors = b.addResource(new FluentResource(source));
  if (errors.length > 0 && import.meta.env.DEV) {
    console.error(`catalogue Fluent « ${tag} » fautif`, errors);
  }
  return b;
}

/**
 * Catalogues d'une langue de rendu, dans l'ordre de recherche : `ui.ftl`, puis `engine.ftl`.
 * La pseudo-langue transforme les catalogues français (formats de nombres français).
 */
export function makeBundles(locale: RenderLocale): FluentBundle[] {
  const pseudo = locale === "pseudo";
  const l: UiLocale = pseudo ? "fr" : locale;
  const { ui, engine } = SOURCES[l];
  return [bundle(l, ui, pseudo), bundle(l, engine, pseudo)];
}
