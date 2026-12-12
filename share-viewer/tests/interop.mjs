import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium, firefox, webkit } from "playwright";
import { digest, fixture } from "./fixture.mjs";
import { MAX_FILE, unpack } from "../format.js";

// Never emit URLs, bearer values or browser exception messages to CI logs.
let stage = "build";
function check(ok, label) {
  if (!ok) throw new Error(label);
}

function buildSender() {
  const output = execFileSync("cargo", ["build", "--locked", "--manifest-path", "../file-core/Cargo.toml",
    "--features", "share", "--example", "share_fixture", "--message-format=json"], { encoding: "utf8" });
  return output.trim().split("\n").map(line => JSON.parse(line))
    .find(item => item.target?.name === "share_fixture" && item.executable).executable;
}

function send(sender, size) {
  const dir = mkdtempSync(join(tmpdir(), "st-sender-"));
  try {
    const path = join(dir, "snapshot.age");
    const result = JSON.parse(execFileSync(sender, [path, String(size)], { encoding: "utf8" }));
    return { fragment: result.fragment, original: Buffer.from(result.original), size,
      object: { bytes: readFileSync(path), hash: Buffer.from(result.hash), expires: result.expires } };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function rss() {
  if (process.platform === "win32") return null;
  const rows = execFileSync("ps", ["-axo", "pid=,ppid=,rss="], { encoding: "ascii" })
    .trim().split("\n").map(line => line.trim().split(/\s+/).map(Number));
  const descendants = new Set([process.pid]);
  for (let before = 0; before !== descendants.size;) {
    before = descendants.size;
    for (const [pid, parent] of rows) if (descendants.has(parent)) descendants.add(pid);
  }
  return rows.reduce((total, [pid, , kb]) => total + (pid !== process.pid && descendants.has(pid) ? kb : 0), 0);
}

function checkFrames() {
  const frame = name => {
    const bytes = Buffer.from(name);
    const header = Buffer.alloc(14);
    header.write("STSHARE1");
    header.writeUInt16BE(bytes.length, 8);
    return Buffer.concat([header, bytes]);
  };
  assert.equal(unpack(frame("file.txt")).file.size, 0);
  for (const name of ["", "../x", "a\\b", "aux.dat", "con .txt", "foo:bar", "LPT²", "test.",
                      "\u202efdp.exe", "я".repeat(121), Buffer.from([255])]) {
    assert.throws(() => unpack(frame(name)));
  }
  assert.throws(() => unpack(Buffer.concat([frame("file"), Buffer.alloc(1)])));
  assert.throws(() => unpack(frame("file").subarray(1)));
}

function mutate(fragment, field, value) {
  const params = new URLSearchParams(fragment.slice(1));
  params.set(field, value);
  return "#" + params.toString();
}

async function run(engine, name, server, samples) {
  stage = name + " launch";
  const browser = await engine.launch(name === "chrome" ? { channel: "chrome" } : {});
  const output = "../output/playwright";
  mkdirSync(output, { recursive: true });
  try {
    console.log(name, browser.version());
    const context = await browser.newContext({ ignoreHTTPSErrors: true, acceptDownloads: true,
      locale: "ru-RU", timezoneId: "Europe/Moscow", viewport: { width: 1024, height: 768 } });
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    let unexpected = 0, downloads = 0;
    page.on("pageerror", () => { unexpected++; });
    page.on("download", () => { downloads++; });
    page.on("request", req => {
      if (!req.url().startsWith(server.url) && !req.url().startsWith("blob:")) unexpected++;
    });
    const wait = state => page.locator('[data-state="' + state + '"]').waitFor({ timeout: 30000 });
    const shot = suffix => page.screenshot({ path: join(output, "share-" + name + "-" + suffix + ".png"), fullPage: true });
    const open = async (fragment, state = "start") => {
      await page.goto("about:blank");
      const count = server.stats.requests;
      await page.goto(server.url + fragment);
      await wait(state);
      check(page.url() === server.url, "fragment retained");
      check(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "horizontal overflow");
      check(server.stats.requests === count, "request before click");
    };
    for (const sample of samples) {
      stage = name + " receive " + sample.size;
      const large = sample.size === MAX_FILE;
      server.publish(sample.object);
      if (large) {
        await page.setViewportSize({ width: 375, height: 812 });
        await page.emulateMedia({ colorScheme: "dark" });
      }
      await open(sample.fragment);
      if (large || sample.size === 1048576) await shot(large ? "mobile" : "desktop");
      // macOS launches WebKit content processes outside this process tree.
      const startRss = large && !(name === "webkit" && process.platform === "darwin") ? rss() : null;
      let peak = startRss;
      const timer = startRss ? setInterval(() => { peak = Math.max(peak, rss()); }, 75) : undefined;
      const started = performance.now();
      const requests = server.stats.requests;
      try {
        await page.locator("button").click();
        await page.locator('[data-state="ready"], [data-state="error"]').waitFor({ timeout: 30000 });
        check(await page.locator("section").getAttribute("data-state") === "ready", "decryption failed");
        check(requests + 1 === server.stats.requests, "wrong number of requests");
        if (startRss) peak = Math.max(peak, rss());
      } finally {
        clearInterval(timer);
      }
      const elapsed = Math.round(performance.now() - started);
      if (large) await shot("ready");
      const saved = page.waitForEvent("download");
      await page.locator("#save").click();
      const download = await saved;
      check(download.suggestedFilename() === "Поездка в горы.zip", "filename mismatch");
      const bytes = readFileSync(await download.path());
      check(bytes.length === sample.size && digest(bytes).equals(sample.original), "payload mismatch");
      await download.delete();
      console.log("  PASS", sample.size, "bytes", elapsed, "ms",
        startRss ? "RSS tree MiB baseline " + Math.round(startRss/1024) + " peak " + Math.round(peak/1024) : "");
    }

    const sample = samples[2], second = samples[0];
    const { fragment, object } = sample;
    const previous = downloads;
    let denied = 0;
    const reject = async (label, record, url = fragment, expected = "Не удалось проверить файл") => {
      stage = name + " " + label;
      server.publish(record);
      await open(url);
      await page.locator("button").click();
      await wait("error");
      check(await page.locator("h1").textContent() === expected, "wrong error category");
      check(await page.locator("#save").getAttribute("href") === null, "unexpected blob");
      denied++;
    };
    stage = name + " invalid links";
    await open("", "error");
    await open(fragment + "&token=extra", "error");
    await open(mutate(fragment, "bytes", MAX_FILE + 8193), "error");
    const otherKey = new URLSearchParams(second.fragment.slice(1)).get("key");
    await reject("other key", object, mutate(fragment, "key", otherKey));
    const corrupt = Buffer.from(object.bytes);
    corrupt[corrupt.length - 1] ^= 1;
    await reject("wrong digest", { ...object, bytes: corrupt });
    const changed = async (label, bytes) => {
      const updated = mutate(mutate(fragment, "bytes", bytes.length), "sha256", digest(bytes).toString("hex"));
      await reject(label, { ...object, bytes }, updated);
    };
    await changed("bad age tag with updated digest", corrupt);
    await changed("truncated age", object.bytes.subarray(0, -1));
    await changed("invalid header", Buffer.alloc(object.bytes.length));
    const reordered = Buffer.from(samples[3].object.bytes);
    const first = reordered.indexOf("\n--- ") + 5 + 43 + 1 + 16;
    const chunk = 65536 + 16;
    const swapped = Buffer.concat([reordered.subarray(0, first), reordered.subarray(first + chunk, first + chunk * 2),
      reordered.subarray(first, first + chunk), reordered.subarray(first + chunk * 2)]);
    const shuffled = mutate(mutate(samples[3].fragment, "bytes", swapped.length), "sha256", digest(swapped).toString("hex"));
    await reject("swapped chunks", { ...samples[3].object, bytes: swapped }, shuffled);
    await reject("wrong content type", { ...object, mode: "mime" });
    await reject("short body", { ...object, mode: "chunked", bytes: object.bytes.subarray(0, -1) });
    await reject("long body", { ...object, mode: "chunked", bytes: Buffer.concat([object.bytes, Buffer.alloc(1)]) });
    const unavailable = "Файл недоступен";
    const rejectedBefore = server.stats.rejected;
    await reject("wrong token", object, mutate(fragment, "token", "0".repeat(64)), unavailable);
    await reject("expired", { ...object, expires: 0 }, fragment, unavailable);
    await reject("revoked", { ...object, revoked: true }, fragment, unavailable);
    check(server.stats.rejected === rejectedBefore + 3, "authorization");
    await reject("redirect", { ...object, mode: "redirect" }, fragment, "Не удалось скачать файл");
    await reject("offline", { ...object, mode: "offline" }, fragment, "Не удалось скачать файл");
    check(downloads === previous && previous === samples.length, "unexpected download");
    stage = name + " retry";
    server.publish(object);
    await page.locator("button").click();
    await wait("ready");
    stage = name + " second link in the same tab";
    server.publish(second.object);
    const before = server.stats.requests;
    await page.goto(server.url + second.fragment);
    await wait("start");
    check(page.url() === server.url && server.stats.requests === before, "second link");
    check(await page.locator("#save").getAttribute("href") === null, "stale download");
    await page.locator("button").click();
    await wait("ready");
    check((await page.locator("#size").textContent()).startsWith("0 "), "stale size");
    stage = name + " refresh without secrets";
    const count = server.stats.requests;
    await page.reload();
    await wait("error");
    check(server.stats.requests === count && !await page.locator("#save").getAttribute("href"), "secret retained");
    check(!unexpected && !server.stats.redirects && !server.stats.unexpected, "unexpected request or script error");
    console.log("  PASS", denied, "failures + 3 invalid links, retry, second link, reload, request boundaries");
    await context.close();
  } finally {
    await browser.close();
  }
}

async function main() {
  checkFrames();
  const sender = buildSender();
  const samples = [0, 1, 65536, 1048576, MAX_FILE].map(size => send(sender, size));
  const server = await fixture();
  try {
    for (const [name, engine] of Object.entries({ chrome: chromium, firefox, webkit })) {
      await run(engine, name, server, samples);
    }
  } finally {
    await server.close();
  }
}

main().catch(error => {
  const message = error.message.split("\n")[0];
  console.error("FAIL", stage, error.name, /^[a-zA-Z ]{1,60}$/.test(message) ? message : "");
  process.exitCode = 1;
});
