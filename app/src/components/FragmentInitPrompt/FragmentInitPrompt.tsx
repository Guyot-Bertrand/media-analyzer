// Fragment fMP4 ouvert seul (M8b, UI.MP4.FRAG.01, `FragmentInit.dc.html`) : à la place de la vue
// Vidéo, une carte dit pourquoi il n'y a pas d'image (pas de `moov`), ce qui est déjà disponible
// (boîtes, événements, `tfdt` et échantillons, d'après `mp4_summary`) et propose le segment
// d'initialisation : celui que le moteur a trouvé dans le même dossier d'abord (`suggested_init`,
// connu à la fin de la passe d'indexation : « recherche » jusque-là, jamais « aucun » avant), puis
// celui mémorisé pour le dossier du fragment (`prefs.fragmentInits`), second bouton s'il diffère.
// Fragment lu sur le réseau : le moteur ne cherche pas, la carte le dit. « Utiliser » (Entrée) le
// désigne ; « Choisir un fichier ou une URL… » (Ctrl+I) ouvre un champ (chemin, ou URL vérifiée
// par `validateUrl`) et « Parcourir… » (fenêtre d'ouverture ou dialogue natif). Un refus du moteur
// (`mp4-init-incompatible`, fragment distant et init local) est dit dans la carte : le fragment
// reste ouvert, avec son arbre et ses boîtes. Accepté, le moteur rouvre le fragment dans une
// nouvelle session, montrée sur la vue Vidéo.
import type { StructureNode } from "@contract";
import { useEffect, useId, useRef, useState, type JSX } from "react";
import { asFailure, EngineFailure } from "../../api/errors";
import { useEngineQuery } from "../../hooks/useEngineQuery";
import { useShortcuts } from "../../hooks/useShortcuts";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { rememberedInit } from "../../store/prefs";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { useOpenFlow } from "../OpenDialog/openFlow";
import { urlParts, validateUrl } from "../OpenUrlDialog/url";
import { Tooltip } from "../Tooltip/Tooltip";
import "./FragmentInitPrompt.css";

export { folderOf, rememberedInit } from "../../store/prefs";

/** Raccourci « Choisir un fichier ou une URL… » (HANDOFF §M8, clavier). */
export const INIT_SHORTCUT = "Ctrl+I";
/** Raccourci « Utiliser » le segment proposé (focus hors d'un bouton ou d'un champ). */
export const USE_INIT_SHORTCUT = "Enter";

/** Nœud racine d'un MP4 (`NodeKind::Bmff`). */
export type BmffNode = Extract<StructureNode["kind"], { type: "bmff" }>;

/** Saisie qui commence par un schéma (« https: ») : une URL, vérifiée par `validateUrl`. */
const SCHEME = /^\s*[a-zA-Z][a-zA-Z0-9+.-]*:/;

/** Nom court d'un chemin ou d'une URL (dernier segment du chemin). */
function shortName(init: string): string {
  if (SCHEME.test(init)) return urlParts(init).name;
  return init.slice(init.lastIndexOf("/") + 1) || init;
}

/** Entrée sur la vue (ou sans focus), hors d'un bouton, d'un lien ou d'un champ. */
function plainTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target === document.body) return true;
  if (target.closest("button, a, input, select, textarea, [role='tab'], [role='treeitem']") !== null) return false;
  return target.closest("[data-testid='view']") !== null;
}

