// The settings, kept by the Rust side (see src/settings.rs) and shared by
// all windows, and the dialog to change them in.

import { el } from "./dom.js";
import { ACTION_IDS, ACTIONS, ActionId, changedKeys, isOwn, keyOf, PLACES, pressed, refusal, setKeys, shown } from "./keys.js";

type Appearance = "system" | "light" | "dark";
type SaveAs = "musescore" | "musicxml";

export interface Settings {
  appearance: Appearance;
  save_as: SaveAs;
  template: string | null;
  musescore: string | null;
  keys: Record<string, string>;
  /// Saved work last worked on, newest first.
  recent: string[];
  /// The MuseScore there is.
  found_musescore: string | null;
  template_missing: boolean;
}

type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
export const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

let now: Settings | null = null;
let invoke: Invoke;
/// The action whose key is being changed.
let setting: ActionId | null = null;

const dialog = () => $<HTMLDialogElement>("settings");

/// `failed` tells of what couldn't be done.
export function startSettings(call: Invoke) {
  invoke = call;
  $("settings-close").addEventListener("click", () => dialog().close());
  $("settings-reset-keys").addEventListener("click", () => change("set_keys", { keys: {} }));
  dialog().addEventListener("close", () => (setting = null));
  // Esc gives up on a new key before it closes the dialog.
  dialog().addEventListener("cancel", (e) => {
    if (setting) e.preventDefault();
  });
  document.addEventListener("keydown", takeKey, true);
}

export function takeSettings(settings: Settings) {
  now = settings;
  setKeys(settings.keys);
  if (dialog().open) render();
}

export function showSettings() {
  if (!now || document.querySelector("dialog[open]")) return;
  say("");
  render();
  dialog().showModal();
}

const say = (what: string) => ($("settings-problem").textContent = what);

async function change(cmd: string, args: Record<string, unknown>) {
  say("");
  try {
    // `null`: they changed their mind.
    const settings = await invoke<Settings | null>(cmd, args);
    if (settings) takeSettings(settings);
  } catch (e) {
    say(String(e));
    render();
  }
}

function segmented<T extends string>(id: string, choices: [T, string][], current: T, pick: (value: T) => void) {
  $(id).replaceChildren(
    ...choices.map(([value, label]) => {
      const b = el("button", { className: value === current ? "on" : "" }, label);
      b.dataset.value = value;
      b.setAttribute("aria-pressed", String(value === current));
      b.addEventListener("click", () => pick(value));
      return b;
    }),
  );
}

/// A file that is set, with buttons to pick another and to go without.
function fileField(id: string, path: string | null, none: string, clear: string, cmd: string) {
  const pick = el("button", {}, "Choose…");
  pick.addEventListener("click", () => change(cmd, { clear: false }));
  const row: HTMLElement[] = [el("span", { className: "file-name", title: path ?? "" }, path ? baseName(path) : none), pick];
  if (path) {
    const drop = el("button", { className: "link" }, clear);
    drop.addEventListener("click", () => change(cmd, { clear: true }));
    row.push(drop);
  }
  $(id).replaceChildren(...row);
}

function render() {
  const s = now!;
  segmented("set-appearance", [["system", "As the system"], ["light", "Light"], ["dark", "Dark"]], s.appearance, (appearance) =>
    change("set_appearance", { appearance }),
  );
  segmented("set-save-as", [["musescore", "MuseScore"], ["musicxml", "MusicXML"]], s.save_as, (saveAs) =>
    change("set_save_as", { saveAs }),
  );
  fileField("set-template", s.template, "None", "Don't use one", "pick_template");
  $("template-hint").textContent = s.template_missing
    ? "This file isn't there any more, so scores are saved without it."
    : "MuseScore files get its page size, fonts, spacing and title page. Instruments always come from the sheet you import, never from the template.";
  $("template-hint").classList.toggle("problem", s.template_missing);
  fileField("set-musescore", s.musescore ?? s.found_musescore, "Not found", "", "pick_musescore");
  if (!s.musescore) $("set-musescore").querySelector(".link")?.remove();
  else $("set-musescore").querySelector(".link")!.textContent = "Look for it instead";

  const places = Object.entries(PLACES) as [keyof typeof PLACES, string][];
  $("set-keys").replaceChildren(
    ...places.map(([place, title]) =>
      el("div", { className: "key-group" }, el("h4", {}, title), ...ACTION_IDS.filter((id) => ACTIONS[id].place === place).map(keyRow)),
    ),
  );
  $("settings-reset-keys").hidden = !ACTION_IDS.some(isOwn);
}

function keyRow(id: ActionId): HTMLElement {
  const waiting = setting === id;
  const { label } = ACTIONS[id];
  const key = el("button", { className: `key${waiting ? " on" : ""}`, title: "Click to change it" }, waiting ? "Press a key…" : shown(keyOf(id)));
  key.dataset.action = id;
  key.setAttribute("aria-label", `${label}: ${shown(keyOf(id))}`);
  key.addEventListener("click", () => {
    setting = waiting ? null : id;
    say("");
    render();
  });
  const row = el("div", { className: "key-row" }, el("span", {}, label));
  if (isOwn(id)) {
    const reset = el("button", { className: "link", title: `Back to ${shown(ACTIONS[id].usual)}` }, "Reset");
    reset.addEventListener("click", () => tryKey(id, ACTIONS[id].usual));
    row.append(reset);
  }
  row.append(key);
  return row;
}

function tryKey(id: ActionId, key: string) {
  const why = refusal(id, key);
  if (why) {
    say(why);
    return;
  }
  setting = null;
  change("set_keys", { keys: changedKeys(id, key) });
}

/// The next key pressed is the new one.
function takeKey(e: KeyboardEvent) {
  if (!setting) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape") {
    setting = null;
    say("");
    render();
    return;
  }
  if (e.altKey) say("Keys with Alt write other characters, so they can't be used.");
  const key = pressed(e);
  if (key) tryKey(setting, key);
}
