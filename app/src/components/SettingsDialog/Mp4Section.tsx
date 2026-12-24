// Section MP4 des réglages (M8c, MP4.DECL.05 ; sans maquette, Ruling 4) : tolérance des débits
// déclarés (`btrt`, `esds`) contre les débits mesurés (`mp4.bitrate_tolerance_pct`, 1 à 100 %,
// 10 par défaut). Lue à l'ouverture d'un fichier : un fichier déjà ouvert garde la tolérance de son
// ouverture (note sous le champ). Une valeur hors bornes est ramenée par le moteur
// (`settings-clamped`, montré par le dialogue).
import { BITRATE_TOLERANCE_PCT_MAX, BITRATE_TOLERANCE_PCT_MIN } from "@contract";
import { useId, type JSX } from "react";
import { Group, NumberInput } from "./controls";
import { setNumber, type SectionProps } from "./model";
import { useT } from "../../i18n/I18nProvider";

export function Mp4Section({ draft: d, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  const id = useId();
  const noteId = `${id}-rate-note`;
  return (
    <Group title={t("set-mp4-grp-rates")}>
      <div className="set-row">
        <span className="set-row-label">{t("set-mp4-bitrate-tol")}</span>
        <NumberInput
          rowLabel={t("set-mp4-bitrate-tol")}
          label=""
          unit={t("set-unit-pct")}
          tip={t("set-mp4-bitrate-tol-tip", { min: BITRATE_TOLERANCE_PCT_MIN, max: BITRATE_TOLERANCE_PCT_MAX })}
          value={d.numbers.bitrate_tolerance_pct}
          invalid={invalid("bitrate_tolerance_pct")}
          describedBy={noteId}
          onChange={(v) => setNumber(edit, "bitrate_tolerance_pct", v)}
        />
      </div>
      <p id={noteId} className="set-note" data-testid="set-mp4-bitrate-tol-note">
        {t("set-mp4-bitrate-tol-note")}
      </p>
    </Group>
  );
}
