import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useRef, type JSX } from "react";
import { describe, expect, test, vi } from "vitest";
import { renderWithApp } from "../../test/render";
import { ErrorDialog } from "../ErrorDialog/ErrorDialog";
import { ExportDialog } from "../ExportDialog/ExportDialog";
import { TransportFailure } from "../../api/errors";
import { restoreFocus, trapTab, useAnyModal, useModal } from "./modal";

function Shell({ children }: { children: JSX.Element | null }): JSX.Element {
  const modal = useAnyModal();
  return (
    <>
      <div data-testid="behind" inert={modal}>
        <button>derrière</button>
      </div>
      {children}
    </>
  );
}

function Probe(): null {
  useModal();
  return null;
}

/** Rend le focus à `el` comme le fait un dialogue à sa fermeture, l'écran encore inerte. */
function restoreFocusFrom(el: HTMLElement): void {
  (document.activeElement as HTMLElement | null)?.blur();
  restoreFocus(el);
  expect(document.activeElement).not.toBe(el);
}

describe("modal convention", () => {
  test("the screen behind is inert while any dialog is mounted, export included", () => {
    const state = { sessionId: 1 };
    const { rerender } = renderWithApp(<Shell>{null}</Shell>, { state });
    expect(screen.getByTestId("behind")).not.toHaveAttribute("inert");
    rerender(
      <Shell>
        <ExportDialog session={1} source={{ kind: "report", filter: {}, count: 3 }} onClose={() => {}} />
      </Shell>,
    );
    expect(screen.getByTestId("behind")).toHaveAttribute("inert");
    rerender(<Shell>{null}</Shell>);
    expect(screen.getByTestId("behind")).not.toHaveAttribute("inert");
  });

  test("two dialogs keep the screen inert until the last one closes", () => {
    const { rerender } = render(
      <Shell>
        <>
          <Probe />
          <Probe />
        </>
      </Shell>,
    );
    expect(screen.getByTestId("behind")).toHaveAttribute("inert");
    rerender(
      <Shell>
        <Probe />
      </Shell>,
    );
    expect(screen.getByTestId("behind")).toHaveAttribute("inert");
    rerender(<Shell>{null}</Shell>);
    expect(screen.getByTestId("behind")).not.toHaveAttribute("inert");
  });

  test("closing a dialog never focuses an element gone from the document", () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    const { unmount } = renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 3 }} onClose={() => {}} />, {
      state: { sessionId: 1 },
    });
    expect(document.activeElement).not.toBe(opener);
    // L'élément d'origine quitte le document avant la fermeture : jamais refocalisé.
    opener.remove();
    const focus = vi.spyOn(opener, "focus");
    unmount();
    expect(focus).not.toHaveBeenCalled();
  });

  test("closing the error dialog gives the focus back to its opener", () => {
    const opener = document.createElement("button");
    document.body.append(opener);
    opener.focus();
    const { unmount } = renderWithApp(<ErrorDialog error={new TransportFailure("other", "x")} onClose={() => {}} />);
    expect(document.activeElement).not.toBe(opener);
    unmount();
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });

  test("tab wraps inside the dialog in both directions", () => {
    function Box(): JSX.Element {
      const root = useRef<HTMLDivElement>(null);
      return (
        <div ref={root} onKeyDown={(e) => trapTab(e, root.current)}>
          <button>a</button>
          <input type="radio" name="r" defaultChecked />
          <input type="radio" name="r" />
          <button>b</button>
        </div>
      );
    }
    render(<Box />);
    const [a, b] = [screen.getByText("a"), screen.getByText("b")];
    b.focus();
    fireEvent.keyDown(b, { key: "Tab" });
    expect(document.activeElement).toBe(a);
    fireEvent.keyDown(a, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(b);
  });

  test("focus comes back to an opener of an inert screen once the screen is active again", async () => {
    const { rerender } = renderWithApp(
      <Shell>
        <ErrorDialog error={new TransportFailure("other", "x")} onClose={() => {}} />
      </Shell>,
    );
    const opener = screen.getByText("derrière");
    expect(screen.getByTestId("behind")).toHaveAttribute("inert");
    // Le dialogue a été ouvert depuis le bouton de l'écran (désormais inerte).
    restoreFocusFrom(opener);
    rerender(<Shell>{null}</Shell>);
    await waitFor(() => expect(document.activeElement).toBe(opener));
  });

  test("restore_focus_observer_disconnects_on_unmount", async () => {
    // Observateurs créés par `restoreFocus` (et eux seuls), pour suivre leur déconnexion.
    const made: { disconnected: boolean }[] = [];
    const Real = MutationObserver;
    class Tracked extends Real {
      readonly state = { disconnected: false };
      constructor(cb: MutationCallback) {
        super(cb);
        made.push(this.state);
      }
      override disconnect(): void {
        this.state.disconnected = true;
        super.disconnect();
      }
    }
    const { rerender } = renderWithApp(
      <Shell>
        <ErrorDialog error={new TransportFailure("other", "x")} onClose={() => {}} />
      </Shell>,
    );
    const opener = screen.getByText("derrière");
    vi.stubGlobal("MutationObserver", Tracked);
    try {
      restoreFocusFrom(opener);
    } finally {
      vi.stubGlobal("MutationObserver", Real);
    }
    expect(made).toHaveLength(1);
    // L'écran inerte est démonté avant de redevenir actif : l'observateur est déconnecté.
    rerender(<ErrorDialog error={new TransportFailure("other", "x")} onClose={() => {}} />);
    expect(screen.queryByTestId("behind")).toBeNull();
    await waitFor(() => expect(made[0]?.disconnected).toBe(true));
    expect(document.activeElement).not.toBe(opener);
  });
});
