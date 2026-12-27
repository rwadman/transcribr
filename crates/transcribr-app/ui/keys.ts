// The keys that can be changed in Settings: what each does, where, and
// which key it is now. Keys that go with what they write (note letters,
// digits, arrows, Esc, Enter, ⌫ and the tuplets' ⌘2–⌘9) are fixed.

/// Where a key works: everywhere, while checking bars or notes, only one
/// of those, or while writing a bar.
type Place = "app" | "checking" | "bars" | "notes" | "writing";

export const PLACES: Record<Place, string> = {
  app: "Anywhere",
  checking: "Checking the bars or notes",
  bars: "Checking the bars",
  notes: "Checking the notes",
  writing: "Writing a bar",
};

interface Action {
  place: Place;
  label: string;
  usual: string;
}

const action = (place: Place, label: string, usual: string): Action => ({ place, label, usual });

/// "Mod" is ⌘, or Ctrl where there is none. Shift is said only with a
/// letter: for others it's how they are typed.
export const ACTIONS = {
  new_window: action("app", "New window", "Mod+N"),
  open: action("app", "Open…", "Mod+O"),
  save: action("app", "Save progress", "Mod+S"),
  settings: action("app", "Settings…", "Mod+,"),
  draw_line: action("bars", "Draw in a missed line", "L"),
  split: action("bars", "Add a barline", "B"),
  join: action("bars", "Join with the next bar", "J"),
  blend: action("notes", "Switch between scan and rendered", "R"),
  write: action("notes", "Write the bar yourself", "E"),
  copy: action("notes", "Copy another bar", "S"),
  reuse: action("notes", "Reuse in other bars", "A"),
  add: action("writing", "Add a note", "N"),
  rest: action("writing", "Note or rest", "R"),
  dot: action("writing", "Dot", "."),
  tie: action("writing", "Tie to the next note", "T"),
  respell: action("writing", "Spell it the other way (G♯, A♭)", "J"),
  longer: action("writing", "Twice as long", "W"),
  shorter: action("writing", "Half as long", "Q"),
  next_longer: action("writing", "Next longer value", "Shift+W"),
  next_shorter: action("writing", "Next shorter value", "Shift+Q"),
  staccato: action("writing", "Staccato", "Shift+S"),
  tenuto: action("writing", "Tenuto", "Shift+N"),
  accent: action("writing", "Accent", "Shift+V"),
  marcato: action("writing", "Marcato", "Shift+O"),
  // Last, so that a key someone has given to something else stays its.
  next_unsure: action("checking", "Next bar to check", "N"),
  previous_unsure: action("checking", "Previous bar to check", "P"),
} satisfies Record<string, Action>;

export type ActionId = keyof typeof ACTIONS;
export const ACTION_IDS = Object.keys(ACTIONS) as ActionId[];

export const isMac = /^Mac/.test(navigator.platform);

/// Those changed, by what they do.
let own: Partial<Record<ActionId, string>> = {};

export const keyOf = (id: ActionId) => own[id] ?? ACTIONS[id].usual;
export const isOwn = (id: ActionId) => keyOf(id) !== ACTIONS[id].usual;

/// Those changed, with `id` on `key`, or on its usual one.
export function changedKeys(id: ActionId, key: string | null): Record<string, string> {
  const { [id]: _, ...others } = own;
  return key === null || key === ACTIONS[id].usual ? others : { ...others, [id]: key };
}

/// The key pressed, as it's written here; `null` for one that isn't a
/// key by itself or can't be used.
export function pressed(e: KeyboardEvent): string | null {
  if (e.altKey || ["Shift", "Meta", "Control", "Alt", "AltGraph", "CapsLock", "Dead", "Unidentified"].includes(e.key)) {
    return null;
  }
  const mod = e.metaKey || e.ctrlKey ? "Mod+" : "";
  if (e.key.length > 1) return mod + (e.shiftKey ? "Shift+" : "") + e.key;
  const key = e.key === "=" ? "+" : e.key === " " ? "Space" : e.key.toUpperCase();
  const letter = key.toLowerCase() !== key;
  return mod + (letter && e.shiftKey ? "Shift+" : "") + key;
}

/// As people know it: "⇧⌘S", or "Ctrl+Shift+S".
export function shown(key: string): string {
  const parts = key === "+" || key.endsWith("++") ? [...key.slice(0, -1).split("+").filter(Boolean), "+"] : key.split("+");
  const last = parts.pop()!;
  const has = (part: string) => parts.includes(part);
  if (isMac) return (has("Shift") ? "⇧" : "") + (has("Mod") ? "⌘" : "") + last;
  return [...(has("Mod") ? ["Ctrl"] : []), ...(has("Shift") ? ["Shift"] : []), last].join("+");
}

/// Whether keys for `a` work while `place` is what's being done.
const worksIn = (a: Place, place: Place) => a === place || (a === "checking" && (place === "bars" || place === "notes"));
const meets = (a: Place, b: Place) => a === "app" || b === "app" || worksIn(a, b) || worksIn(b, a);

/// What `e` does while `place` is what's being done.
export function actionOf(e: KeyboardEvent, place: Place): ActionId | null {
  const key = pressed(e);
  return ACTION_IDS.find((id) => worksIn(ACTIONS[id].place, place) && keyOf(id) === key) ?? null;
}

/// Why `key` can't be `id`'s, or `null` if it can.
export function refusal(id: ActionId, key: string): string | null {
  const { place } = ACTIONS[id];
  const last = key.replace(/^(Mod\+)?(Shift\+)?/, "");
  if (last.length > 1 && last !== "Space" && !/^F\d+$/.test(last)) return `${shown(key)} is always the same key.`;
  if (/^[0-9]$/.test(last)) return "The digits pick readings, values and tuplets.";
  if (key.startsWith("Mod+")) {
    if (/^[ACHMQVWXYZ+-]$/.test(last)) return `${shown(key)} is the system's.`;
  } else if (place === "app" && last.length === 1) {
    return `This one works while you type too, so it needs ${isMac ? "⌘" : "Ctrl"}.`;
  } else if (place === "writing" && /^[A-G]$/.test(last)) {
    return "The letters A to G write notes.";
  } else if (last === "Space") {
    return "Space presses the button you're at.";
  }
  if (key === "?") return "? always lists the keys.";
  if (place === "writing" && key === "+" && id !== "tie") return "+ always ties.";
  const other = ACTION_IDS.find((o) => o !== id && meets(ACTIONS[o].place, place) && keyOf(o) === key);
  return other ? `${shown(key)} is already “${ACTIONS[other].label}”.` : null;
}

/// Takes the keys that have been changed, and shows them wherever they're
/// named.
export function setKeys(keys: Record<string, string>) {
  own = Object.fromEntries(ACTION_IDS.filter((id) => keys[id]).map((id) => [id, keys[id]]));
  labelKeys();
}

/// Writes the keys into what names them under `root`: `<kbd data-key>`
/// (or `data-combo`, for a fixed one), and the tooltips of what has
/// `data-tip` and `data-tip-key` (or `data-tip-combo`).
export function labelKeys(root: ParentNode = document) {
  for (const kbd of root.querySelectorAll<HTMLElement>("kbd[data-key], kbd[data-combo]")) {
    const { key, combo } = kbd.dataset;
    kbd.textContent = shown(key ? keyOf(key as ActionId) : combo!);
  }
  for (const node of root.querySelectorAll<HTMLElement>("[data-tip]")) {
    const { tip, tipKey, tipCombo } = node.dataset;
    node.title = `${tip} (${shown(tipKey ? keyOf(tipKey as ActionId) : tipCombo!)})`;
  }
}
