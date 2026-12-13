// Ligne clé / valeur (DataPanel.dc.html), reprise par les vues Syntaxe et Transport : clé traduite
// avec son infobulle explicative, valeur en police à chasse fixe (ou d'interface), copiable par un
// clic (icône de copie) dans le presse-papiers (DATA.UI.01). L'issue de la copie est remontée au
// conteneur (`CopyContext`), qui l'annonce.
import { createContext, useContext, useId, useState, type JSX, type ReactNode } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import "./KeyValue.css";

/** Issue d'une copie, annoncée par le conteneur des lignes. */
export type CopyOutcome = { ok: true; value: string } | { ok: false; reason: string };

/** Reçoit l'issue de chaque copie ; sans fournisseur, la copie n'est pas annoncée. */
export const CopyContext = createContext<(o: CopyOutcome) => void>(() => undefined);

/** Copie dans le presse-papiers ; rejet ⇒ raison lisible. */
async function copyText(value: string): Promise<CopyOutcome> {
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

export function KeyValue(p: {
  keyId: string;
  tipId: string;
  value: string;
  mono?: boolean;
  copyable?: boolean;
  /** Valeur grisée (donnée à venir). */
  dim?: boolean;
  /** Élément posé avant la valeur (badge du type d'image). */
  lead?: ReactNode;
}): JSX.Element {
  const t = useT();
  const report = useContext(CopyContext);
  const domId = useId();
  const tipDomId = `${domId}-tip`;
  const [copied, setCopied] = useState<string | null>(null);
  const mono = p.mono ?? true;
  const copyable = p.copyable ?? true;
  const keyText = t(p.keyId);
  const tip = t(p.tipId);
  const valueClass = `kv-value${mono ? " mono" : ""}${p.dim === true ? " kv-dim" : ""}`;
  const body = (
    <>
      {p.lead}
      <span className="kv-text" id={`${domId}-text`} data-testid="kv-text">
        {p.value}
      </span>
    </>
  );
  const copy = (): void => {
    const value = p.value;
    void copyText(value).then((o) => {
      setCopied(o.ok ? value : null);
      report(o);
    });
  };
  return (
    <div className="kv" data-testid="kv" data-key={p.keyId} data-copied={copied !== null && copied === p.value}>
      <Tooltip content={tip}>
        <span className="kv-key" id={`${domId}-key`} data-testid="kv-key">
          {keyText}
        </span>
      </Tooltip>
      <span id={tipDomId} hidden>
        {tip}
      </span>
      {copyable ? (
        <Tooltip content={t("data-copy-tip")}>
          <button
            type="button"
            className={valueClass}
            data-testid="kv-value"
            aria-labelledby={`${domId}-key ${domId}-text`}
            aria-describedby={tipDomId}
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
        <span className={valueClass} data-testid="kv-value" aria-describedby={tipDomId}>
          {body}
        </span>
      )}
    </div>
  );
}
