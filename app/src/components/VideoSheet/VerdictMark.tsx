// Marque d'un verdict (FicheView.dc.html, UI.SHEET.04) : LED pour conforme, avertissement et erreur ;
// horloge (en attente), cercle barré (sans objet), carré pointillé (non déclaré). La forme distingue,
// jamais la couleur seule ; toujours un libellé.
import type { Verdict } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Led, type LedState } from "../Led/Led";
import { VERDICT_LABELS } from "./verdict";

const LEDS: Partial<Record<Verdict, LedState>> = { ok: "ok", warning: "warn", error: "err" };

function Neutral({ verdict }: { verdict: Verdict }): JSX.Element {
  switch (verdict) {
    case "pending":
      return (
        <>
          <circle cx="6" cy="6" r="4.8" fill="none" stroke="currentColor" strokeWidth="1.4" />
          <path d="M6 3.4V6l1.8 1.2" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
        </>
      );
    case "not_declared":
      return <rect x="1.4" y="1.4" width="9.2" height="9.2" rx="1" fill="none" stroke="currentColor" strokeWidth="1.3" strokeDasharray="2 1.6" />;
    default:
      return (
        <>
          <circle cx="6" cy="6" r="4.8" fill="none" stroke="currentColor" strokeWidth="1.3" />
          <path d="M2.8 9.2L9.2 2.8" stroke="currentColor" strokeWidth="1.3" />
        </>
      );
  }
}

const NEUTRAL_CLASS: Partial<Record<Verdict, string>> = {
  pending: "verdict--pending",
  not_applicable: "verdict--na",
  not_declared: "verdict--undeclared",
};

export function VerdictMark({ verdict, size = 12 }: { verdict: Verdict; size?: number }): JSX.Element {
  const t = useT();
  const label = t(VERDICT_LABELS[verdict]);
  const led = LEDS[verdict];
  if (led !== undefined) return <Led state={led} size={size} label={label} />;
  return (
    <span className={`led ${NEUTRAL_CLASS[verdict] ?? ""}`} role="img" aria-label={label} style={{ width: size, height: size }}>
      <svg width={size} height={size} viewBox="0 0 12 12" aria-hidden="true">
        <Neutral verdict={verdict} />
      </svg>
    </span>
  );
}
