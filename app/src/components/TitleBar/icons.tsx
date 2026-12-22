// Icônes de la barre d'outils (tracés de TitleBar.dc.html, 24 × 24, trait de 1,8).
import type { JSX } from "react";

export const ICONS = {
  open: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
  recent: "M12 4a8 8 0 1 0 8 8M12 8v4l3 2M20 4v4h-4",
  export: "M12 4v11M7 10l5 5 5-5M5 20h14",
  goto: "M4 12h12M12 7l5 5-5 5M20 5v14",
  prevError: "M14 6l-6 6 6 6M19 6v8M19 18v0.5",
  nextError: "M10 6l6 6-6 6M5 6v8M5 18v0.5",
  structure: "M4 4h16v16H4zM9 4v16",
  report: "M4 4h16v16H4zM4 15h16",
  data: "M4 4h16v16H4zM15 4v16",
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4",
  // Fenêtre d'ouverture : fichier, dossier personnel, racine du disque.
  file: "M6 3h8l4 4v14H6zM14 3v4h4",
  globe: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3.5 3 14.5 0 18M12 3c-3 3.5-3 14.5 0 18",
  home: "M4 11l8-7 8 7M6 9v11h12V9",
  root: "M3 14h18v6H3zM5 14l2-9h10l2 9M17 17h.01",
} as const;

export type IconName = keyof typeof ICONS;

export function Icon({ name, size = 16 }: { name: IconName; size?: number }): JSX.Element {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={ICONS[name]} />
    </svg>
  );
}

/** Logo de l'application (TitleBar.dc.html). */
export function Logo(): JSX.Element {
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
      <rect x="0.5" y="0.5" width="15" height="15" rx="3.5" fill="var(--accent)" />
      <path
        d="M3.5 11V5M6.5 11V7M9.5 11V4M12.5 11V8"
        stroke="var(--on-accent)"
        strokeWidth="1.6"
        strokeLinecap="round"
      />
    </svg>
  );
}
