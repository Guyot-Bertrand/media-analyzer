// Section Journaux des réglages (SET.LOG.01) : dossier de travail (`logs.work_dir`, appliqué au
// prochain fichier ouvert), sourdine après N occurrences (`report.mute_after`, décochée ⇒ 0),
// format d'export par défaut (`logs.export_format`). Les journaux persistants de la maquette
// (fichier journal, dossier des journaux, réouverture, messages d'information) n'existent pas dans
// le moteur depuis M2b (rapport en base de travail, supprimée à la fermeture) : montrés inactifs,
// marqués « bientôt » (point tranché par le contrôleur, docs/12-revue-m6a.md).
import type { ExportFormat } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Check, Choice, Group, NumberInput, SoonCheck, SoonChoice, SoonText } from "./controls";
import { setNumber, type SectionProps } from "./model";
import { WorkDirField } from "./WorkDirField";

export function LogsSection({ draft: d, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  return (
    <>
      <Group title={t("set-grp-journal")}>
        <SoonCheck label={t("set-log-file")} tip={t("set-log-file-tip")} testId="set-soon-log-file" />
        <SoonText label={t("set-log-dir")} tip={t("set-log-dir-tip")} testId="set-soon-log-dir" />
        <SoonChoice
          label={t("set-log-reopen")}
          tip={t("set-log-reopen-tip")}
          options={[t("set-log-reopen-overwrite"), t("set-log-reopen-version")]}
          testId="set-soon-log-reopen"
        />
        <SoonCheck label={t("set-log-info")} tip={t("set-log-info-tip")} testId="set-soon-log-info" />
      </Group>
      <Group title={t("set-grp-folders")}>
        <div className="set-row set-row-wide">
          <span className="set-row-label" aria-hidden="true">
            {t("set-work-dir")}
          </span>
          <WorkDirField value={d.workDir} onChange={(workDir) => edit((x) => ({ ...x, workDir }))} />
        </div>
        <p className="set-note">{t("set-work-dir-note")}</p>
      </Group>
      <Group title={t("set-grp-volume")}>
        <Check label={t("set-mute")} tip={t("set-mute-tip")} checked={d.muteOn} onChange={(muteOn) => edit((x) => ({ ...x, muteOn }))}>
          <NumberInput
            rowLabel={t("set-mute")}
            label={t("set-mute-n")}
            unit=""
            tip={t("set-mute-tip")}
            value={d.numbers.mute_after}
            invalid={invalid("mute_after")}
            disabled={!d.muteOn}
            onChange={(v) => setNumber(edit, "mute_after", v)}
          />
        </Check>
      </Group>
      <Group title={t("set-grp-export")}>
        <Choice<ExportFormat>
          label={t("set-export-format")}
          tip={t("set-export-format-tip")}
          value={d.exportFormat}
          options={[
            { value: "csv", label: t("export-dlg-format-csv") },
            { value: "text", label: t("export-dlg-format-text") },
          ]}
          onChange={(exportFormat) => edit((x) => ({ ...x, exportFormat }))}
        />
      </Group>
    </>
  );
}
