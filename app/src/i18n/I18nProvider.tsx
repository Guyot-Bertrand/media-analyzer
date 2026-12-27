// Fournisseur de traduction : catalogues Fluent de la langue de rendu, `useT` pour les textes de
// l'interface, `useMsg` pour les messages du moteur (`MsgRef`). Changer `locale` retraduit tout
// à chaud, sans nouvelle requête au moteur : les `MsgRef` sont des données, rendues à l'affichage.
import type { MsgRef, ParamValue } from "@contract";
import { FluentNumber, type FluentBundle, type FluentVariable } from "@fluent/bundle";
import { createContext, useCallback, useContext, useEffect, useMemo } from "react";
import type { JSX, ReactNode } from "react";
import { makeBundles } from "./bundles";
import type { RenderLocale } from "./locale";

interface I18n {
  locale: RenderLocale;
  bundles: FluentBundle[];
}

const I18nContext = createContext<I18n | null>(null);

/** Texte du message `id` dans le premier catalogue qui le porte ; l'identifiant s'il manque. */
export function translate(
  bundles: readonly FluentBundle[],
  id: string,
  args?: Record<string, FluentVariable>,
): string {
  for (const b of bundles) {
    const value = b.getMessage(id)?.value;
    if (value == null) continue;
    // Les fautes (variable absente…) laissent le texte lisible (`{$pid}`) : pas de levée.
    const text = b.formatPattern(value, args ?? null, []);
    if (text.trim() !== "") return text;
    if (import.meta.env.DEV) console.error(`message Fluent « ${id} » rendu vide`);
    return id;
  }
  return id;
}

/** Valeur Fluent d'un paramètre du moteur ; un PID s'écrit sans séparateur des milliers. */
function fluentValue(v: ParamValue): FluentVariable {
  switch (v.type) {
    case "pid":
      return new FluentNumber(v.value, { useGrouping: false });
    case "int":
    case "uint":
    case "text":
      return v.value;
  }
}

/** Fournit les catalogues de `locale` à l'arbre. */
export function I18nProvider({
  locale,
  children,
}: {
  locale: RenderLocale;
  children: ReactNode;
}): JSX.Element {
  const value = useMemo<I18n>(() => ({ locale, bundles: makeBundles(locale) }), [locale]);
  useEffect(() => {
    document.documentElement.lang = locale === "pseudo" ? "fr" : locale;
  }, [locale]);
  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

function useI18n(): I18n {
  const ctx = useContext(I18nContext);
  if (ctx === null) throw new Error("useT/useMsg hors d'un I18nProvider");
  return ctx;
}

/** Langue de rendu courante. */
export function useLocale(): RenderLocale {
  return useI18n().locale;
}

/** Traduction d'un texte de l'interface (`ui.ftl`, puis `engine.ftl`). */
export function useT(): (id: string, args?: Record<string, FluentVariable>) => string {
  const { bundles } = useI18n();
  return useCallback((id, args) => translate(bundles, id, args), [bundles]);
}

/** Rendu d'un message du moteur dans la langue courante. */
export function useMsg(): (m: MsgRef) => string {
  const { bundles } = useI18n();
  return useCallback(
    (m: MsgRef) =>
      translate(bundles, m.id, Object.fromEntries(m.params.map(([k, v]) => [k, fluentValue(v)]))),
    [bundles],
  );
}
