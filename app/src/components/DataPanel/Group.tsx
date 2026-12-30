// Rubrique du panneau Données (DataPanel.dc.html) : titre (et « bientôt », ou un compte), échec de
// sa requête, lignes ; ligne d'attente d'une donnée pas encore arrivée.
import type { JSX, ReactNode } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";

/** Rubrique : titre (et « bientôt »), échec de sa requête, lignes. */
export function Group({
  id,
  titleId,
  title,
  soon = false,
  count,
  error = null,
  children,
}: {
  id: string;
  titleId: string;
  /** Titre déjà traduit, à la place de `titleId` (libellé qui porte un nombre). */
  title?: string;
  soon?: boolean;
  /** Nombre montré après le titre (événements actifs). */
  count?: string;
  error?: Failure | null;
  children?: ReactNode;
}): JSX.Element {
  const t = useT();
  const failureText = useFailureText();
  const heading = title ?? t(titleId);
  const failure = error === null ? null : failureText(error);
  return (
    <section className={`dp-group dp-group-${id}`} data-testid={`data-group-${id}`} aria-label={heading}>
      <div className="dp-group-head">
        <span>{heading}</span>
        {soon && (
          <span className="dp-soon" data-testid="data-soon">
            {t("data-soon")}
          </span>
        )}
        {count !== undefined && <span className="dp-count mono">{count}</span>}
        <div className="dp-group-line" />
      </div>
      {failure !== null && (
        <p className="dp-note dp-error" role="alert">
          {/* Un échec peut citer une URL (erreur réseau) : montrée entière, identifiants compris. */}
          {failure.detail === null ? failure.message : `${failure.message} ${failure.detail}`}
        </p>
      )}
      {children}
    </section>
  );
}

/** Ligne d'attente d'une rubrique dont la donnée n'est pas encore arrivée. */
export function Pending(): JSX.Element {
  const t = useT();
  return <p className="dp-note">{t("state-loading")}</p>;
}

