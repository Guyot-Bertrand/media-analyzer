// Section Réseau des réglages (Reglages.dc.html, NET.HTTP.04, NET.TLS.01, NET.TLS.02) : délais de
// connexion et de lecture, reprises (bornes du contrat, ramenées par le moteur comme les autres
// nombres), fichier de CA (chemin saisi, dossiers et fichiers proposés par l'hôte), « Ignorer les
// erreurs de certificat » (jamais coché par défaut ni par « Tout cocher », avertissement en ligne
// quand il est coché). Valent pour la prochaine ouverture d'une URL (client HTTP reconstruit à
// chaque ouverture). « Ne pas mémoriser les identifiants dans les récents » (décoché par défaut,
// M8b Tâche 0b) est une préférence de l'interface (`UiPrefs.forgetUrlCredentials`, avec les
// récents), hors du contrat du moteur : cochée, `user:pass@` est retiré des URL récentes, chaîne de
// requête gardée.
import {
  CONNECT_TIMEOUT_MS_MAX,
  CONNECT_TIMEOUT_MS_MIN,
  READ_TIMEOUT_MS_MAX,
  READ_TIMEOUT_MS_MIN,
  RETRIES_MAX,
} from "@contract";
import { useId, type JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { Led } from "../Led/Led";
import { Check, Group, NumberInput } from "./controls";
import { editNetwork, networkOf, setNumber, type NumField, type SectionProps } from "./model";
import { WorkDirField, type PathFieldText } from "./WorkDirField";

const CA_TEXT: PathFieldText = {
  label: "set-net-ca",
  tip: "set-net-ca-tip",
  placeholder: "set-net-ca-placeholder",
  suggestions: "set-net-ca-suggestions",
};

export function NetworkSection({ draft: d, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const n = (v: number): string => formatInt(v, locale === "en" ? "en" : "fr");
  const id = useId();
  const net = networkOf(d.settings);
  const warnId = `${id}-warn`;
  const row = (field: NumField, label: string, tip: string, unit: string): JSX.Element => (
    <div className="set-row">
      <span className="set-row-label">{label}</span>
      <NumberInput
        rowLabel={label}
        label=""
        unit={unit}
        tip={tip}
        value={d.numbers[field]}
        invalid={invalid(field)}
        onChange={(v) => setNumber(edit, field, v)}
      />
    </div>
  );
  return (
    <>
      <Group title={t("set-net-grp-timeouts")}>
        {row(
          "connect_timeout_ms",
          t("set-net-connect"),
          t("set-net-connect-tip", { min: n(CONNECT_TIMEOUT_MS_MIN), max: n(CONNECT_TIMEOUT_MS_MAX) }),
          t("set-unit-ms"),
        )}
        {row("read_timeout_ms", t("set-net-read"), t("set-net-read-tip", { min: n(READ_TIMEOUT_MS_MIN), max: n(READ_TIMEOUT_MS_MAX) }), t("set-unit-ms"))}
        {row("retries", t("set-net-retries"), t("set-net-retries-tip", { max: n(RETRIES_MAX) }), "")}
      </Group>
      <Group title={t("set-net-grp-certs")}>
        <div className="set-row set-row-wide">
          <span className="set-row-label" aria-hidden="true">
            {t("set-net-ca")}
          </span>
          <WorkDirField
            mode="file"
            text={CA_TEXT}
            testId="set-net-ca"
            value={net.ca_file ?? ""}
            onChange={(ca_file) => editNetwork(edit, (x) => ({ ...x, ca_file }))}
          />
        </div>
        <Check
          label={t("set-net-insecure")}
          tip={t("set-net-insecure-tip")}
          checked={net.insecure_tls}
          testId="set-net-insecure"
          {...(net.insecure_tls ? { describedBy: warnId } : {})}
          onChange={(insecure_tls) => editNetwork(edit, (x) => ({ ...x, insecure_tls }))}
        />
        {net.insecure_tls && (
          <div id={warnId} role="alert" className="set-warn" data-testid="set-net-insecure-warn">
            <Led state="warn" size={12} label={t("led-warn")} />
            <span>{t("set-net-insecure-warn")}</span>
          </div>
        )}
      </Group>
      <Group title={t("set-net-grp-recent")}>
        <Check
          label={t("set-net-forget-credentials")}
          tip={t("set-net-forget-credentials-tip")}
          checked={d.prefs.forgetUrlCredentials}
          testId="set-net-forget-credentials"
          onChange={(forgetUrlCredentials) => edit((x) => ({ ...x, prefs: { ...x.prefs, forgetUrlCredentials } }))}
        />
      </Group>
    </>
  );
}
