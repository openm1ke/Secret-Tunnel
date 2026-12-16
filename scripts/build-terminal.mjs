import { build } from "vite";
import { mkdir, copyFile, cp } from "node:fs/promises";
import { fileURLToPath } from "node:url";
const root = fileURLToPath(new URL("../", import.meta.url));
await build({
  configFile: false,
  // Do not copy the previously generated public/terminal back into itself.
  publicDir: false,
  root,
  build: {
    outDir: "terminal-viewer/dist/terminal",
    emptyOutDir: true,
    lib: {
      entry: "src/terminal/mobile.ts",
      name: "SecretTerminalViewer",
      formats: ["iife"],
      fileName: () => "terminal.js",
      cssFileName: "terminal",
    },
    rollupOptions: { output: { assetFileNames: "terminal.[ext]" } },
  },
});
await mkdir(root + "terminal-viewer/dist/terminal", { recursive: true });
await copyFile(
  root + "terminal-viewer/index.html",
  root + "terminal-viewer/dist/terminal/index.html",
);
await copyFile(
  root + "node_modules/@xterm/xterm/LICENSE",
  root + "terminal-viewer/dist/terminal/LICENSE-xterm",
);
await copyFile(
  root + "node_modules/@xterm/addon-fit/LICENSE",
  root + "terminal-viewer/dist/terminal/LICENSE-fit",
);

await mkdir(root + "public/terminal", { recursive: true });
await cp(root + "terminal-viewer/dist/terminal", root + "public/terminal", {
  recursive: true,
});
