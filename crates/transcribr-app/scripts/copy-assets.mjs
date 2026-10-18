// Copies the page, its stylesheet and Verovio (ESM build, wasm inlined)
// next to the compiled TypeScript in dist/.
import { copyFileSync, mkdirSync } from "node:fs";

mkdirSync("dist/vendor", { recursive: true });
for (const file of ["index.html", "style.css"]) {
  copyFileSync(`ui/${file}`, `dist/${file}`);
}
for (const file of ["verovio-module.mjs", "verovio.mjs"]) {
  copyFileSync(`node_modules/verovio/dist/${file}`, `dist/vendor/${file}`);
}
