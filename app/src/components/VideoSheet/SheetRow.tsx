// Ligne de la fiche (FicheView.dc.html) : paramètre, valeur en clair, valeur brute (colonne, sinon
// infobulle), verdict et sa raison, liens vers le message du rapport et vers le champ. L'infobulle de la
// ligne, au survol et au focus, dit tout ce que la place coupe (UI.SHEET.03).
import type { FactName, SheetRow as Row, Settings, VideoSheet } from "@contract";
import type { JSX, KeyboardEvent } from "react";
import { formatInt } from "../../i18n/format";
import { useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { Tooltip } from "../Tooltip/Tooltip";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { canLaunch, turnedOnSince, waitOf } from "./check";
import { type SheetFormat, isNameOnly, rawText, valueText } from "./format";
import { VERDICT_LABELS } from "./verdict";
import { VerdictMark } from "./VerdictMark";
import { isRealGap, longReasons, mainReason, shortReason } from "./why";

const FACT_LABELS = {
  size: "sheet-fact-size",
  scan: "sheet-fact-scan",
  aspect: "sheet-fact-aspect",
  crop: "sheet-fact-crop",
  frame_rate: "sheet-fact-frame-rate",
  pic_struct: "sheet-fact-pic-struct",
  output_order: "sheet-fact-output-order",
  profile: "sheet-fact-profile",
  level: "sheet-fact-level",
  chroma: "sheet-fact-chroma",
  bit_depth: "sheet-fact-bit-depth",
  entropy: "sheet-fact-entropy",
  references: "sheet-fact-references",
  tiles: "sheet-fact-tiles",
  primaries: "sheet-fact-primaries",
  transfer: "sheet-fact-transfer",
  matrix: "sheet-fact-matrix",
  range: "sheet-fact-range",
  chroma_loc: "sheet-fact-chroma-loc",
  hdr_nature: "sheet-fact-hdr-nature",
  mastering: "sheet-fact-mastering",
  content_light: "sheet-fact-content-light",
  dynamic_hdr: "sheet-fact-dynamic-hdr",
  rap_interval: "sheet-fact-rap-interval",
  random_access: "sheet-fact-random-access",
  delimiters: "sheet-fact-delimiters",
  bitrate: "sheet-fact-bitrate",
} as const satisfies Record<FactName, string>;

/** Touches de la ligne qui a le focus. */
export const ROW_SHORTCUTS = { field: "Enter", message: "Ctrl+Enter" } as const;

/** Largeur de la fiche : valeur brute en colonne ; actions en icônes ; verdict réduit à sa marque. */
export type SheetSize = "wide" | "compact" | "narrow";

/** Pourquoi une ligne attend, d'après l'état du contrôle : quelques mots, puis une phrase. */
function pendingTexts(sheet: VideoSheet, settings: Settings | null): { short: string; long: string } {
  switch (sheet.pass.type) {
    case "off": {
      const { id, launch } = waitOf(sheet.wait, settings);
      if (launch) return { short: "sheet-pending-off", long: id };
      return { short: sheet.wait === "no_rule" ? "sheet-pending-no-rule" : "sheet-pending-index", long: id };
    }
    case "waiting":
      return { short: "sheet-pending-waiting", long: "sheet-pending-waiting-long" };
    case "running":
      return { short: "sheet-pending-running", long: "sheet-pending-running-long" };
    case "cancelled":
      return { short: "sheet-pending-cancelled", long: "sheet-pending-cancelled-long" };
    case "failed":
      return { short: "sheet-pending-failed", long: "sheet-pending-failed-long" };
    // La base est lue après l'état du contrôle : une relance entre les deux.
    case "done":
      return { short: "sheet-pending-waiting", long: "sheet-pending-waiting-long" };
  }
}

export function SheetRow({
  row,
  sheet,
  format,
  size,
  tabStop,
  onFocus,
  onField,
  onMessage,
  onShowLaunch,
}: {
  row: Row;
  sheet: VideoSheet;
  format: SheetFormat;
  size: SheetSize;
  /** Ligne atteinte par Tab ; les flèches mènent aux autres. */
  tabStop: boolean;
  onFocus: () => void;
  onField: (target: NonNullable<Row["target"]>) => void;
  onMessage: (seq: number) => void;
  /** Mène au bouton « Lancer le contrôle » de la fiche. */
  onShowLaunch: () => void;
}): JSX.Element {
  const t = useT();
  const label = t(row.fact === "level" && row.value.type === "level" && row.value.tier !== null ? "sheet-fact-tier-level" : FACT_LABELS[row.fact]);
  const value = valueText(row, format);
  const raw = rawText(row, format);
  const verdict = t(VERDICT_LABELS[row.verdict]);
  const settings = useApp((s) => s.settings);
  const job = useApp((s) => syntaxJob(s.jobs));
  const launch = canLaunch(sheet, settings, job);
  const since = (rule: string | null): boolean => turnedOnSince(rule, settings);
  const pending = row.verdict === "pending" ? pendingTexts(sheet, settings) : null;

  let cause: string | null = null;
  const sentences: string[] = [];
  if (pending !== null) {
    cause = t(pending.short);
    sentences.push(t(pending.long));
    if (launch) sentences.push(t(sheet.pass.type === "off" ? "sheet-pending-where" : "sheet-pending-where-again"));
  } else {
    const main = mainReason(row);
    if (row.verdict === "not_applicable") {
      cause = main === null ? t("sheet-why-none") : shortReason(main, t);
      sentences.push(...(main === null ? [t("sheet-why-none-long")] : longReasons(row, t, since)));
    } else {
      // Valeur non déclarée que le contrôle n'a pas pu mesurer non plus : sa raison aussi.
      if (row.verdict === "not_declared") {
        sentences.push(t("sheet-undeclared-long"));
        if (main !== null && isRealGap(main)) cause = shortReason(main, t);
      }
      sentences.push(...longReasons(row, t, since));
    }
  }
  if (pending === null && launch && row.unjudged.some((u) => u.why === "disabled" && since(u.rule))) sentences.push(t("sheet-pending-where-again"));
  const faulty = row.verdict === "error" || row.verdict === "warning";
  if (faulty) sentences.push(t("sheet-fault-long"));
  const muted = row.messages > 0 && row.first_message === null;

  const first = row.first_message;
  const target = row.target;
  const tip = [
    `${label} — ${value}`,
    ...(raw === "" ? [] : [raw]),
    `${verdict}${cause === null ? "" : ` · ${cause}`}`,
    ...sentences,
  ].join("\n");
  const messageTip = first !== null ? t("sheet-message-tip") : t(muted ? "sheet-message-muted-tip" : "sheet-message-none-tip");
  const onKeyDown = (e: KeyboardEvent<HTMLElement>): void => {
    if (e.key !== "Enter" || e.target !== e.currentTarget || e.altKey || e.shiftKey || e.metaKey) return;
    if (e.ctrlKey) {
      if (first !== null) onMessage(first);
    } else if (target !== null) onField(target);
    e.preventDefault();
  };
  return (
    <Tooltip content={tip}>
      <div
        role="row"
        className="vsh-row"
        data-testid={`sheet-row-${row.fact}`}
        data-verdict={row.verdict}
        tabIndex={tabStop ? 0 : -1}
        onFocus={onFocus}
        onKeyDown={onKeyDown}
      >
        <span role="rowheader" className="vsh-label">
          {label}
        </span>
        <span
          role="gridcell"
          className={`vsh-value${row.value.type === "absent" ? " vsh-absent" : ""}`}
          data-testid="sheet-value"
          {...(isNameOnly(row, format) ? { translate: "no" as const } : {})}
        >
          {value}
        </span>
        {size === "wide" && (
          <span role="gridcell" className="vsh-raw mono" data-testid="sheet-raw">
            {raw}
          </span>
        )}
        <span role="gridcell" className="vsh-verdict">
          <VerdictMark verdict={row.verdict} size={11} />
          {size !== "narrow" && (
            <span className="vsh-verdict-text" data-testid="sheet-verdict">
              {verdict}
              {cause !== null && " · "}
              {pending !== null && launch ? (
                <button type="button" className="vsh-link" tabIndex={-1} onClick={onShowLaunch}>
                  {cause}
                </button>
              ) : (
                cause
              )}
            </span>
          )}
        </span>
        <span role="gridcell" className="vsh-actions">
          <Tooltip content={messageTip} {...(first === null ? {} : { shortcut: ROW_SHORTCUTS.message })}>
            <button
              type="button"
              className="vsh-action"
              data-testid="sheet-message"
              aria-label={size === "wide" ? undefined : t("sheet-message")}
              tabIndex={-1}
              disabled={first === null}
              onClick={() => first !== null && onMessage(first)}
            >
              <svg width="11" height="11" viewBox="0 0 24 24" aria-hidden="true">
                <path d="M4 5h16v11H9l-5 4z" />
              </svg>
              {size === "wide" && <span>{t("sheet-message")}</span>}
              {row.messages > 1 && <span className="mono">{formatInt(row.messages, format.l)}</span>}
            </button>
          </Tooltip>
          {target !== null && (
            <Tooltip content={t("sheet-field-tip", { field: target.field })} shortcut={ROW_SHORTCUTS.field}>
              <button type="button" className="vsh-action" data-testid="sheet-field" aria-label={size === "wide" ? undefined : t("sheet-field")} tabIndex={-1} onClick={() => onField(target)}>
                <svg width="11" height="11" viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M8 6l-5 6 5 6M16 6l5 6-5 6" />
                </svg>
                {size === "wide" && <span>{t("sheet-field")}</span>}
              </button>
            </Tooltip>
          )}
        </span>
      </div>
    </Tooltip>
  );
}
