import { build } from "esbuild";
import { copyFile, mkdir, readFile, writeFile } from "node:fs/promises";

await mkdir("dist", { recursive: true });
for (const name of ["index.html", "styles.css"]) await copyFile(name, "dist/" + name);
await copyFile("../site/assets/logo.svg", "dist/logo.svg");
await build({
  entryPoints: ["viewer.js", "receive.js"], outdir: "dist", platform: "browser",
  target: ["chrome120", "safari17", "firefox121"], bundle: true, minify: true,
  legalComments: "eof",
});

const notices = [];
for (const name of ["age-encryption", "@noble/ciphers", "@noble/curves", "@noble/hashes",
                    "@noble/post-quantum", "@scure/base"]) {
  notices.push(name + "\n" + await readFile("node_modules/" + name + "/LICENSE", "utf8"));
}
await writeFile("dist/licenses.txt", notices.join("\n\n"));
