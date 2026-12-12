import { build } from "esbuild";
import { copyFile } from "node:fs/promises";

const outdir = "ui/monaco";
const monaco = "node_modules/monaco-editor";
const source = `${monaco}/esm/vs`;

await Promise.all([
  build({
    entryPoints: { editor: "scripts/monaco-editor.mjs" },
    outdir,
    bundle: true,
    splitting: true,
    format: "esm",
    minify: true,
    target: ["safari16.4"],
    loader: { ".ttf": "file" },
  }),
  build({
    entryPoints: {
      "editor.worker": `${source}/editor/editor.worker.js`,
      "json.worker": `${source}/language/json/json.worker.js`,
      "css.worker": `${source}/language/css/css.worker.js`,
      "html.worker": `${source}/language/html/html.worker.js`,
      "ts.worker": `${source}/language/typescript/ts.worker.js`,
    },
    outdir,
    bundle: true,
    minify: true,
    target: ["safari16.4"],
  }),
]);
await Promise.all(["LICENSE", "ThirdPartyNotices.txt"].map(file =>
  copyFile(`${monaco}/${file}`, `${outdir}/${file}`)
));
