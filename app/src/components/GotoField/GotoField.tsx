// Champ « Aller à » (Thumbnails.dc.html, NAV.GOTO.01) : index de présentation, validé par Entrée.
// Le moteur dit si l'image existe (`goto_frame`) ; une valeur non numérique, au-delà de la dernière
// image ou pas encore indexée est refusée avec un message, l'image courante ne change pas. Hors
// saisie, le champ montre l'image courante ; Échap rend cette valeur. Après un saut réussi le focus
// quitte le champ (vue vidéo) ; après un refus il y reste, avec son message.
import type { SessionId } from "@contract";
import { useState, type JSX, type KeyboardEvent, type RefObject } from "react";
import { asFailure } from "../../api/errors";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { formatInt } from "../../i18n/format";
import { useAppStore, useClient } from "../../store/context";
import { beginNavigation } from "../../store/goto";
import { useFailureText } from "../EmptyState/EmptyState";
import { Tooltip } from "../Tooltip/Tooltip";
import { parseGoto } from "./goto";

/**
 * Focus rendu à la vue vidéo (élément `data-video-focus`) après un saut réussi : les flèches font
 * aussitôt un pas. Sans vue, le champ est simplement quitté (le focus va au document).
 */
function releaseFocus(input: HTMLInputElement | null): void {
  if (input === null || document.activeElement !== input) return;
  const view = document.querySelector<HTMLElement>("[data-video-focus]");
  if (view !== null) view.focus();
  else input.blur();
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
  const shown = draft ?? (presIdx === null ? "" : String(presIdx));

  const submit = (raw: string): void => {
    if (session === null || video === null) return;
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
    const dropped = (): boolean => {
      if (holds()) return false;
      const now = store.getState();
      if (now.current !== asked.current || now.sessionId !== asked.sessionId) {
        setDraft((d) => (d === raw ? null : d));
      }
      return true;
    };
    const n = formatInt(parsed.presIdx, locale === "en" ? "en" : "fr");
    client.answer("goto_frame", { session, video, pres_idx: parsed.presIdx }).then(
      (g) => {
        if (dropped()) return;
        if (g.target.type === "frame") {
          setDraft(null);
          onNotice(null);
          onGo(g.target.pres_idx);
          releaseFocus(inputRef.current);
        } else {
          onNotice(t(g.target.type === "none" ? "goto-beyond-end" : "goto-not-indexed", { n }));
        }
      },
      (e: unknown) => {
        if (dropped()) return;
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
      setDraft(null);
      onNotice(null);
    }
  };

  return (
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
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
          onBlur={() => setDraft(null)}
        />
      </Tooltip>
    </label>
  );
}
