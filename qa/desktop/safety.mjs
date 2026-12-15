import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createReadStream } from 'node:fs';
import fs from 'node:fs/promises';

export async function sha256(file) {
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(file)) hash.update(chunk);
  return hash.digest('hex');
}

// Validate before spawning anything: the official installed app is not a QA candidate.
export async function verifyBuild(binary, receiptFile) {
  const receipt = JSON.parse(await fs.readFile(receiptFile, 'utf8'));
  assert.equal(receipt.schema, 1, 'Unknown QA build receipt');
  assert.equal(receipt.identifier, 'dev.secrettunnel.desktop.qa');
  assert.equal(receipt.profile, 'debug');
  assert.equal(receipt.feature, 'qa-webdriver');
  assert.equal(await fs.realpath(binary), await fs.realpath(receipt.binary), 'Receipt is for another executable');
  assert.equal(await sha256(binary), receipt.sha256, 'Executable differs from the verified QA build');
  return receipt;
}
