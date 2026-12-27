// Fiches rendues par le moteur (`video_sheet`, séquence 0) sur des fichiers du corpus généré, telles
// quelles : `hevc_hdr10`, `h264_level_rate`, `tr_cc`, `hevc_interlaced_fields`, `syn_ts_sps_reserved`
// contrôlés, `mpeg2_576i_closed` avec les analyses à la demande (contrôle pas lancé). Tous en TS, vidéo
// 0x0100, règles DVB coupées (réglage par défaut).
import type { VideoSheet } from "@contract";
import fields from "./sheets/hevc_fields.json?raw";
import hdr10 from "./sheets/hevc_hdr10.json?raw";
import levelRate from "./sheets/h264_level_rate.json?raw";
import lostPackets from "./sheets/h264_lost_packets.json?raw";
import onDemand from "./sheets/mpeg2_on_demand.json?raw";
import syntaxWarning from "./sheets/h264_syntax_warning.json?raw";

const read = (raw: string): VideoSheet => JSON.parse(raw) as VideoSheet;

export const SHEET_VIDEO = 0x0100;
/** HEVC Main 10, HDR10 : contrôle fini, aucun défaut. */
export const sheetHdr10 = (): VideoSheet => read(hdr10);
/** H.264, HRD au-delà du niveau 4.0 : un message, deux lignes en erreur. */
export const sheetLevelRate = (): VideoSheet => read(levelRate);
/** MPEG-2, contrôle pas lancé (`off`, `on_demand`). */
export const sheetOnDemand = (): VideoSheet => read(onDemand);
/** H.264 avec des paquets perdus : règles jugées sur les seules images intactes (`partial`). */
export const sheetLostPackets = (): VideoSheet => read(lostPackets);
/** HEVC codé en trames : la taille est celle d'une trame. */
export const sheetFields = (): VideoSheet => read(fields);
/** Profil en avertissement par une règle `syn-*`, alors que `warnings` vaut 0. */
export const sheetSyntaxWarning = (): VideoSheet => read(syntaxWarning);
