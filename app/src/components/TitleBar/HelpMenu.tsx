// Menu Aide : « Exporter un diagnostic… » (commande de la coque, aussi au menu Fichier), « Raccourcis clavier » et « À propos » ouvrent leur dialogue (rendu ici, sous le
// menu qui l'ouvre ; le focus revient au bouton du menu à la fermeture).
import { useState, type JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { AboutDialog } from "../AboutDialog/AboutDialog";
import { ShortcutsDialog } from "../ShortcutsDialog/ShortcutsDialog";
import { Menu, type MenuItem } from "./Menu";

export function HelpMenu({ diagnostic }: { diagnostic: MenuItem }): JSX.Element {
  const t = useT();
  const [dialog, setDialog] = useState<"shortcuts" | "about" | null>(null);
  return (
    <>
      <Menu
        label={t("menu-help")}
        tip={t("menu-help-tip")}
        items={[
          { id: "shortcuts", label: t("menu-help-shortcuts"), tip: t("menu-help-shortcuts-tip"), run: () => setDialog("shortcuts") },
          diagnostic,
          { id: "about", label: t("menu-help-about"), tip: t("menu-help-about-tip"), run: () => setDialog("about") },
        ]}
      />
      {dialog === "shortcuts" && <ShortcutsDialog onClose={() => setDialog(null)} />}
      {dialog === "about" && <AboutDialog onClose={() => setDialog(null)} />}
    </>
  );
}
