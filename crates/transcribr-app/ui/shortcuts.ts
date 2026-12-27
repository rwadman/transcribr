// The list of all keys, opened with "?".

import { el } from "./dom.js";
import { ACTION_IDS, ACTIONS, keyOf, PLACES, shown } from "./keys.js";

type Place = keyof typeof PLACES;

/// The keys that are always the same.
const FIXED: Record<Place, [keys: string[], what: string][]> = {
  app: [
    [["Mod+Z"], "Undo"],
    [["Mod+Shift+Z"], "Redo"],
    [["Mod++", "Mod+-", "Mod+0"], "Larger, smaller, usual size"],
    [["?"], "This list"],
  ],
  checking: [[["←", "→"], "The bar before or after"]],
  bars: [
    [["↑", "↓"], "The staff above or below"],
    [["↵"], "This bar is right"],
    [["⌫"], "Remove what is selected"],
    [["Esc"], "Select nothing"],
  ],
  notes: [
    [["1–9"], "Take that reading"],
    [["0"], "An empty bar"],
  ],
  writing: [
    [["A–G"], "Write a note"],
    [["⇧A–⇧G"], "Add it to the chord"],
    [["2–7"], "Note value"],
    [["0"], "Note or rest"],
    [["←", "→"], "The note before or after"],
    [["↑", "↓"], "A semitone up or down"],
    [["Mod+↑", "Mod+↓"], "An octave up or down"],
    [["Mod+2", "Mod+9"], "Tuplets, of 2 to 9"],
    [["⌫"], "Remove the note"],
    [["↵"], "Use the bar"],
    [["Esc"], "Leave it as it was"],
  ],
};

const dialog = () => document.getElementById("shortcuts") as HTMLDialogElement;

export function showShortcuts() {
  if (document.querySelector("dialog[open]")) return;
  const row = (keys: string[], what: string) =>
    el("div", { className: "key-row" }, el("span", {}, what), el("span", { className: "row-keys" }, ...keys.map((k) => el("kbd", {}, k))));
  document.getElementById("shortcut-list")!.replaceChildren(
    ...(Object.entries(PLACES) as [Place, string][]).map(([place, title]) =>
      el(
        "div",
        { className: "key-group" },
        el("h4", {}, title),
        ...FIXED[place].map(([keys, what]) => row(keys.map(shown), what)),
        ...ACTION_IDS.filter((id) => ACTIONS[id].place === place).map((id) => row([shown(keyOf(id))], ACTIONS[id].label)),
      ),
    ),
  );
  dialog().showModal();
}

export function startShortcuts() {
  document.getElementById("shortcuts-close")!.addEventListener("click", () => dialog().close());
}
