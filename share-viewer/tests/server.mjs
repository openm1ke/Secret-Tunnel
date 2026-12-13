// Standalone loopback check. With --lab, the isolated SSH harness supplies
// the encrypted fixture's link over stdin and forwards the worker's read.sock.
import { createHash, X509Certificate } from "node:crypto";
import { once } from "node:events";
import { request } from "node:https";
import { createServer } from "node:net";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { chromium } from "playwright";
import { certificate, digest } from "./fixture.mjs";
import { createViewerServer } from "../server.mjs";

let stage = "setup";
function check(ok) {
  if (!ok) throw Error();
}

async function verify(readSocket, sample) {
  const tls = certificate();
  const pin = createHash("sha256").update(new X509Certificate(tls.cert).publicKey
    .export({ type: "spki", format: "der" })).digest("base64");
  const server = createViewerServer({ tls, readSocket });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const port = server.address().port;
  const url = "https://127.0.0.1:" + port + "/";
  const bearer = "Bearer " + new URLSearchParams(sample.fragment.slice(1)).get("token");
  const probe = (method, path, headers) => new Promise((resolve, reject) => {
    const req = request({ host: "127.0.0.1", port, servername: "localhost", ca: tls.cert,
      method, path, headers, agent: false }, res => {
      res.on("error", reject);
      res.resume();
      res.on("end", () => resolve(res));
    });
    req.on("error", reject);
    req.end();
  });
  let browser;
  try {
    stage = "method, path and header restrictions";
    for (const [method, suffix, headers] of [
      ["HEAD", "", { Authorization: bearer }], ["POST", "", { Authorization: bearer }],
      ["GET", "", {}], ["GET", "?data=bad", { Authorization: bearer }],
      ["GET", "", { Authorization: [bearer, bearer] }],
      ["GET", "", { Authorization: bearer, Range: "bytes=0-1" }],
      ["GET", "", { Authorization: bearer, Purpose: "prefetch" }],
      ["GET", "", { Authorization: "Bearer " + "1".repeat(64) }],
    ]) {
      const result = await probe(method, "/v1/object" + suffix, headers);
      check([404,405].includes(result.statusCode) && result.headers["cache-control"] === "no-store");
    }
    const blocked = await probe("GET", "/v1/object", { Authorization: bearer });
    check(blocked.statusCode === (sample.denied ? 404 : 200));
    check(blocked.headers["cache-control"] === "no-store" && !blocked.headers.location);
    if (!sample.original) return;
    stage = "browser link";
    browser = await chromium.launch({ channel: "chrome", args: ["--ignore-certificate-errors-spki-list=" + pin] });
    const page = await browser.newPage({ acceptDownloads: true });
    let requests = 0;
    page.on("request", req => { if (req.url() === url + "v1/object") requests++; });
    await page.goto(url + sample.fragment);
    await page.locator('[data-state="start"]').waitFor({ timeout: 8000 });
    check(requests === 0 && page.url() === url);
    stage = "browser decryption or rejection";
    await page.locator("button").click();
    if (sample.denied) {
      await page.locator('[data-state="error"]').waitFor({ timeout: 10000 });
      check(await page.locator("h1").innerText() === "Файл недоступен");
      check(!await page.locator("#save").isVisible());
      return;
    }
    await page.locator('[data-state="ready"]').waitFor({ timeout: 15000 });
    stage = "saved file SHA-256";
    const done = page.waitForEvent("download", { timeout: 8000 });
    await page.locator("#save").click();
    const download = await done;
    check(download.suggestedFilename() === "Поездка в горы.zip");
    check(digest(readFileSync(await download.path())).equals(Buffer.from(sample.original)));
  } finally {
    await browser?.close();
    server.closeAllConnections();
    server.close();
  }
}

async function run() {
  if (process.argv[2] === "--lab") {
    const input = JSON.parse(readFileSync(0, "utf8"));
    await verify(input.readSocket, input);
    console.log(input.denied ? "PASS browser refused link" : "PASS real worker → HTTPS → browser SHA-256");
    return;
  }
  const dir = mkdtempSync(join(tmpdir(), "st-read-"));
  const path = join(dir, "r.sock");
  let allowed = 0;
  const reader = createServer({ allowHalfOpen: true }, socket => {
    const input = [];
    socket.on("data", bytes => input.push(bytes));
    socket.on("end", () => {
      if (!Buffer.concat(input).equals(Buffer.from("a".repeat(64)))) return socket.end();
      allowed++;
      const length = Buffer.alloc(8);
      length.writeBigUInt64BE(4n);
      socket.write(length.subarray(0, 3));
      setImmediate(() => socket.end(Buffer.concat([length.subarray(3), Buffer.from("data")])));
    });
  });
  try {
    reader.listen(path);
    await once(reader, "listening");
    await verify(path, { fragment: "#token=" + "a".repeat(64) });
    check(allowed === 1);
    console.log("PASS HTTPS routes, authorization, read-only broker and cache policy");
  } finally {
    reader.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

run().catch(() => {
  console.error("Share server check failed at " + stage);
  process.exitCode = 1;
});