export function FragmentInitPrompt({
  node,
  settled,
  ask,
  onAsked,
  compact = false,
}: {
  node: BmffNode;
  /** Passe d'indexation finie et structure relue : `suggested_init` est connu. */
  settled: boolean;
  /** Demande d'ouvrir le choix (Ctrl+I, bouton de la barre des vignettes) : > 0 tant qu'elle n'est pas prise. */
  ask: number;
  /** La demande `ask` est prise. */
  onAsked: () => void;
  compact?: boolean;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const id = useId();
  const flow = useOpenFlow();
  const store = useAppStore();
  const failureText = useFailureText();
  const sessionId = useApp((s) => s.sessionId);
  const file = useApp((s) => s.session?.file ?? null);
  const path = file?.path ?? "";
  const remembered = useApp((s) => rememberedInit(s.prefs.fragmentInits, path));
  // Suggestion du moteur en premier ; l'init mémorisé ensuite (seul s'il n'y a pas de suggestion).
  const candidate = node.suggested_init ?? remembered;
  const fromMemory = node.suggested_init === null && remembered !== null;
  const otherRemembered = node.suggested_init !== null && remembered !== null && remembered !== node.suggested_init ? remembered : null;
  // Fragment lu sur le réseau : aucune recherche dans son dossier (moteur).
  const remote = SCHEME.test(path);
  // Suggestion connue (fin de la passe vue une fois) : « aucune » ne s'affiche jamais avant.
  const [known, setKnown] = useState(settled);
  if (settled && !known) setKnown(true);

  // Déjà disponible : décomptes du résumé MP4 (relu à la fin de l'indexation).
  const summaryQ = useEngineQuery("mp4_summary", sessionId === null ? null : { session: sessionId }, {
    refreshOn: (e) => e.type === "index_progress" && e.index.complete,
  });
  const summary = summaryQ.status === "ready" ? summaryQ.value : summaryQ.status === "idle" ? null : summaryQ.previous;
  const events = summary?.fragments?.events ?? null;
  const samples = summary === null ? null : summary.tracks.reduce((sum, tr) => sum + tr.samples, 0);

  const [choosing, setChoosing] = useState(false);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const [focusField, setFocusField] = useState(0);

  // Demande du choix (Ctrl+I, barre des vignettes) : champ ouvert et focalisé, puis la demande est
  // rendue prise (elle ne rouvre pas le choix quand la carte revient après un autre onglet).
  const [seenAsk, setSeenAsk] = useState(0);
  if (ask !== seenAsk) {
    setSeenAsk(ask);
    if (ask > 0) {
      setChoosing(true);
      setFocusField((k) => k + 1);
    }
  }
  useEffect(() => {
    if (ask > 0) onAsked();
  }, [ask, onAsked]);
  useEffect(() => {
    if (focusField > 0) field.current?.focus();
  }, [focusField]);

  const designate = (init: string): void => {
    if (busy) return;
    setBusy(true);
    setFailure(null);
    flow.setInitSegment(init).then(
      () => {
        setBusy(false);
        // Le fragment rouvert (nouvelle session) se montre sur la vue Vidéo.
        store.getState().showView("video");
      },
      (e: unknown) => {
        setBusy(false);
        setFailure(asFailure(e));
      },
    );
  };

  useShortcuts([
    {
      keys: USE_INIT_SHORTCUT,
      enabled: (e) => candidate !== null && !busy && plainTarget(e.target),
      run: () => {
        if (candidate !== null) designate(candidate);
      },
    },
  ]);

  // Saisie : URL vérifiée par `validateUrl` (http, https), sinon chemin (le moteur en juge).
  const typed = value.trim();
  const checked = SCHEME.test(typed) ? validateUrl(typed) : null;
  const reason = typed === "" || checked === null || checked.ok ? null : t(`open-url-err-${checked.reason}`);
  const chosen = typed === "" ? null : checked === null ? typed : checked.ok ? checked.url : null;
  const submit = (): void => {
    if (chosen !== null) designate(chosen);
  };

  const refusalText = (f: Failure): string => {
    // Fragment lu sur le réseau, init local (Ruling 11 de M8a) : dit pour ce cas.
    if (f instanceof EngineFailure && f.error.type === "io" && f.error.net?.kind === "refused") {
      return t("frag-init-remote-refused", { url: f.error.net.url });
    }
    const text = failureText(f);
    return text.detail ?? text.message;
  };
  const refusal = failure === null ? null : refusalText(failure);

  const pick = (): void =>
    flow.pickFile(
      (p) => {
        setValue(p);
        designate(p);
      },
      path.startsWith("/") ? path : "",
    );

  return (
    <div className={compact ? "fi compact" : "fi"} data-testid="fragment-init">
      <div className="fi-card" role="region" aria-labelledby={`${id}-title`}>
        <div className="fi-head">
          <svg
            width="28"
            height="28"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden="true"
            className="fi-icon"
          >
            <path d="M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9" />
          </svg>
          <div className="fi-head-text">
            <h2 id={`${id}-title`} className="fi-title">
              {t("frag-init-title")}
            </h2>
            <span className="fi-body">{t("frag-init-body", { name: file?.name ?? "" })}</span>
          </div>
        </div>
        <div className="fi-still">
          <span className="fi-label">{t("frag-init-still")}</span>
          <span className="fi-still-row">
            <Led state="ok" size={11} label={t(LED_LABEL_IDS.ok)} />
            {t("frag-init-still-boxes")}
          </span>
          <span className="fi-still-row">
            <Led state="ok" size={11} label={t(LED_LABEL_IDS.ok)} />
            {events === null ? t("frag-init-still-events-any") : t("frag-init-still-events", { count: events, n: n(events) })}
          </span>
          <span className="fi-still-row">
            <Led state="ok" size={11} label={t(LED_LABEL_IDS.ok)} />
            {samples === null ? t("frag-init-still-samples-any") : t("frag-init-still-samples", { count: samples, n: n(samples) })}
          </span>
          <span className="fi-still-row fi-not-yet">
            <Led state="off" size={11} label={t(LED_LABEL_IDS.off)} />
            {t("frag-init-not-yet")}
          </span>
        </div>
        <div className="fi-found" aria-busy={busy}>
          {candidate !== null ? (
            <>
              <span className="fi-label">{t(fromMemory ? "frag-init-remembered" : "frag-init-found")}</span>
              <span className="fi-path mono" translate="no">
                {candidate}
              </span>
              {otherRemembered !== null && (
                <>
                  <span className="fi-label">{t("frag-init-remembered")}</span>
                  <span className="fi-path mono" translate="no">
                    {otherRemembered}
                  </span>
                </>
              )}
            </>
          ) : remote ? (
            <span className="fi-label">{t("frag-init-remote")}</span>
          ) : known ? (
            <span className="fi-label">{t("frag-init-none")}</span>
          ) : (
            <span className="fi-searching" role="status">
              <Led state="run" size={11} label={t(LED_LABEL_IDS.run)} />
              {t("frag-init-searching")}
            </span>
          )}
          <div className="fi-actions">
            {candidate !== null && (
              <Tooltip content={t("frag-init-use-tip")} shortcut={USE_INIT_SHORTCUT}>
                <button type="button" className="fi-button fi-primary" disabled={busy} onClick={() => designate(candidate)}>
                  {t("frag-init-use", { name: shortName(candidate) })}
                </button>
              </Tooltip>
            )}
            {otherRemembered !== null && (
              <Tooltip content={t("frag-init-use-remembered-tip")}>
                <button type="button" className="fi-button" disabled={busy} onClick={() => designate(otherRemembered)}>
                  {t("frag-init-use-remembered", { name: shortName(otherRemembered) })}
                </button>
              </Tooltip>
            )}
            <Tooltip content={t("frag-init-pick-tip")} shortcut={INIT_SHORTCUT}>
              <button
                type="button"
                className="fi-button"
                aria-expanded={choosing}
                onClick={() => {
                  setChoosing(true);
                  setFocusField((k) => k + 1);
                }}
              >
                {t("frag-init-pick")}
              </button>
            </Tooltip>
          </div>
          {choosing && (
            <div className="fi-choose">
              <label className="fi-field-label" htmlFor={`${id}-field`}>
                {t("frag-init-field")}
              </label>
              <div className="fi-field-row">
                <input
                  id={`${id}-field`}
                  ref={field}
                  className="fi-field mono"
                  type="text"
                  spellCheck={false}
                  autoComplete="off"
                  placeholder={t("frag-init-field-placeholder")}
                  aria-describedby={reason === null ? undefined : `${id}-reason`}
                  aria-invalid={reason !== null}
                  value={value}
                  onChange={(e) => setValue(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      submit();
                    } else if (e.key === "Escape") {
                      e.preventDefault();
                      setChoosing(false);
                    }
                  }}
                />
                <Tooltip content={t("frag-init-browse-tip")}>
                  <button type="button" className="fi-button" disabled={busy} onClick={pick}>
                    {t("frag-init-browse")}
                  </button>
                </Tooltip>
                <Tooltip content={t("frag-init-submit-tip")}>
                  <button type="button" className="fi-button fi-primary" disabled={busy || chosen === null} onClick={submit}>
                    {t("frag-init-submit")}
                  </button>
                </Tooltip>
              </div>
              {reason !== null && (
                <span id={`${id}-reason`} className="fi-reason" data-testid="frag-init-reason">
                  {reason}
                </span>
              )}
            </div>
          )}
          {refusal !== null && (
            <span className="fi-refusal" role="alert">
              <Led state="err" size={11} label={t(LED_LABEL_IDS.err)} />
              <span>{refusal}</span>
            </span>
          )}
        </div>
        <span className="fi-hint">{t("frag-init-hint")}</span>
      </div>
    </div>
  );
}
