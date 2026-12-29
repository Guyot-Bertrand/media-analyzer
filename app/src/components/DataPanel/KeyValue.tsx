// Ligne clé / valeur (DataPanel.dc.html), reprise par les vues Syntaxe et Transport : clé traduite
// avec son infobulle explicative, valeur en police à chasse fixe (ou d'interface), copiable par un
// clic (icône de copie) dans le presse-papiers (DATA.UI.01). L'infobulle de la valeur (survol et
// focus clavier) reprend l'explication de la clé, puis « cliquer pour copier ». Un conteneur
// (`CopyContext`) garde une seule ligne copiée à la fois et annonce l'issue de la copie.
import { createContext, memo, useContext, useId, useMemo, useState, type JSX, type ReactNode } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import "./KeyValue.css";

/** Issue d'une copie, annoncée par le conteneur des lignes. */
export type CopyOutcome = { ok: true; value: string } | { ok: false; reason: string };

/** Ligne copiée (identifiant de ligne et valeur copiée) et réception de l'issue de chaque copie. */
export interface CopyState {
  copied: { row: string; value: string } | null;
  report(row: string, o: CopyOutcome): void;
}

/** Sans fournisseur (`null`), chaque ligne garde sa propre marque et la copie n'est pas annoncée. */
export const CopyContext = createContext<CopyState | null>(null);

/** État d'un conteneur de lignes : une seule ligne copiée, dernière issue. */
export function useCopyState(): CopyState & { outcome: CopyOutcome | null } {
  const [copied, setCopied] = useState<CopyState["copied"]>(null);
  const [outcome, setOutcome] = useState<CopyOutcome | null>(null);
  // Même objet tant qu'aucune copie n'a lieu : fourni par contexte, il rendrait sinon toutes les lignes.
  return useMemo(
    () => ({
      copied,
      outcome,
      report: (row, o) => {
        setCopied(o.ok ? { row, value: o.value } : null);
        setOutcome(o);
      },
    }),
    [copied, outcome],
  );
}

/** Copie dans le presse-papiers ; rejet ⇒ raison lisible. */
export async function copyText(value: string): Promise<CopyOutcome> {
  try {
    if (typeof navigator === "undefined" || navigator.clipboard === undefined) {
      throw new Error("navigator.clipboard");
    }
    await navigator.clipboard.writeText(value);
    return { ok: true, value };
  } catch (e) {
    return { ok: false, reason: e instanceof Error ? e.message : String(e) };
  }
}

/** Sous `memo` : un pas ne rend à nouveau que les lignes dont la valeur change. */
export const KeyValue = memo(function KeyValue(p: {
  keyId: string;
  tipId: string;
  value: string;
  mono?: boolean;
  copyable?: boolean;
  /** Valeur grisée (donnée à venir). */
  dim?: boolean;
  /** Valeur en erreur ; `lead` porte son voyant, la couleur ne le dit pas seule. */
  bad?: boolean;
  /** Élément posé avant la valeur (badge du type d'image). */
  lead?: ReactNode;
  /**
   * Valeur faite de noms normatifs ou venus du fichier (codec, profil, type d'unité…) : non
   * traduisible (`translate="no"`), jamais pseudo-localisée.
   */
  raw?: boolean;
  /** Texte copié, s'il diffère de la valeur montrée (URI raccourcie : URL entière, identifiants compris). */
  copyValue?: string;
  /** Bouton posé après la valeur (« Fiche »). */
  action?: ReactNode;
}): JSX.Element {
  const t = useT();
  const shared = useContext(CopyContext);
  const local = useCopyState();
  const copyState = shared ?? local;
  const domId = useId();
  const mono = p.mono ?? true;
  const copyable = p.copyable ?? true;
  const keyText = t(p.keyId);
  const tip = t(p.tipId);
  const copied = copyState.copied?.row === domId && copyState.copied.value === (p.copyValue ?? p.value);
  const valueClass = `kv-value${mono ? " mono" : ""}${p.dim === true ? " kv-dim" : ""}${p.bad === true ? " kv-bad" : ""}`;
  const body = (
    <>
      {p.lead}
      <span className="kv-text" id={`${domId}-text`} data-testid="kv-text" translate={p.raw === true ? "no" : undefined}>
        {p.value}
      </span>
    </>
  );
  const copy = (): void => {
    void copyText(p.copyValue ?? p.value).then((o) => copyState.report(domId, o));
  };
  return (
    <div className={p.action === undefined ? "kv" : "kv kv-with-action"} data-testid="kv" data-key={p.keyId} data-copied={copied}>
      <Tooltip content={tip}>
        <span className="kv-key" id={`${domId}-key`} data-testid="kv-key">
          {keyText}
        </span>
      </Tooltip>
      {copyable ? (
        <Tooltip content={`${tip}\n${t("data-copy-tip")}`}>
          <button
            type="button"
            className={valueClass}
            data-testid="kv-value"
            aria-labelledby={`${domId}-key ${domId}-text`}
            onClick={copy}
          >
            {body}
            <svg
              className="kv-copy"
              data-testid="kv-copy"
              width="13"
              height="13"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.8"
              strokeLinecap="round"
              strokeLinejoin="round"
              aria-hidden="true"
            >
              <path d="M9 9h11v11H9zM5 15H4V4h11v1" />
            </svg>
          </button>
        </Tooltip>
      ) : (
        <Tooltip content={tip}>
          <span className={valueClass} data-testid="kv-value" tabIndex={0}>
            {body}
          </span>
        </Tooltip>
      )}
      {p.action}
    </div>
  );
});
