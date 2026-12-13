// Deliberately loopback-only. A protocol double for SH-01, not a public server.
import { createServer } from "node:https";
import { once } from "node:events";
import { createHash, timingSafeEqual } from "node:crypto";
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync } from "node:child_process";

export const digest = data => createHash("sha256").update(data).digest();

export function certificate() {
  const tmp = mkdtempSync(join(tmpdir(), "st-cert-"));
  try {
    const key = join(tmp, "key.pem"), cert = join(tmp, "cert.pem");
    execFileSync("openssl", ["req", "-x509", "-nodes", "-newkey", "rsa:2048",
      "-days", "1", "-subj", "/CN=localhost", "-keyout", key, "-out", cert], { stdio: "ignore" });
    return { key: readFileSync(key), cert: readFileSync(cert) };
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

export async function fixture() {
  const resources = new Map([
    ["/", ["text/html; charset=utf-8", "index.html"]],
    ["/logo.svg", ["image/svg+xml", "logo.svg"]],
    ["/styles.css", ["text/css", "styles.css"]],
    ["/viewer.js", ["text/javascript", "viewer.js"]],
    ["/receive.js", ["text/javascript", "receive.js"]],
  ]);
  let current;
  const stats = { requests: 0, rejected: 0, redirects: 0, unexpected: 0 };
  const server = createServer(certificate(), (req, res) => {
    res.setHeader("Content-Security-Policy", "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
    res.setHeader("Referrer-Policy", "no-referrer");
    res.setHeader("Cache-Control", "no-store");
    res.setHeader("X-Content-Type-Options", "nosniff");
    const reject = code => { res.writeHead(code); res.end(); };
    const auth = req.headers.authorization;
    if (JSON.stringify(req.rawHeaders).includes("AGE-SECRET-KEY") || req.headers.referer ||
        req.headers.cookie || req.url.includes("?") || req.url.includes("#") ||
        (req.url !== "/v1/object" && auth)) {
      stats.unexpected++;
      return reject(400);
    }
    const asset = resources.get(req.url);
    if (asset && req.method === "GET") {
      res.setHeader("Content-Type", asset[0]);
      return res.end(readFileSync(join("dist", asset[1])));
    }
    if (req.url === "/redirect") stats.redirects++;
    if (req.url === "/favicon.ico") return reject(404);
    if (req.url !== "/v1/object") {
      stats.unexpected++;
      return reject(404);
    }
    stats.requests++;
    if (req.method !== "GET") return reject(405);
    if (!current || !/^Bearer [0-9a-f]{64}$/.test(auth ?? "") ||
        !timingSafeEqual(digest(auth.slice(7)), current.hash) ||
        current.revoked || current.expires <= Date.now() / 1000) {
      stats.rejected++;
      return reject(404);
    }
    const { bytes, mode } = current;
    if (mode === "redirect") {
      res.setHeader("Location", "/redirect");
      return reject(307);
    }
    if (mode === "offline") return reject(503);
    res.setHeader("Content-Type", mode === "mime" ? "text/html" : "application/octet-stream");
    if (mode === "chunked") res.write(bytes.subarray(0, 1));
    res.end(mode === "chunked" ? bytes.subarray(1) : bytes);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return {
    url: "https://127.0.0.1:" + server.address().port + "/",
    publish({ bytes, hash, expires, revoked = false, mode }) {
      current = { bytes, hash, expires, revoked, mode };
    },
    stats,
    async close() {
      server.close();
      server.closeAllConnections();
      await once(server, "close");
    },
  };
}
