import { fireEvent, render } from "@testing-library/react";
import { useRef } from "react";
import { expect, test } from "vitest";
import { matchesKeys, useShortcuts, type Shortcut } from "./useShortcuts";

function Harness({ list }: { list: Shortcut[] }) {
  useShortcuts(list);
  return <input aria-label="field" />;
}

test("shortcuts match modifiers exactly and digits by physical key", () => {
  const ev = (o: Partial<KeyboardEventInit>) => new KeyboardEvent("keydown", o);
  expect(matchesKeys("Ctrl+1", ev({ key: "&", code: "Digit1", ctrlKey: true }))).toBe(true);
  expect(matchesKeys("Ctrl+1", ev({ key: "1", code: "Numpad1", ctrlKey: true }))).toBe(true);
  expect(matchesKeys("Ctrl+1", ev({ key: "1", code: "Digit1", ctrlKey: true, shiftKey: true }))).toBe(
    false,
  );
  expect(matchesKeys("Alt+2", ev({ key: "é", code: "Digit2", altKey: true }))).toBe(true);
  expect(matchesKeys("Alt+2", ev({ key: "2", code: "Digit2" }))).toBe(false);
  expect(matchesKeys("Ctrl+O", ev({ key: "o", code: "KeyO", ctrlKey: true }))).toBe(true);
  expect(matchesKeys("Ctrl+Shift+O", ev({ key: "O", code: "KeyO", ctrlKey: true, shiftKey: true }))).toBe(
    true,
  );
  expect(matchesKeys("F8", ev({ key: "F8", code: "F8" }))).toBe(true);
  expect(matchesKeys("Ctrl+,", ev({ key: ",", code: "Comma", ctrlKey: true }))).toBe(true);
});

test("shortcuts run outside input fields and respect enabled", () => {
  const ran: string[] = [];
  let enabled = true;
  const { getByLabelText } = render(
    <Harness
      list={[
        { keys: "Ctrl+1", run: () => ran.push("c1") },
        { keys: "Alt+2", run: () => ran.push("a2"), enabled: () => enabled },
      ]}
    />,
  );
  fireEvent.keyDown(document.body, { key: "1", code: "Digit1", ctrlKey: true });
  fireEvent.keyDown(document.body, { key: "2", code: "Digit2", altKey: true });
  enabled = false;
  fireEvent.keyDown(document.body, { key: "2", code: "Digit2", altKey: true });
  // Focus dans un champ de saisie : raccourcis inactifs.
  fireEvent.keyDown(getByLabelText("field"), { key: "1", code: "Digit1", ctrlKey: true });
  expect(ran).toEqual(["c1", "a2"]);
});

test("a handled shortcut prevents the browser default", () => {
  render(<Harness list={[{ keys: "Ctrl+1", run: () => undefined }]} />);
  const handled = fireEvent.keyDown(document.body, { key: "1", code: "Digit1", ctrlKey: true });
  const ignored = fireEvent.keyDown(document.body, { key: "3", code: "Digit3", ctrlKey: true });
  // `fireEvent` rend faux si `preventDefault` a été appelé.
  expect(handled).toBe(false);
  expect(ignored).toBe(true);
});

test("shortcuts are silent while a modal dialog is open", () => {
  const ran: string[] = [];
  const list = [{ keys: "F8", run: () => ran.push("f8") }];
  const { rerender } = render(
    <>
      <Harness list={list} />
      <div role="alertdialog" aria-modal="true" />
    </>,
  );
  fireEvent.keyDown(document.body, { key: "F8" });
  expect(ran).toEqual([]);
  // Coque inerte derrière un dialogue : rien non plus depuis un de ses éléments.
  rerender(
    <div inert>
      <Harness list={list} />
      <button type="button">inside</button>
    </div>,
  );
  fireEvent.keyDown(document.querySelector("button") as HTMLElement, { key: "F8" });
  expect(ran).toEqual([]);
  rerender(<Harness list={list} />);
  fireEvent.keyDown(document.body, { key: "F8" });
  expect(ran).toEqual(["f8"]);
});

function Scoped({ inner, outer }: { inner: () => void; outer: () => void }) {
  const ref = useRef<HTMLDivElement | null>(null);
  useShortcuts([{ keys: "Ctrl+G", run: outer }]);
  useShortcuts([{ keys: "Ctrl+G", run: inner }], ref);
  return (
    <>
      <div ref={ref} tabIndex={0} aria-label="view" />
      <button type="button">outside</button>
    </>
  );
}

test("scoped shortcuts run only with the focus in their element, before the window ones", () => {
  const ran: string[] = [];
  const { getByLabelText, getByRole } = render(<Scoped inner={() => ran.push("view")} outer={() => ran.push("window")} />);
  fireEvent.keyDown(getByLabelText("view"), { key: "g", code: "KeyG", ctrlKey: true });
  fireEvent.keyDown(getByRole("button", { name: "outside" }), { key: "g", code: "KeyG", ctrlKey: true });
  expect(ran).toEqual(["view", "window"]);
});
