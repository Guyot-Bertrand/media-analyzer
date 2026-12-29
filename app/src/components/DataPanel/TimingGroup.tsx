// Groupe « Timing de l'image » de l'onglet Transport du panneau Données (UI.TIMING.07) : horodatages en 90 kHz dans le
// repère continu du moteur, où arrivée, marge et DTS se comparent, ce que les messages des défauts ne donnent pas.
import type { PictureTiming } from "@contract";
import type { JSX } from "react";
import { formatDecimal, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { msText, whyText } from "../TimingView/format";
import { useTimingPicture } from "../TimingView/useTiming";
import { Group } from "./Group";
import { KeyValue } from "./KeyValue";

/** Ticks de 27 MHz par tick de 90 kHz. */
const TICKS_90K = 300;
/** Retard d'arrondi d'un horodatage (ticks) : la règle du moteur ne le compte pas comme une image en retard. */
const ROUNDING = 313;

/** Marge négative, et jugée : l'image arrive après son décodage. */
const isLate = (p: PictureTiming): boolean => p.margin !== null && p.margin < -ROUNDING && p.margin_reason === null;

export function TimingGroup({ session, video, decodeIdx }: { session: number; video: number; decodeIdx: number }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const { picture: p, pending } = useTimingPicture(session, video, decodeIdx, { delay: true });
  // Lignes toujours là : un pas d'image ne fait pas sauter le panneau.
  const of = (text: (p: PictureTiming) => string | null): string => (p === null ? (pending ? "…" : "—") : (text(p) ?? "—"));
  const stamp = (ticks: number | null): string | null => {
    if (ticks === null) return null;
    const v = Math.round(ticks / TICKS_90K);
    return `${formatInt(v, l)} · ${formatDecimal(v / 90_000, 3, l)}\u00a0s`;
  };
  const ms = (ticks: number): string => t("timing-ms", { v: msText(ticks, l) });
  const margin = of((x) => {
    const why = x.margin_reason === null ? null : whyText(x.margin_reason, t);
    if (x.margin === null) return why === null ? null : `— · ${why}`;
    return why === null ? ms(x.margin) : t("data-timing-unjudged", { v: ms(x.margin), why });
  });
  const late = p !== null && isLate(p);
  return (
    <Group id="timing" titleId="data-group-timing">
      <KeyValue keyId="data-timing-arrival" tipId="data-timing-arrival-tip" value={of((x) => stamp(x.arrival_last))} />
      <KeyValue
        keyId="data-timing-dts"
        tipId="data-timing-dts-tip"
        value={of((x) => {
          const dts = stamp(x.dts);
          return dts !== null && x.dts_derived ? t("data-timing-dts-derived", { v: dts }) : dts;
        })}
      />
      <KeyValue keyId="data-timing-pts" tipId="data-timing-pts-tip" value={of((x) => stamp(x.pts))} />
      <KeyValue
        keyId="data-timing-margin"
        tipId="data-timing-margin-tip"
        value={margin}
        {...(late ? { bad: true, lead: <Led state="err" size={12} label={t(LED_LABEL_IDS.err)} /> } : {})}
      />
      <KeyValue keyId="data-timing-pes" tipId="data-timing-pes-tip" value={of((x) => (x.pes === null ? null : formatInt(x.pes, l)))} />
      <KeyValue keyId="data-timing-size" tipId="data-timing-size-tip" value={of((x) => t("data-size-value", { n: formatInt(x.size, l) }))} />
      <KeyValue keyId="data-timing-delay" tipId="data-timing-delay-tip" value={of((x) => (x.eb_delay === null ? null : ms(x.eb_delay)))} />
    </Group>
  );
}
