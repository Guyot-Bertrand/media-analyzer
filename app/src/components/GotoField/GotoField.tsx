// Champ « Aller à » (Thumbnails.dc.html, NAV.GOTO.01) : index de présentation, validé par Entrée.
// Le moteur dit si l'image existe (`goto_frame`) ; une valeur non numérique ou au-delà de la
// dernière image est refusée avec un message, l'image courante ne change pas. Une image pas encore
// indexée n'est pas refusée (PERF.OPEN.01) : le saut attend l'indexation (`gotoWait.ts`), avec un
// indicateur (`goto-pending`) jusqu'à l'image peinte. Hors saisie, le champ montre l'image
// courante ; Échap rend cette valeur et annule l'attente d'un saut en cours. Après un saut réussi le focus quitte le champ (vue vidéo),
// sauf si une autre valeur y est déjà saisie (elle est gardée) ; après un refus il y reste, avec son
// message. Un saut n'est jamais perdu sans message (Tâche 0b de
// M8c) : Entrée avant que le fichier soit prêt dit « pas encore prêt » (`goto-not-ready`) ; seul un
// autre geste de l'utilisateur retire une attente sans rien dire (le dernier geste gagne). La
// première réponse de `goto_frame` montre l'indicateur si elle tarde et finit par un message si elle
// ne vient pas (`watchGotoAnswer`, Ruling 10).
import type { SessionId } from "@contract";
import { useRef, useState, type JSX, type KeyboardEvent, type RefObject } from "react";
import type { StoreApi } from "zustand";
import { asFailure } from "../../api/errors";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { formatInt } from "../../i18n/format";
import { useApp, useAppStore, useClient } from "../../store/context";
import { beginNavigation } from "../../store/goto";
import type { AppState } from "../../store/app";
import { waitForIndexedFrame, watchGotoAnswer } from "../../store/gotoWait";
import { gotoTrace } from "../../store/gotoTrace";
import { focusVideo } from "../../store/videoFocus";
import { useFailureText } from "../EmptyState/EmptyState";
import { Tooltip } from "../Tooltip/Tooltip";
import { parseGoto } from "./goto";

/**
 * Focus rendu à la vue vidéo (inscrite auprès du store, `registerVideoFocus`) après un saut
 * réussi : les flèches font aussitôt un pas. Sans vue, le champ est simplement quitté (le focus
 * va au document).
 */
function releaseFocus(store: StoreApi<AppState>, input: HTMLInputElement | null): void {
  if (input === null || document.activeElement !== input) return;
  if (!focusVideo(store)) input.blur();
}

