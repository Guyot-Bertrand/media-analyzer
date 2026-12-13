// Saisie d'« Aller à » (NAV.GOTO.01) : index de présentation, chiffres seuls (espaces et
// séparateurs de milliers tolérés). L'instant (hh:mm:ss.ms) de la maquette n'est pas encore pris.

/** Plus grand index de présentation du contrat (u32). */
const MAX_PRES = 0xffff_ffff;

export type GotoInput = { ok: true; presIdx: number } | { ok: false };

export function parseGoto(raw: string): GotoInput {
  const digits = raw.replace(/[\s\u00a0\u202f]/g, "");
  if (!/^\d+$/.test(digits)) return { ok: false };
  const presIdx = Number(digits);
  if (!Number.isSafeInteger(presIdx) || presIdx > MAX_PRES) return { ok: false };
  return { ok: true, presIdx };
}
