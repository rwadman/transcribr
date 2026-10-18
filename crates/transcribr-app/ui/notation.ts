// Draws one-measure MusicXML snippets as SVG with Verovio (its wasm
// build, loaded once, the first time it's needed).

interface Toolkit {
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

/// The measure in `musicxml` as SVG.
export async function renderMusicXml(musicxml: string): Promise<string> {
  toolkit ??= load();
  const tk = await toolkit;
  if (!tk.loadData(musicxml)) throw new Error("Verovio couldn't read it");
  return tk.renderToSVG(1);
}
