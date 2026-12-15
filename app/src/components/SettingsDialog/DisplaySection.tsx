// Section Affichage des réglages (SET.DISPLAY.01, I18N.SWITCH.01) : langue (dont « Système »),
// thème (« Système » : préférence de l'interface), densité des tableaux, base par défaut de la vue
// Syntaxe (préférence) et chiffres hexadécimaux en majuscules (`ui.hex_uppercase`).
import type { Language, Theme } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import type { UiPrefs } from "../../store/prefs";
import { Check, Choice, Group } from "./controls";
import { editSettings, type SectionProps } from "./model";

export function DisplaySection({ draft: d, edit }: SectionProps): JSX.Element {
  const t = useT();
  const s = d.settings;
  const theme: Theme | "system" = d.prefs.themeFollowsSystem ? "system" : s.ui.theme;
  return (
    <>
      <Group title={t("set-grp-interface")}>
        <Choice<Language>
          label={t("set-language")}
          tip={t("set-language-tip")}
          value={s.ui.language}
          options={[
            { value: "system", label: t("set-lang-system") },
            { value: "fr", label: t("lang-fr") },
            { value: "en", label: t("lang-en") },
          ]}
          onChange={(language) => editSettings(edit, (x) => ({ ...x, ui: { ...x.ui, language } }))}
        />
        <Choice<Theme | "system">
          label={t("set-theme")}
          tip={t("set-theme-tip")}
          value={theme}
          options={[
            { value: "dark", label: t("set-theme-dark") },
            { value: "light", label: t("set-theme-light") },
            { value: "system", label: t("set-theme-system") },
          ]}
          onChange={(v) =>
            edit((x) =>
              v === "system"
                ? { ...x, prefs: { ...x.prefs, themeFollowsSystem: true } }
                : { ...x, prefs: { ...x.prefs, themeFollowsSystem: false }, settings: { ...x.settings, ui: { ...x.settings.ui, theme: v } } },
            )
          }
        />
        <Choice<UiPrefs["density"]>
          label={t("set-density")}
          tip={t("set-density-tip")}
          value={d.prefs.density}
          options={[
            { value: "compact", label: t("set-density-compact") },
            { value: "comfortable", label: t("set-density-comfortable") },
          ]}
          onChange={(density) => edit((x) => ({ ...x, prefs: { ...x.prefs, density } }))}
        />
      </Group>
      <Group title={t("set-grp-values")}>
        <Check
          label={t("set-syntax-hex")}
          tip={t("set-syntax-hex-tip")}
          checked={d.prefs.syntaxHex}
          onChange={(syntaxHex) => edit((x) => ({ ...x, prefs: { ...x.prefs, syntaxHex } }))}
        />
        <Check
          label={t("set-hex-upper")}
          tip={t("set-hex-upper-tip")}
          checked={s.ui.hex_uppercase}
          onChange={(hex_uppercase) => editSettings(edit, (x) => ({ ...x, ui: { ...x.ui, hex_uppercase } }))}
        />
      </Group>
    </>
  );
}
