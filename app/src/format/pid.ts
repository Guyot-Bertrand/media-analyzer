// Écriture d'un PID (ISO/IEC 13818-1 §2.4.3.2, 13 bits) : « 0x01F4 », quatre chiffres
// hexadécimaux, casse des chiffres selon le réglage `ui.hex_uppercase` (SET.DISPLAY.01). Le choix
// décimal / hexadécimal de l'affichage (réglages, Tâche 22) s'appuie sur cette fonction.

/** Valeur en hexadécimal sur au moins `digits` chiffres : « 0x24 », « 0x01F4 ». */
export function formatHex(value: number, digits: number, upper: boolean): string {
  const hex = value.toString(16).padStart(digits, "0");
  return `0x${upper ? hex.toUpperCase() : hex}`;
}

/** PID en hexadécimal sur quatre chiffres : « 0x01F4 » (`upper`), « 0x01f4 » sinon. */
export function formatPid(pid: number, upper: boolean): string {
  return formatHex(pid, 4, upper);
}
