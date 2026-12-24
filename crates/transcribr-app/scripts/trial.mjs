// Runs the real app, driven by a script instead of by hand: a build with an
// identity of its own ("transcribr-trial"), so it shares no settings with an
// installed one, whose page runs `steps.js` in every window. Nothing takes the
// mouse, the keyboard or the front, and it works with the screen locked.
//
//   npm run build && npm run trial -- steps.js [file to open…]
//
// The steps are an ES module that exports a function by default. It is given
//   label    the window's ("main", "work-1"…)
//   invoke   calls the app's commands
//   until    waits for something (a function) to be true
//   note     (name, value) reports something; it's printed at the end
//   noted    what all windows have reported, by "label name"
// and the run is over when the main window's is done, or after a minute
// ($TRIAL_SECONDS). System dialogs (open, save, unsaved work) can't be answered:
// leave them out. macOS only, for now.
//
// The build is optimized, as reading music is far too slow otherwise: the first
// takes some minutes, later ones half a minute.

import { execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";

const [steps, ...files] = process.argv.slice(2);
if (!steps || process.platform !== "darwin") {
  console.error("usage (on macOS): npm run trial -- steps.js [file…]");
  process.exit(2);
}
const ID = "com.transcribr.trial";

// The page, with the steps in it. What they report goes through the
// settings, the one thing a page can have written to a file.
const dir = mkdtempSync(join(tmpdir(), "transcribr-trial-"));
const dist = join(dir, "dist");
cpSync("dist", dist, { recursive: true });
cpSync(resolve(steps), join(dist, "trial-steps.js"));
writeFileSync(
  join(dist, "trial.js"),
  `import steps from "./trial-steps.js";
const { core: { invoke }, webviewWindow } = window.__TAURI__;
const { label } = webviewWindow.getCurrentWebviewWindow();
const noted = async () => (await invoke("settings")).keys;
const note = async (name, value) =>
  void (await invoke("set_keys", { keys: { ...(await noted()), [label + " " + name]: JSON.stringify(value) ?? "null" } }));
const until = async (ready) => {
  while (!(await ready())) await new Promise((r) => setTimeout(r, 100));
};
addEventListener("error", (e) => note("error", e.message));
try {
  await steps({ label, invoke, until, note, noted });
  await note("done", true);
} catch (e) {
  await note("failed", String(e?.stack ?? e));
}
`,
);
const index = readFileSync(join(dist, "index.html"), "utf8");
writeFileSync(join(dist, "index.html"), index.replace("</head>", '<script type="module" src="trial.js"></script></head>'));

const { app } = JSON.parse(readFileSync("tauri.conf.json", "utf8"));
const config = {
  identifier: ID,
  productName: "transcribr-trial",
  build: { frontendDist: dist, beforeBuildCommand: "" },
  // Else a page that can't be seen comes to a halt.
  app: { windows: app.windows.map((w) => ({ ...w, focus: false, backgroundThrottling: "disabled" })) },
};
writeFileSync(join(dir, "config.json"), JSON.stringify(config));
const models = existsSync("models/detector.onnx") ? ["--config", "tauri.model.json"] : [];
execFileSync("cargo", ["tauri", "build", "--bundles", "app", ...models, "--config", join(dir, "config.json")], {
  stdio: ["ignore", "ignore", "inherit"],
});

const folder = join(homedir(), "Library/Application Support", ID);
const settings = join(folder, "settings.json");
mkdirSync(folder, { recursive: true });
writeFileSync(settings, "{}");
const child = spawn(
  "../../target/release/bundle/macos/transcribr-trial.app/Contents/MacOS/transcribr-app",
  files.map((f) => resolve(f)),
  { stdio: "inherit" },
);
const seconds = Number(process.env.TRIAL_SECONDS ?? 60);
const read = () => {
  try {
    return JSON.parse(readFileSync(settings, "utf8")).keys ?? {};
  } catch {
    return {};
  }
};
const over = () => child.exitCode !== null || ["main done", "main failed"].some((k) => k in read());
for (let t = 0; t < seconds * 10 && !over(); t++) await new Promise((r) => setTimeout(r, 100));
const noted = read();
child.kill();
rmSync(dir, { recursive: true, force: true });
// Only ever the trial's own.
rmSync(folder, { recursive: true, force: true });

for (const [name, value] of Object.entries(noted)) console.log(`${name}: ${value}`);
if (!("main done" in noted)) console.error(`trial: it didn't get to the end in ${seconds} s`);
const bad = Object.keys(noted).some((k) => / (failed|error)$/.test(k));
process.exit("main done" in noted && !bad ? 0 : 1);
