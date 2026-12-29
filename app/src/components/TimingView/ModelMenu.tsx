// Choix du modèle de buffer, parmi ceux qui ont une courbe ; l'infobulle dit ce que le modèle montre, et pourquoi
// les autres manquent. Un défaut d'un autre modèle que celui de l'écran se dit ici : la LED du panneau les compte tous.
import type { EpisodeView } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { type BufferModel, applies, faultyModels, missingText, modelName, modelTip } from "./buffers";

export function ModelMenu({ models, shown, episodes, onChoose }: { models: readonly BufferModel[]; shown: BufferModel; episodes: readonly EpisodeView[]; onChoose: (key: string) => void }): JSX.Element {
  const t = useT();
  const missing = missingText(models, t);
  const usable = models.filter(applies);
  const faulty = faultyModels(usable, shown, episodes);
  const elsewhere = faulty.map((m) => modelName(m, t)).join(", ");
  const tip = [modelTip(shown, t), ...(faulty.length > 0 ? [t("timing-model-faults", { n: faulty.length, list: elsewhere })] : []), ...(usable.length > 1 ? [t("timing-model-tip")] : []), ...(missing === "" ? [] : [t("timing-model-missing", { list: missing })])].join(" ");
  return (
    <Tooltip content={tip}>
      {usable.length > 1 ? (
        <select className="tm-select tm-model" data-testid="timing-model" aria-label={t("timing-model")} value={shown.key} onChange={(e) => onChoose(e.target.value)}>
          {usable.map((m) => (
            <option key={m.key} value={m.key}>
              {faulty.includes(m) ? t("timing-model-faulty", { name: modelName(m, t) }) : modelName(m, t)}
            </option>
          ))}
        </select>
      ) : (
        <span className="tm-help tm-model" data-testid="timing-model" tabIndex={0}>
          {modelName(shown, t)}
        </span>
      )}
    </Tooltip>
  );
}
