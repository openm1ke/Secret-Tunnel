// Optional isolated Ubuntu fixture. The link only enters via stdin. Never let
// Playwright print navigation exceptions or write a trace with the fragment.
import { readFileSync } from "node:fs";
import { once } from "node:events";
import { createHash, X509Certificate } from "node:crypto";
import { connect } from "node:tls";
import { chromium } from "playwright";

const origin = "https://127.0.0.1:8443/";
const hash = data => createHash("sha256").update(data).digest();
let stage = "test input";
let browser;
try {
  const { url, ca, digest, name, revoked } = JSON.parse(readFileSync(0, "utf8"));
  if (!url.startsWith(origin + "#v=1&token=")) throw Error();
  stage = "verified certificate";
  const socket = connect({ host: "127.0.0.1", port: 8443, ca: readFileSync(ca), rejectUnauthorized: true });
  await once(socket, "secureConnect");
  const cert = new X509Certificate(socket.getPeerCertificate().raw);
  socket.destroy();
  if (!cert.checkIP("127.0.0.1")) throw Error();
  const pin = hash(cert.publicKey.export({ type: "spki", format: "der" })).toString("base64");
  browser = await chromium.launch({ channel: "chrome", args: ["--ignore-certificate-errors-spki-list=" + pin] });
  const page = await browser.newPage({ acceptDownloads: true });
  page.setDefaultTimeout(15000);
  let objects = 0, leaked = false;
  page.on("request", req => {
    if (req.url() === origin + "v1/object") objects++;
    if (!req.url().startsWith(origin) || req.url().includes("token=") || req.url().includes("AGE-SECRET-KEY")) leaked = true;
  });
  stage = "landing page";
  await page.goto(url);
  await page.locator('[data-state="start"]').waitFor();
  if (objects || page.url() !== origin) throw Error();
  stage = "user click";
  await page.locator("button").click();
  if (revoked) {
    await page.locator('[data-state="error"]').waitFor();
    if (await page.locator("h1").innerText() !== "Файл недоступен" || await page.locator("#save").isVisible()) throw Error();
  } else {
    stage = "decryption";
    await page.locator('[data-state="ready"]').waitFor();
    stage = "download";
    const saved = page.waitForEvent("download");
    await page.locator("#save").click();
    const download = await saved;
    if (download.suggestedFilename() !== name || hash(readFileSync(await download.path())).toString("hex") !== digest) throw Error();
  }
  stage = "request isolation";
  if (objects !== 1 || leaked) throw Error();
} catch {
  console.error("Installed viewer failed at " + stage);
  process.exitCode = 1;
} finally {
  await browser?.close();
}
