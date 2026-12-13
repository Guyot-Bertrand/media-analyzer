// Échecs synthétiques des états d'erreur d'Etats.dc.html (fichier illisible, format non pris en
// charge, fichier distant ou moteur inaccessible, image non décodable). Le détail technique du
// transport porte volontairement des codes système, que l'interface ne doit jamais afficher.
import { EngineFailure, TransportFailure } from "../../api/errors";

/** Code système brut, comme un pont ou un système de fichiers le rendrait. */
export const SYNTHETIC_SYSTEM_DETAIL = "Error: open(): EACCES (os error 13) errno 13\n    at read (fs.js:1:1)";

/** Fichier illisible : droits insuffisants. */
export const syntheticUnreadable = (): EngineFailure =>
  new EngineFailure({ type: "io", kind: "access_denied" });

/** Format non reconnu (conteneur MXF de la maquette). */
export const syntheticUnsupported = (): EngineFailure =>
  new EngineFailure({ type: "unsupported", reason: "unrecognized" });

/** Fichier distant : la lecture s'interrompt (erreur d'entrée-sortie générique). */
export const syntheticRemoteRead = (): EngineFailure => new EngineFailure({ type: "io", kind: "other" });

/** Moteur injoignable : connexion perdue, détail système joint. */
export const syntheticDisconnected = (): TransportFailure =>
  new TransportFailure("disconnected", SYNTHETIC_SYSTEM_DETAIL);

/** Image non décodable : référence dans une zone remplacée. */
export const syntheticUndecodable = (): EngineFailure =>
  new EngineFailure({ type: "not_decodable", reason: "broken_link" });

/** Échec interne du moteur avec son message. */
export const syntheticInternal = (): EngineFailure =>
  new EngineFailure({ type: "internal", message: { id: "decode-failed", params: [] } });
