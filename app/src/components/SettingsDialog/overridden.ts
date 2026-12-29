// Libellé lisible et traduit d'un réglage remplacé par le dialogue alors que le moteur l'avait
// changé entre-temps (chemins `section.clé…` de `mergeEdits`) : « extension .es », libellé de la
// ligne du réglage, code et nom d'un indicateur et libellé du seuil pour un seuil. Chemin inconnu : rendu tel quel.
import type { TrIndicatorCode } from "@contract";
import { INDICATOR_NAMES } from "../TransportView/indicators";
import { THRESHOLDS } from "./model";

type Translate = (id: string, args?: Record<string, string | number>) => string;

/** Réglage → clé du libellé de sa ligne dans le dialogue. */
const LABELS: Record<string, string> = {
  "ui.language": "set-language",
  "ui.theme": "set-theme",
  "ui.hex_uppercase": "set-hex-upper",
  "analysis.launch": "set-launch",
  "video.hw_decode": "set-hw",
  "video.jump_gops": "set-gops",
  "report.mute_after": "set-mute",
  logs: "set-sec-logs",
  "logs.work_dir": "set-work-dir",
  "logs.export_format": "set-export-format",
  "tr101290.enabled": "set-ovr-indicators",
  "tr101290.ignore_tei": "set-tei",
  "tr101290.mean_rate_window_s": "set-rate-window",
  "tr101290.pid_missing_all_streams": "set-pid-all",
  network: "set-sec-network",
  "network.connect_timeout_ms": "set-net-connect",
  "network.read_timeout_ms": "set-net-read",
  "network.retries": "set-net-retries",
  "network.ca_file": "set-net-ca",
  "network.insecure_tls": "set-net-insecure",
  workspace: "set-sec-workspace",
  "workspace.max_size_mib": "set-ws-max",
  ott: "set-sec-ott",
  "ott.reconstruct": "set-ott-recon",
  "ott.align_tolerance_ms": "set-ott-tolerance",
  conformance: "set-sec-conformance",
  "conformance.auto": "set-conf-auto",
  "conformance.order": "report-sub-video-order",
  "conformance.profile": "report-sub-video-profile",
  "conformance.level": "report-sub-video-level",
  "conformance.output": "report-sub-video-output",
  "conformance.systems": "report-sub-video-systems-full",
  "conformance.dvb": "set-conf-dvb",
  "conformance.hdr": "report-sub-video-hdr",
  timing: "set-sec-timing",
  "timing.drift_threshold_ms": "set-timing-threshold",
  "timing.buffers": "set-timing-launch",
  "timing.timing": "report-sub-video-timing",
  "timing.buffer": "report-sub-video-buffer",
  mp4: "set-sec-mp4",
  "mp4.bitrate_tolerance_pct": "set-mp4-bitrate-tol",
};

export function overriddenLabel(path: string, t: Translate): string {
  const ext = /^formats\.extensions\.(.*)$/.exec(path);
  if (ext !== null) return t("set-ovr-ext", { ext: ext[1] ?? "" });
  const key = LABELS[path];
  if (key !== undefined) return t(key);
  const field = /^tr101290\.(.+)$/.exec(path)?.[1];
  const code = (Object.keys(THRESHOLDS) as TrIndicatorCode[]).find((c) => THRESHOLDS[c]?.field === field);
  const thr = code === undefined ? undefined : THRESHOLDS[code];
  // Seuil : indicateur et libellé du seuil, comme sur sa ligne (« 2.3a PCR_repetition_error ·
  // Intervalle max »).
  if (code !== undefined && thr !== undefined) return `${code} ${INDICATOR_NAMES[code]} · ${t(`set-thr-${thr.label}`)}`;
  return path;
}
