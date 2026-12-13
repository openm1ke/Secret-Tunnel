// Separate HTTPS process. Only the read socket and a fixed set of browser
// assets are needed. Never log request targets, headers or browser errors.
import { createServer } from "node:https";
import { createConnection } from "node:net";
import { readFileSync } from "node:fs";
import { once } from "node:events";
import { isAbsolute } from "node:path";
import { MAX_FILE } from "./format.js";

const resources = [
  ["/", "text/html; charset=utf-8", "index.html"],
  ["/logo.svg", "image/svg+xml", "logo.svg"],
  ["/styles.css", "text/css; charset=utf-8", "styles.css"],
  ["/viewer.js", "text/javascript; charset=utf-8", "viewer.js"],
  ["/receive.js", "text/javascript; charset=utf-8", "receive.js"],
];

function reject(res, code) {
  if (res.headersSent) return res.destroy();
  res.writeHead(code, { "Content-Length": "0" });
  res.end();
}

async function serveObject(res, path, token) {
  const socket = createConnection({ path, allowHalfOpen: true });
  const controller = new AbortController();
  const stop = () => {
    controller.abort();
    socket.destroy();
  };
  const timer = setTimeout(stop, 30000);
  res.once("close", stop);
  try {
    socket.end(token, "ascii");
    const header = Buffer.alloc(8);
    let used = 0, remaining = 0;
    for await (let chunk of socket) {
      if (used < 8) {
        const length = Math.min(8 - used, chunk.length);
        chunk.copy(header, used, 0, length);
        used += length;
        chunk = chunk.subarray(length);
        if (used < 8) continue;
        remaining = Number(header.readBigUInt64BE());
        if (remaining < 1 || remaining > MAX_FILE + 8192) return reject(res, 502);
        res.writeHead(200, {
          "Content-Type": "application/octet-stream",
          "Content-Length": String(remaining),
          "Content-Disposition": 'attachment; filename="snapshot.age"',
        });
      }
      if (chunk.length > remaining) return res.destroy();
      remaining -= chunk.length;
      if (res.destroyed) return;
      if (chunk.length && !res.write(chunk)) {
        await once(res, "drain", { signal: controller.signal });
      }
    }
    if (used < 8) return reject(res, 404);
    if (remaining !== 0) return res.destroy();
    res.end();
  } catch {
    reject(res, 503);
  } finally {
    clearTimeout(timer);
    res.off("close", stop);
    socket.destroy();
  }
}

export function createViewerServer({ tls, readSocket }) {
  if (!isAbsolute(readSocket)) throw Error("Absolute read socket path required");
  const files = new Map(resources.map(([url, type, name]) =>
    [url, { type, body: readFileSync(new URL("./dist/" + name, import.meta.url)) }]));
  let reads = 0;
  const server = createServer({ ...tls, minVersion: "TLSv1.2", maxHeaderSize: 8192 }, (req, res) => {
    res.setHeader("Content-Security-Policy", "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
    res.setHeader("Referrer-Policy", "no-referrer");
    res.setHeader("Cache-Control", "no-store");
    res.setHeader("X-Content-Type-Options", "nosniff");
    res.setHeader("Cross-Origin-Resource-Policy", "same-origin");
    if (req.method !== "GET") return reject(res, 405);
    if (req.headers.cookie || req.headers["transfer-encoding"] || Number(req.headers["content-length"] ?? 0) !== 0) {
      return reject(res, 400);
    }
    const asset = files.get(req.url);
    if (asset && !req.headers.authorization) {
      res.setHeader("Content-Type", asset.type);
      return res.end(asset.body);
    }
    const auth = req.headersDistinct.authorization;
    if (req.url !== "/v1/object" || req.headers.range || req.headers.referer ||
        req.headers.purpose || req.headers["sec-purpose"] ||
        auth?.length !== 1 || !/^Bearer [0-9a-f]{64}$/.test(auth[0])) {
      return reject(res, 404);
    }
    if (reads >= 4) return reject(res, 503);
    reads++;
    void serveObject(res, readSocket, auth[0].slice(7))
      .catch(() => reject(res, 503)).finally(() => { reads--; });
  });
  server.headersTimeout = 10000;
  server.requestTimeout = 15000;
  server.maxConnections = 32;
  return server;
}
