// Image courante absente de l'index (vues Syntaxe et Données, `useFrameItem`) : pas encore indexée
// (dit avec ce que la vue montrera dès qu'elle le sera), ou indexation arrêtée avant elle (annulée
// ou en échec : elle ne le sera jamais dans cette session).
import type { JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { EmptyState } from "./EmptyState";

export function NotIndexedState({
  presIdx,
  missing,
  bodyId,
}: {
  presIdx: number;
  missing: "waiting" | "interrupted";
  /** Texte de la vue pour une image pas encore indexée. */
  bodyId: string;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const n = formatInt(presIdx, locale === "en" ? "en" : "fr");
  return missing === "interrupted" ? (
    <EmptyState led="warn" title={t("frame-index-stopped", { n })} body={t("frame-index-stopped-body")} />
  ) : (
    <EmptyState led="info" title={t("frame-not-indexed", { n })} body={t(bodyId)} />
  );
}
