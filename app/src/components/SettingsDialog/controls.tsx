// Contrôles du dialogue des réglages (Reglages.dc.html) : choix exclusif, case à cocher (numéro
// d'indicateur, champ joint), champ numérique, groupe titré ; réglages « bientôt » (de la maquette,
// sans réglage du moteur derrière), montrés inactifs.
import { useId, type JSX, type ReactNode } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";

/** Choix exclusif : boutons radio natifs (un seul arrêt de tabulation, flèches). */
export function Choice<T extends string>({
  label,
  tip,
  value,
  options,
  onChange,
}: {
  label: string;
  tip: string;
  value: T;
  options: { value: T; label: string }[];
  onChange: (v: T) => void;
}): JSX.Element {
  const name = useId();
  return (
    <div className="set-row">
      <span className="set-row-label" aria-hidden="true">
        {label}
      </span>
      <div role="radiogroup" aria-label={label} className="set-choice">
        {options.map((o) => (
          <label key={o.value} className={o.value === value ? "set-choice-b is-on" : "set-choice-b"}>
            <Tooltip content={tip}>
              <input
                type="radio"
                name={name}
                value={o.value}
                checked={o.value === value}
                onChange={() => onChange(o.value)}
              />
            </Tooltip>
            {o.label}
          </label>
        ))}
      </div>
    </div>
  );
}

/** Case à cocher, avec un numéro d'indicateur et un champ éventuels. */
export function Check({
  label,
  tip,
  checked,
  onChange,
  num,
  term = false,
  testId,
  children,
}: {
  label: string;
  tip: string;
  checked: boolean;
  onChange: (v: boolean) => void;
  num?: string;
  /** Libellé normatif, jamais traduit. */
  term?: boolean;
  testId?: string;
  children?: ReactNode;
}): JSX.Element {
  return (
    <div className="set-row">
      <label className={checked ? "set-check" : "set-check is-off"}>
        <Tooltip content={tip}>
          <input type="checkbox" checked={checked} data-testid={testId} onChange={(e) => onChange(e.currentTarget.checked)} />
        </Tooltip>
        {/* Numéro de l'indicateur dans la norme (TR 101 290) : jamais traduit. */}
        {num !== undefined && (
          <span className="set-num mono" translate="no">
            {num}
          </span>
        )}
        {term ? (
          <span lang="en" translate="no">
            {label}
          </span>
        ) : (
          <span>{label}</span>
        )}
      </label>
      {children}
    </div>
  );
}

/** Champ numérique (libellé court, unité), invalide signalé. */
export function NumberInput({
  rowLabel,
  label,
  unit,
  tip,
  value,
  invalid,
  disabled = false,
  onChange,
}: {
  rowLabel: string;
  label: string;
  unit: string;
  tip: string;
  value: string;
  invalid: boolean;
  disabled?: boolean;
  onChange: (v: string) => void;
}): JSX.Element {
  const t = useT();
  return (
    <span className="set-field">
      {label !== "" && <span aria-hidden="true">{label}</span>}
      <Tooltip content={invalid ? `${tip} — ${t("set-num-invalid")}` : tip}>
        <input
          type="text"
          inputMode="numeric"
          className="set-input mono"
          aria-label={label === "" ? rowLabel : `${rowLabel} — ${label}`}
          aria-invalid={invalid || undefined}
          disabled={disabled}
          spellCheck={false}
          value={value}
          onChange={(e) => onChange(e.currentTarget.value)}
        />
      </Tooltip>
      <span className="set-unit mono">{unit}</span>
    </span>
  );
}

export function Group({ title, children }: { title: string; children: ReactNode }): JSX.Element {
  return (
    <div className="set-group" role="group" aria-label={title}>
      <div className="set-group-title" aria-hidden="true">
        {title}
      </div>
      {children}
    </div>
  );
}

/** Mention « bientôt » d'un réglage pas encore pris en charge. */
function SoonBadge(): JSX.Element {
  const t = useT();
  return (
    <span className="set-soon-badge" data-testid="set-soon">
      {t("set-soon")}
    </span>
  );
}

/**
 * Changement sans effet d'un contrôle « bientôt » : la valeur contrôlée (`checked={false}`) n'est
 * jamais mise à jour, React la rétablit après le clic (souris ou Espace).
 */
const inert = (): void => undefined;

/**
 * Réglage de la maquette que le moteur n'a pas encore (SET.LOG.01, point tranché par le
 * contrôleur) : contrôle natif inactif (`aria-disabled`, toujours focalisable pour son infobulle,
 * sans effet au clic comme au clavier), infobulle qui dit pourquoi, mention « bientôt ».
 */
export function SoonCheck({ label, tip, testId }: { label: string; tip: string; testId: string }): JSX.Element {
  const t = useT();
  return (
    <div className="set-row set-soon" data-testid={testId}>
      <label className="set-check is-off">
        <Tooltip content={`${tip} — ${t("set-soon-tip")}`}>
          <input type="checkbox" checked={false} aria-disabled="true" onChange={inert} />
        </Tooltip>
        <span>{label}</span>
      </label>
      <SoonBadge />
    </div>
  );
}

/** Champ de texte « bientôt » (voir [`SoonCheck`]). */
export function SoonText({ label, tip, testId }: { label: string; tip: string; testId: string }): JSX.Element {
  const t = useT();
  return (
    <div className="set-row set-soon" data-testid={testId}>
      <span className="set-row-label is-off" aria-hidden="true">
        {label}
      </span>
      <Tooltip content={`${tip} — ${t("set-soon-tip")}`}>
        <input type="text" className="set-input set-soon-text" aria-label={label} readOnly aria-disabled="true" value="" />
      </Tooltip>
      <SoonBadge />
    </div>
  );
}

/** Choix exclusif « bientôt » (voir [`SoonCheck`]) : aucune option cochée. */
export function SoonChoice({
  label,
  tip,
  options,
  testId,
}: {
  label: string;
  tip: string;
  options: string[];
  testId: string;
}): JSX.Element {
  const t = useT();
  const name = useId();
  return (
    <div className="set-row set-soon" data-testid={testId}>
      <span className="set-row-label is-off" aria-hidden="true">
        {label}
      </span>
      <div role="radiogroup" aria-label={label} aria-disabled="true" className="set-choice">
        {options.map((o) => (
          <label key={o} className="set-choice-b">
            <Tooltip content={`${tip} — ${t("set-soon-tip")}`}>
              <input type="radio" name={name} value={o} checked={false} aria-disabled="true" onChange={inert} />
            </Tooltip>
            {o}
          </label>
        ))}
      </div>
      <SoonBadge />
    </div>
  );
}
