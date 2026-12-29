// Repères de l'axe commun, les mêmes sous et sur chaque graphe : graduations du temps, ruptures.
import type { BreakView } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { type Span, ticksOf } from "./axis";
import { breakText, timeText } from "./format";

/** Repères de rupture atteignables un à un ; au-delà, seulement dessinés. */
export const BREAK_MARKS = 50;

/** Place de l'instant `at` dans la fenêtre. */
export const placeOf = (at: number, [from, to]: Span): string => `${((at - from) / (to - from)) * 100}%`;

export function TimeAxis({ window, compact }: { window: Span; compact: boolean }): JSX.Element {
  const n = compact ? 3 : 5;
  return (
    <div className="tm-times mono" aria-hidden="true">
      {ticksOf(window, n).map((at, i) => (
        <span key={i} data-edge={i === 0 ? "start" : i === n - 1 ? "end" : undefined} style={{ left: `${(i / (n - 1)) * 100}%` }}>
          {timeText(at)}
        </span>
      ))}
    </div>
  );
}

/** `breaks` : ceux de la fenêtre. */
export function BreakMarks({ breaks, window, testId }: { breaks: readonly BreakView[]; window: Span; testId: string }): JSX.Element {
  const t = useT();
  return (
    <>
      {breaks.map((b) => {
        const tip = t("timing-break-tip", { cause: breakText(b.cause, t), at: timeText(b.at) });
        return (
          <Tooltip key={b.at} content={tip}>
            <span className="tm-break" role="img" aria-label={tip} tabIndex={0} data-testid={testId} style={{ left: placeOf(b.at, window) }} />
          </Tooltip>
        );
      })}
    </>
  );
}
