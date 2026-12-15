// États transverses d'une vue (Etats.dc.html, VideoView.dc.html) : chargement, erreur de requête
// affichée dans la vue (jamais en dialogue modal), état vide. LED à forme distincte, titre, texte,
// actions ; jamais de code système (UI.ERR.01).
import type { JSX, ReactNode } from "react";
import { EngineFailure, type TransportFailure } from "../../api/errors";
import { useMsg, useT } from "../../i18n/I18nProvider";
import { errorDetail, errorMessage } from "../../i18n/errors";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./EmptyState.css";

export type Failure = EngineFailure | TransportFailure;

/** Erreur du contrat ou échec du transport, tel que `errorMessage` le prend. */
export function failureOf(e: Failure): Parameters<typeof errorMessage>[0] {
  return e instanceof EngineFailure ? e.error : e;
}

/**
 * LED d'un échec : avertissement pour ce qui est une information sur le fichier ou un état
 * passager (format non pris en charge, image non décodable, donnée pas encore prête, connexion
 * au moteur perdue), erreur pour le reste.
 */
export function failureLed(e: Failure): LedState {
  if (!(e instanceof EngineFailure)) return e.kind === "disconnected" ? "warn" : "err";
  switch (e.error.type) {
    case "unsupported":
    case "not_decodable":
    case "not_ready":
    case "cancelled":
      return "warn";
    default:
      return "err";
  }
}

/** Texte d'un échec : message, et précision du moteur s'il y en a une. */
export function useFailureText(): (e: Failure) => { message: string; detail: string | null } {
  const t = useT();
  const msg = useMsg();
  return (e) => {
    const f = failureOf(e);
    const { id, args } = errorMessage(f);
    const detail = errorDetail(f);
    return { message: t(id, args), detail: detail === null ? null : msg(detail) };
  };
}

export function EmptyState({
  led,
  title,
  body,
  live,
  children,
}: {
  led: LedState;
  title: string;
  body?: string | null;
  /** `status` (annonce polie) ou `alert` (annonce immédiate). */
  live?: "status" | "alert";
  children?: ReactNode;
}): JSX.Element {
  const t = useT();
  return (
    <div className="empty-state" role={live}>
      <Led state={led} size={24} label={t(LED_LABEL_IDS[led])} />
      <span className="empty-state-title">{title}</span>
      {body != null && <span className="empty-state-body">{body}</span>}
      {children !== undefined && <div className="empty-state-actions">{children}</div>}
    </div>
  );
}

/** Chargement d'une vue (LED « en cours »). */
export function LoadingState({ label }: { label?: string }): JSX.Element {
  const t = useT();
  return <EmptyState led="run" title={label ?? t("state-loading")} live="status" />;
}

/** Erreur de la requête d'une vue, affichée sur place, avec « Réessayer » si possible. */
export function ViewError({ error, onRetry }: { error: Failure; onRetry?: () => void }): JSX.Element {
  const t = useT();
  const { message, detail } = useFailureText()(error);
  return (
    <EmptyState led={failureLed(error)} title={message} body={detail} live="alert">
      {onRetry !== undefined && (
        <Tooltip content={t("view-retry-tip")}>
          <button type="button" className="button button-secondary" onClick={onRetry}>
            {t("action-retry")}
          </button>
        </Tooltip>
      )}
    </EmptyState>
  );
}
