// Bandeau d'un buffer estimé : le mot « Estimé », les hypothèses du calcul et ce qu'un creux veut dire. Toujours
// au-dessus de la courbe, panneau agrandi compris.
import type { Assumptions, InterpView } from "@contract";
import type { JSX } from "react";
import { formatDecimal } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useApp } from "../../store/context";
import { Tooltip } from "../Tooltip/Tooltip";
import { TICKS_PER_S } from "./axis";
import { bitsText } from "./buffers";

/** « High, 4.0 » : profil, niveau et palier au début du flux, là où l'estimation prend ses valeurs ; vide : pas lus. */
function useLevel(video: number, wanted: boolean): string {
  const msg = useMsg();
  const session = useApp((s) => s.sessionId);
  const seq = valueOf(useEngineQuery("frame_data", wanted && session !== null ? { session, video, decode_idx: 0 } : null))?.sequence;
  if (!wanted || seq == null || seq.level === null) return "";
  const read = (v: InterpView): string => (v.type === "name" ? v.name : msg(v.message));
  return [read(seq.profile), read(seq.level), ...(seq.tier === null ? [] : [`${read(seq.tier)} tier`])].join(", ");
}

/** `assumptions` : `null`, pas encore connues (contrôle en cours). */
export function EstimateBanner({ video, assumptions: a }: { video: number; assumptions: Assumptions | null }): JSX.Element {
  const t = useT();
  const level = useLevel(video, a !== null && !a.declared);
  const l = useLocale() === "en" ? "en" : "fr";
  const text =
    a === null
      ? t("timing-estimate-pending")
      : [
          t(a.declared ? "timing-estimate-declared" : level === "" ? "timing-estimate-level" : "timing-estimate-named", { level, rate: `${bitsText(a.rate / 8, l)}/s`, size: bitsText(a.size / 8, l), delay: formatDecimal(a.start_delay / TICKS_PER_S, 1, l) }),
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
