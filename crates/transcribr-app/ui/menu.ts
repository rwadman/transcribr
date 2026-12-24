// A menu of pictures under a button: a native one can only show text.

import { el } from "./dom.js";

export interface Choice {
  value: string;
  /// As SVG.
  drawn: string;
  /// In full, for the tooltip.
  name: string;
  /// Under the picture; on a row of its own, its key.
  caption?: string;
  /// On a row of its own, with its name in full.
  wide?: boolean;
}

export interface Menu {
  choices: Choice[];
  columns: number;
  current: string;
  pick: (value: string) => void;
  /// A field for what isn't among the choices.
  other?: { placeholder: string; label: string; take: (typed: string) => void };
}

let close: ((refocus?: boolean) => void) | null = null;

export const closeMenu = () => close?.();

/// Opens `menu` under `anchor`, or closes it if it's open there.
export function openMenu(anchor: HTMLElement, menu: Menu) {
  const wasOpen = anchor.getAttribute("aria-expanded") === "true";
  closeMenu();
  if (wasOpen) return;

  const items = menu.choices.map((c) => {
    const face = el("span", { className: "picture" });
    face.innerHTML = c.drawn;
    const item = el(
      "button",
      { className: `choice${c.wide ? " wide" : ""}${c.value === menu.current ? " on" : ""}`, title: c.name },
      ...(c.drawn ? [face] : []),
      el("span", { className: "caption" }, c.wide ? c.name : c.caption ?? c.name),
      ...(c.wide && c.caption ? [el("kbd", {}, c.caption)] : []),
    );
    item.dataset.value = c.value;
    item.setAttribute("role", "menuitemradio");
    item.setAttribute("aria-checked", String(c.value === menu.current));
    item.addEventListener("click", () => {
      close?.(true);
      if (c.value !== menu.current) menu.pick(c.value);
    });
    return item;
  });
  const list = el("div", { className: "picture-menu" }, ...items);
  list.setAttribute("role", "menu");
  list.style.gridTemplateColumns = `repeat(${menu.columns}, 48px)`;
  const { other } = menu;
  if (other) {
    const field = el("input", { type: "text", placeholder: other.placeholder, ariaLabel: other.label });
    const take = () => {
      const typed = field.value.trim();
      close?.(true);
      if (typed) other.take(typed);
    };
    field.addEventListener("keydown", (e) => {
      if (e.key === "Enter") take();
    });
    field.addEventListener("change", take);
    list.append(el("label", { className: "other" }, `${other.label} `, field));
  }

  document.body.append(list);
  const at = anchor.getBoundingClientRect();
  list.style.top = `${at.bottom + 4}px`;
  list.style.left = `${Math.max(8, Math.min(at.right, innerWidth - 8) - list.offsetWidth)}px`;
  anchor.setAttribute("aria-expanded", "true");

  const outside = (e: Event) => {
    if (!list.contains(e.target as Node) && !anchor.contains(e.target as Node)) close?.();
  };
  close = (refocus = false) => {
    close = null;
    document.removeEventListener("mousedown", outside, true);
    window.removeEventListener("resize", closeMenu);
    anchor.setAttribute("aria-expanded", "false");
    list.remove();
    if (refocus) anchor.focus();
  };
  document.addEventListener("mousedown", outside, true);
  window.addEventListener("resize", closeMenu);
  // Keys are the menu's while it's open, not shortcuts.
  list.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey) return;
    e.stopPropagation();
    if (e.key === "Escape") close?.(true);
    const now = items.indexOf(document.activeElement as HTMLButtonElement);
    const by = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: menu.columns, ArrowUp: -menu.columns }[e.key];
    if (by === undefined || now < 0) return;
    e.preventDefault();
    items[Math.max(0, Math.min(items.length - 1, now + by))].focus();
  });
  (items.find((i) => i.classList.contains("on")) ?? items[0]).focus();
}
