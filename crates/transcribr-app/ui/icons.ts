// The icons on the buttons, drawn on 20 × 20 in the text's colour. In the
// page, `data-icon` on a button says which one goes first in it.

const ICONS = {
  /// A new one under a staff.
  "add-staff": '<path d="M3 4h14M3 7h14M3 10h14M10 13v5M7.5 15.5h5" />',
  /// This line goes together with the one above, or below.
  "group-above": '<path d="M3 13h14M3 16h14M3 3h14M10 11V6M7.5 8 10 5.5 12.5 8" />',
  "group-below": '<path d="M3 4h14M3 7h14M3 17h14M10 9v5M7.5 12l2.5 2.5L12.5 12" />',
  /// Cut between two staves.
  separate: '<path d="M4 4h12M4 16h12M3 10h2.5M8.7 10h2.6M14.5 10H17" />',
  /// Two staves of one instrument.
  brace: '<path d="M8 5h9M8 15h9M6 3C3.5 3 5.5 8.8 3 10c2.5 1.2.5 7 3 7" />',
  /// To another part.
  swap: '<path d="M4 7h11M12 4l3 3-3 3M16 13H5M8 10l-3 3 3 3" />',
  rename: '<path d="M4 16l.8-3.4L13 4.4a1.4 1.4 0 0 1 2 0l.6.6a1.4 1.4 0 0 1 0 2L7.4 15.2zM11.5 6l2.5 2.5" />',
  remove: '<path d="M4 6h12M8 6V4h4v2M5.5 6l.7 10h7.6l.7-10M8.5 9v4.5M11.5 9v4.5" />',
  /// A barline through the middle of a bar.
  "add-barline": '<path d="M3 5v10M17 5v10M10 3v14" /><path d="M5 10h2.5M12.5 10H15" />',
  /// The barline at that side goes.
  "join-previous": '<path d="M17 5v10M6 4v2M6 9v2M6 14v2M14 10H2.5M5 7.5 2.5 10 5 12.5" />',
  "join-next": '<path d="M3 5v10M14 4v2M14 9v2M14 14v2M6 10h11.5M15 7.5l2.5 2.5-2.5 2.5" />',
} as const;

export type IconName = keyof typeof ICONS;

function drawn(viewBox: string, inner: string): SVGSVGElement {
  const holder = document.createElement("span");
  holder.innerHTML = `<svg class="icon" viewBox="${viewBox}" aria-hidden="true">${inner}</svg>`;
  return holder.firstElementChild as SVGSVGElement;
}

export const icon = (name: IconName) => drawn("0 0 20 20", ICONS[name]);

/// Puts the icons on the buttons of the page.
export function placeIcons() {
  for (const node of document.querySelectorAll<HTMLElement>("[data-icon]")) {
    node.prepend(icon(node.dataset.icon as IconName));
  }
}

const THIN = (x: number) => `<path class="thin" d="M${x} 3v14" />`;
const THICK = (x: number) => `<path class="thick" d="M${x} 3v14" />`;
const DOTS = (x: number) => `<circle cx="${x}" cy="8" r="1.3" /><circle cx="${x}" cy="12" r="1.3" />`;

const BARLINES = {
  regular: THIN(14),
  double: THIN(12) + THIN(16),
  final: THIN(11.5) + THICK(16),
  repeat_start: THICK(10) + THIN(14) + DOTS(18),
  repeat_end: DOTS(10) + THIN(14) + THICK(18),
  repeat_both: DOTS(6) + THIN(10) + THICK(14) + THIN(18) + DOTS(22),
};

/// A barline, on a piece of staff.
export const barlineIcon = (kind: keyof typeof BARLINES) => {
  const svg = drawn("0 0 28 20", `<path class="staff" d="M1 3h26M1 6.5h26M1 10h26M1 13.5h26M1 17h26" />${BARLINES[kind]}`);
  svg.classList.add("barline-icon");
  return svg;
};
