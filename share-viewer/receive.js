import { Decrypter } from "age-encryption";
import { unpack } from "./format.js";

// Keep synchronous crypto off the UI thread. The page terminates this single-use
// worker on success, error, timeout or navigation.
self.onmessage = async ({ data: link }) => {
  let failure = "network";
  try {
    const response = await fetch("/v1/object", {
      headers: { Authorization: "Bearer " + link.token },
      cache: "no-store", mode: "same-origin", credentials: "omit",
      referrerPolicy: "no-referrer", redirect: "error",
    });
    if ([401, 403, 404, 410].includes(response.status)) {
      self.postMessage({ state: "unavailable" });
      return;
    }
    if (response.status !== 200 || !response.body) throw Error();

    failure = "damaged";
    const length = response.headers.get("content-length");
    if (response.headers.get("content-type") !== "application/octet-stream" ||
        (length !== null && length !== String(link.bytes))) throw Error();
    const reader = response.body.getReader();
    const cipher = new Uint8Array(link.bytes);
    let offset = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value.length > cipher.length - offset) {
        void reader.cancel();
        throw Error();
      }
      cipher.set(value, offset);
      offset += value.length;
      self.postMessage({ state: "loading", bytes: offset });
    }
    if (offset !== cipher.length) throw Error();
    self.postMessage({ state: "checking" });
    const sha = new Uint8Array(await crypto.subtle.digest("SHA-256", cipher));
    if (Array.from(sha, b => b.toString(16).padStart(2, "0")).join("") !== link.digest) throw Error();

    // Restrict parsing to the bounded hybrid age header emitted by our sender.
    const head = new TextDecoder("ascii").decode(cipher.subarray(0, 4096));
    const end = head.indexOf("\n--- ");
    if (end < 0 || !head.slice(0, end).includes("\n-> mlkem768x25519 ")) throw Error();
    const decrypter = new Decrypter();
    decrypter.addIdentity(link.key);
    const plain = await decrypter.decrypt(cipher);
    try {
      self.postMessage({ state: "ready", ...unpack(plain) });
    } finally {
      plain.fill(0);
    }
  } catch {
    // Crypto and HTTP error strings may contain untrusted or private input.
    self.postMessage({ state: failure });
  }
};
