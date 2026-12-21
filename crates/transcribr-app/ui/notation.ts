// Draws single measures of MusicXML as SVG with Verovio (its wasm
// build, loaded once, the first time it's needed).

/// A measure to draw: MusicXML, and which of its measures it is (from 1).
/// Any others are there for the ties across its barlines.
export interface Snippet {
  musicxml: string;
  measure: number;
}

interface Toolkit {
  select(selection: Record<string, unknown>): boolean;
  setOptions(options: Record<string, unknown>): void;
  loadData(data: string): boolean;
  renderToSVG(page: number): string;
}

let toolkit: Promise<Toolkit> | null = null;

function load(): Promise<Toolkit> {
  // Paths kept in variables so TypeScript leaves the vendored modules
  // (copied into dist/vendor by scripts/copy-assets.mjs) alone.
  const wasm = "./vendor/verovio-module.mjs";
  const esm = "./vendor/verovio.mjs";
  return Promise.all([import(wasm), import(esm)]).then(async ([w, e]) => {
    const module = await w.default();
    const tk: Toolkit = new e.VerovioToolkit(module);
    tk.setOptions({
      svgViewBox: true,
      adjustPageHeight: true,
      adjustPageWidth: true,
      breaks: "none",
      header: "none",
      footer: "none",
      scale: 50,
      pageMarginTop: 20,
      pageMarginBottom: 20,
      pageMarginLeft: 20,
      pageMarginRight: 20,
    });
    return tk;
  });
}

/// The measure as SVG; a tie from or to another is left open, as at a
/// line break.
export async function renderSnippet({ musicxml, measure }: Snippet): Promise<string> {
  toolkit ??= load();
  const tk = await toolkit;
  tk.select({ measureRange: String(measure) });
  if (!tk.loadData(musicxml)) throw new Error("Verovio couldn't read it");
  return tk.renderToSVG(1);
}
