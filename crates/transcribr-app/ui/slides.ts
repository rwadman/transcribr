// Falls, doits, scoops and plops, which Verovio reads but doesn't draw:
// drawn onto its SVG, at the notes that have them.

const SLIDES = ["falloff", "doit", "scoop", "plop"] as const;

interface Slide {
  /// The note's id, in the MusicXML and in the SVG.
  id: string;
  kind: (typeof SLIDES)[number];
  wavy: boolean;
}

/// The MusicXML as Verovio can draw it, and the slides left to draw.
export function takeSlides(musicxml: string): { musicxml: string; slides: Slide[] } {
  // It knows "o" only by its other name.
  musicxml = musicxml.replaceAll("<open/>", "<open-string/>");
  if (!/<(falloff|doit|scoop|plop)\b/.test(musicxml)) return { musicxml, slides: [] };
  const doc = new DOMParser().parseFromString(musicxml, "application/xml");
  const slides: Slide[] = [];
  doc.querySelectorAll("note").forEach((note, i) => {
    for (const kind of SLIDES) {
      const slide = note.querySelector(`articulations > ${kind}`);
      if (!slide) continue;
      const id = `slide-${i}`;
      note.setAttribute("id", id);
      slides.push({ id, kind, wavy: slide.getAttribute("line-type") === "wavy" });
    }
  });
  return { musicxml: new XMLSerializer().serializeToString(doc), slides };
}

/// Where a glyph is drawn.
function origin(use: Element): { x: number; y: number } | null {
  const at = use.getAttribute("transform")?.match(/translate\((-?[\d.]+), (-?[\d.]+)\)/);
  return at ? { x: Number(at[1]), y: Number(at[2]) } : null;
}

/// Draws `slides` in Verovio's `svg`: each from its notehead (past its
/// dot), or up to it (before its accidental). Notes in measures that
/// aren't shown are passed over.
export function drawSlides(svg: Element, slides: Slide[]) {
  const lines = [...svg.querySelectorAll(".staff > path")]
    .slice(0, 2)
    .map((p) => Number(p.getAttribute("d")?.match(/^M\S+ (\S+)/)?.[1]));
  const sp = lines[1] - lines[0];
  if (!(sp > 0)) return;
  for (const { id, kind, wavy } of slides) {
    const note = svg.querySelector(`[id="${id}"]`);
    const use = note?.querySelector(".notehead use");
    const head = use && origin(use);
    if (!note || !head) continue;
    const after = kind === "falloff" || kind === "doit";
    // Down the page, going away from the note.
    const down = kind === "falloff" || kind === "scoop" ? 1 : -1;
    const side = after ? 1 : -1;
    let x: number;
    if (after) {
      // A whole note's head is wider than the others.
      const whole = /#E0A2/.test(use.getAttribute("xlink:href") ?? "");
      const dots = [...note.querySelectorAll("ellipse")].map((e) => Number(e.getAttribute("cx")) + 0.2 * sp);
      x = Math.max(head.x + (whole ? 1.7 : 1.2) * sp, ...dots);
    } else {
      const accidentals = [...note.querySelectorAll(".accid use")].flatMap((u) => origin(u)?.x ?? []);
      x = Math.min(head.x, ...accidentals);
    }
    x += side * 0.25 * sp;
    const at = (dx: number, dy: number) => `${(x + side * dx * sp).toFixed(1)} ${(head.y + down * dy * sp).toFixed(1)}`;
    let d = `M${at(0, 0)}`;
    if (wavy) {
      // Four waves along a slope of 45°, bulging to either side in turn.
      const step = 0.4;
      for (let i = 0; i < 4; i++) {
        const [from, bulge] = [i * step, i % 2 ? -0.22 : 0.22];
        d += ` Q${at(from + step / 2 + bulge, from + step / 2 - bulge)} ${at(from + step, from + step)}`;
      }
    } else {
      d += ` Q${at(0.9, 0.1)} ${at(1.2, 1.6)}`;
    }
    const path = svg.ownerDocument.createElementNS("http://www.w3.org/2000/svg", "path");
    const look = { class: `slide ${kind}`, d, fill: "none", stroke: "currentColor", "stroke-width": String(0.16 * sp), "stroke-linecap": "round" };
    for (const [name, value] of Object.entries(look)) path.setAttribute(name, value);
    note.append(path);
  }
}
