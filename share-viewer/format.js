export const MAX_FILE = 16 * 1024 * 1024;

// Only accept the canonical ASCII fragment emitted by Snapshot::fragment.
// Do not forward arbitrary fragment parameters to the API.
export function parseLink(fragment) {
  if (fragment.length > 320) return null;
  const match = /^#v=1&token=([a-f0-9]{64})&key=(AGE-SECRET-KEY-PQ-1[A-Z0-9]{58})&sha256=([a-f0-9]{64})&bytes=([1-9]\d{0,7})&expires=([1-9]\d{0,10})$/.exec(fragment);
  if (!match) return null;
  const [, token, key, digest, length, expiry] = match;
  const bytes = Number(length);
  if (bytes > MAX_FILE + 8192) return null;
  return { token, key, digest, bytes, expiry: Number(expiry) };
}

function safeName(name) {
  const stem = name.split(".", 1)[0].trimEnd();
  return name.length > 0 && name.trim() === name && !name.endsWith(".") &&
    !/[\u0000-\u001f\u007f-\u009f\\/:*?"<>|\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069\ufeff]/u.test(name) &&
    !/^(?:con|nul|prn|aux|conin\$|conout\$|(?:com|lpt)[0-9¹²³])$/i.test(stem);
}

export function unpack(plain) {
  const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
  if (plain.length < 14 || decoder.decode(plain.subarray(0, 8)) !== "STSHARE1") throw Error();
  const header = new DataView(plain.buffer, plain.byteOffset, 14);
  const nameLength = header.getUint16(8);
  const fileLength = header.getUint32(10);
  if (nameLength < 1 || nameLength > 240 || fileLength > MAX_FILE ||
      plain.length !== 14 + nameLength + fileLength) throw Error();
  const name = decoder.decode(plain.subarray(14, 14 + nameLength));
  if (!safeName(name)) throw Error();
  const file = new Blob([plain.subarray(14 + nameLength)], { type: "application/octet-stream" });
  return { name, file };
}
