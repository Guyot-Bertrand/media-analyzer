// Panneau Buffer : tant que la passe des buffers n'a pas tourné, il dit qu'ils ne sont pas contrôlés, pourquoi, et
// porte le bouton si le moteur sait la lancer. Les courbes viennent avec elle.
import type { TimingView } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { Launch } from "./PassBanner";
import { waitText } from "./format";

export function BufferPanel({ view, available }: { view: TimingView; available: boolean }): JSX.Element {
  const t = useT();
  const pass = view.buffers;
  const wait = waitText(view.buffers_wait);
  const [why, led] = ((): [string, LedState] => {
    if (!available && pass.type === "off") return [t("timing-buffers-later"), "off"];
    switch (pass.type) {
      case "waiting":
        return [t("timing-buffers-waiting"), "run"];
      case "running":
        return [t("timing-buffers-running", { percent: pass.percent }), "run"];
      case "cancelled":
        return [t("timing-buffers-cancelled", { percent: pass.percent }), "warn"];
      case "failed":
        return [t("timing-buffers-failed", { percent: pass.percent }), "err"];
      case "done":
        return [t("timing-buffers-done"), "info"];
      default:
        return [t(wait.id === "timing-wait-index-incomplete" ? wait.id : "timing-buffers-off"), "off"];
    }
  })();
  const launch = available && !view.stale && (pass.type === "off" ? wait.launch : pass.type === "cancelled" || pass.type === "failed");
  return (
    <div className="tm-card" data-testid="timing-buffers">
      <Led state={led} size={18} label={t(LED_LABEL_IDS[led])} />
      <div className="tm-card-text">
        {pass.type !== "done" && (
          <Tooltip content={t("timing-buffer-tip")}>
            <span className="tm-strong tm-help" tabIndex={0} data-testid="timing-curve-buffer-state">
              {t("timing-buffers-unchecked")}
            </span>
          </Tooltip>
        )}
        <span>{why}</span>
        {launch && <Launch kind="buffers" label={t("timing-buffers-launch")} tip={t("timing-buffers-launch-tip")} testId="timing-launch-buffers" />}
      </div>
    </div>
  );
}
