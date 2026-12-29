// Choix du modèle de buffer, parmi ceux qui ont une courbe ; l'infobulle dit ce que le modèle montre, et pourquoi
// les autres manquent.
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { type BufferModel, applies, missingText, modelName, modelTip } from "./buffers";

export function ModelMenu({ models, shown, onChoose }: { models: readonly BufferModel[]; shown: BufferModel; onChoose: (key: string) => void }): JSX.Element {
  const t = useT();
  const missing = missingText(models, t);
  const usable = models.filter(applies);
  const tip = [modelTip(shown, t), ...(usable.length > 1 ? [t("timing-model-tip")] : []), ...(missing === "" ? [] : [t("timing-model-missing", { list: missing })])].join(" ");
  return (
    <Tooltip content={tip}>
      {usable.length > 1 ? (
        <select className="tm-select tm-model" data-testid="timing-model" aria-label={t("timing-model")} value={shown.key} onChange={(e) => onChoose(e.target.value)}>
          {usable.map((m) => (
            <option key={m.key} value={m.key}>
              {modelName(m, t)}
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
