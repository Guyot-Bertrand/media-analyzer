// Bandeau d'un buffer estimé : le mot « Estimé », les hypothèses du calcul et ce qu'un creux veut dire. Toujours
// au-dessus de la courbe, panneau agrandi compris.
import type { Assumptions } from "@contract";
import type { JSX } from "react";
import { formatDecimal } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { TICKS_PER_S } from "./axis";
import { bitsText } from "./buffers";

/** `assumptions` : `null`, pas encore connues (contrôle en cours). */
export function EstimateBanner({ assumptions: a }: { assumptions: Assumptions | null }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const text =
    a === null
      ? t("timing-estimate-pending")
      : [
          t(a.declared ? "timing-estimate-declared" : "timing-estimate-level", { rate: `${bitsText(a.rate / 8, l)}/s`, size: bitsText(a.size / 8, l), delay: formatDecimal(a.start_delay / TICKS_PER_S, 1, l) }),
          ...(a.varies ? [t("timing-estimate-varies")] : []),
        ].join(" ");
  return (
    <Tooltip content={t("timing-estimate-tip")}>
      <div className="tm-estimate" role="note" tabIndex={0} data-testid="timing-estimate">
        <svg width="18" height="8" viewBox="0 0 18 8" aria-hidden="true">
          <line x1="1" y1="4" x2="17" y2="4" className="timing-line--estimate" strokeWidth="2" />
        </svg>
        <span>
          <span className="tm-strong">{t("timing-estimate-title")}</span> {text}
        </span>
      </div>
    </Tooltip>
  );
}