export function GotoField({
  inputRef,
  session,
  video,
  presIdx,
  onGo,
  onNotice,
}: {
  inputRef: RefObject<HTMLInputElement | null>;
  session: SessionId | null;
  video: number | null;
  presIdx: number | null;
  /** Image trouvée : la rendre courante. */
  onGo: (presIdx: number) => void;
  /** Message du refus (`null` : effacé). */
  onNotice: (text: string | null) => void;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const [draft, setDraft] = useState<string | null>(null);
  /** Nombre de modifications de la saisie : dit si elle a changé depuis une demande. */
  const edits = useRef(0);
  const pending = useApp((s) => s.gotoPending);
  const shown = draft ?? (presIdx === null ? "" : String(presIdx));

  const submit = (raw: string): void => {
    if (session === null || video === null) {
      const st = store.getState();
      gotoTrace("not-ready", { raw, session, video, state: st.session?.state ?? null, current: st.current });
      // Fichier pas encore prêt (ouverture, vidéo pas encore choisie) : le saut n'est pas fait, et
      // c'est dit (jamais perdu sans message).
      onNotice(t("goto-not-ready"));
      return;
    }
    const parsed = parseGoto(raw);
    if (!parsed.ok) {
      onNotice(t("goto-not-a-number", { value: raw.trim() }));
      // Image inchangée : les navigations en cours (frappes, F8, rapport) ne sont pas annulées.
      return;
    }
    // Réponse dépassée (navigation plus récente, autre session) : elle ne change ni l'image ni le
    // message. Sa saisie, si elle est encore là, laisse la place à l'image courante seulement si
    // l'image courante ou la session a changé depuis la demande (pas pour une simple demande plus
    // récente du même champ, dont la saisie est la même).
    const asked = store.getState();
    const holds = beginNavigation(store);
    /** Saisie rendue à l'image courante si l'image courante ou la session a changé depuis la demande. */
    const yieldDraft = (): void => {
      const now = store.getState();
      if (now.current !== asked.current || now.sessionId !== asked.sessionId) {
        setDraft((d) => (d === raw ? null : d));
      }
    };
    const dropped = (): boolean => {
      if (holds()) return false;
      const now = store.getState();
      gotoTrace("dropped", {
        currentChanged: now.current !== asked.current,
        askedCurrent: asked.current,
        current: now.current,
        sessionChanged: now.sessionId !== asked.sessionId,
      });
      yieldDraft();
      return true;
    };
    const askedEdits = edits.current;
    /**
     * Image trouvée : elle devient courante et le champ est quitté. Une valeur saisie depuis la
     * demande est la prochaine : elle reste, avec le focus (sinon l'Entrée suivante renverrait à
     * l'image courante, et les frappes suivantes iraient à la vue vidéo).
     */
    const land = (p: number): void => {
      const typing = edits.current !== askedEdits;
      if (!typing) setDraft(null);
      onGo(p);
      if (!typing) releaseFocus(store, inputRef.current);
    };
    const n = formatInt(parsed.presIdx, locale === "en" ? "en" : "fr");
    gotoTrace("asked", { presIdx: parsed.presIdx, session, video, current: asked.current });
    // Première réponse : indicateur si elle tarde, message si elle ne vient pas (Ruling 10 de M8c).
    const answered = watchGotoAnswer(store, { session, video, presIdx: parsed.presIdx }, holds, () => {
      yieldDraft();
      onNotice(t("goto-no-answer", { n }));
    });
    client.answer("goto_frame", { session, video, pres_idx: parsed.presIdx }).then(
      (g) => {
        gotoTrace("answer", { target: g.target.type });
        if (!answered() || dropped()) return;
        if (g.target.type === "frame") {
          onNotice(null);
          land(g.target.pres_idx);
        } else if (g.target.type === "none") {
          onNotice(t("goto-beyond-end", { n }));
        } else {
          // Pas encore indexée : le saut attend l'indexation au lieu d'être refusé.
          onNotice(null);
          waitForIndexedFrame(store, client, { session, video, presIdx: parsed.presIdx }, holds, {
            go: land,
            end: (e) => {
              gotoTrace("wait-end", { end: e.type });
              // Attente remplacée (Entrée répétée, autre geste) : même règle qu'une réponse dépassée.
              if (e.type === "cancelled") yieldDraft();
              else if (e.type === "none") onNotice(t("goto-beyond-end", { n }));
              else if (e.type === "stopped") onNotice(t("goto-index-stopped", { n }));
              else onNotice(failureText(asFailure(e.error)).message);
            },
          });
        }
      },
      (e: unknown) => {
        gotoTrace("answer-failed", { error: String(e) });
        if (!answered() || dropped()) return;
        const f = asFailure(e);
        onNotice(failureText(f).message);
      },
    );
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>): void => {
    if (e.key === "Enter") {
      e.preventDefault();
      submit(e.currentTarget.value);
    } else if (e.key === "Escape") {
      e.preventDefault();
      // Attente en cours : Échap l'annule aussi. La navigation vaut « dernière demande » (l'attente
      // et une réponse en vol ne valent plus) et l'indicateur est retiré, y compris à l'arrivée
      // (phase `landing`) : l'attente se retire elle-même, sans message ni autre saut.
      if (store.getState().gotoPending !== null) {
        beginNavigation(store);
        store.setState({ gotoPending: null });
      }
      setDraft(null);
      onNotice(null);
    }
  };

  const waiting = pending !== null && pending.session === session && pending.video === video ? pending : null;
  return (
    <>
      <label className="goto">
        <span>{t("goto")}</span>
        <Tooltip content={t("goto-tip")} shortcut="Ctrl+G">
          <input
            ref={inputRef}
            type="text"
            inputMode="numeric"
            className="goto-input mono"
            data-testid="goto-input"
            aria-label={t("goto-aria")}
            value={shown}
            aria-disabled={session === null || video === null || undefined}
            readOnly={session === null || video === null}
            onChange={(e) => {
              edits.current += 1;
              setDraft(e.target.value);
            }}
            onKeyDown={onKeyDown}
            onBlur={() => setDraft(null)}
          />
        </Tooltip>
      </label>
      {waiting !== null && (
        <div className="goto-pending" role="status" data-testid="goto-pending" data-target={waiting.presIdx}>
          {t("goto-pending", { n: formatInt(waiting.presIdx, locale === "en" ? "en" : "fr") })}
        </div>
      )}
    </>
  );
}
