// Section OTT des réglages (Reglages.dc.html) : « Reconstituer les segments non listés d'un direct »
// (`ott.reconstruct`, cochée par défaut, HLS.RECON.04) et tolérance de l'alignement des segments
// entre variantes (`ott.align_tolerance_ms`, 0 = automatique, HLS.CHECK.07 ; Ruling 21). Libellé et
// note distincts de l'alignement des pistes d'un programme sur une image (vue Vidéo). Les réglages
// de la maquette sans réglage du moteur (limite de sondage, ID3) ne sont pas montrés.
import { ALIGN_TOLERANCE_MS_MAX } from "@contract";
import { useId, type JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { Check, Group, NumberInput } from "./controls";
import { editOtt, ottOf, setNumber, type SectionProps } from "./model";

export function OttSection({ draft: d, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const id = useId();
  const ott = ottOf(d.settings);
  const noteId = `${id}-tol-note`;
  return (
    <>
      <Group title={t("set-ott-grp-recon")}>
        <Check
          label={t("set-ott-recon")}
          tip={t("set-ott-recon-tip")}
          checked={ott.reconstruct}
          testId="set-ott-recon"
          onChange={(reconstruct) => editOtt(edit, (x) => ({ ...x, reconstruct }))}
        />
      </Group>
      <Group title={t("set-ott-grp-align")}>
        <div className="set-row">
          <span className="set-row-label">{t("set-ott-tolerance")}</span>
          <NumberInput
            rowLabel={t("set-ott-tolerance")}
            label=""
            unit={t("set-unit-ms")}
            tip={t("set-ott-tolerance-tip", { max: formatInt(ALIGN_TOLERANCE_MS_MAX, locale === "en" ? "en" : "fr") })}
            value={d.numbers.align_tolerance_ms}
            invalid={invalid("align_tolerance_ms")}
            describedBy={noteId}
            onChange={(v) => setNumber(edit, "align_tolerance_ms", v)}
          />
        </div>
        <p id={noteId} className="set-note" data-testid="set-ott-tolerance-note">
          {t("set-ott-tolerance-note")}
        </p>
      </Group>
    </>
  );
}
