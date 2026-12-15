import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {sha256,verifyBuild} from './safety.mjs';

test('only the exact debug QA binary described by the receipt is accepted', async () => {
  const root=await fs.mkdtemp(path.join(os.tmpdir(),'secret-tunnel-build-receipt-'));
  try {
    const binary=path.join(root,'candidate'); const file=path.join(root,'receipt.json');
    await fs.writeFile(binary,'synthetic binary; never executed');
    const receipt={schema:1,identifier:'dev.secrettunnel.desktop.qa',profile:'debug',feature:'qa-webdriver',binary,sha256:await sha256(binary)};
    await fs.writeFile(file,JSON.stringify(receipt));
    assert.equal((await verifyBuild(binary,file)).sha256,receipt.sha256);
    await fs.writeFile(binary,'changed candidate');
    await assert.rejects(()=>verifyBuild(binary,file),/differs/);
    receipt.sha256=await sha256(binary); receipt.identifier='dev.secrettunnel.desktop';
    await fs.writeFile(file,JSON.stringify(receipt));
    await assert.rejects(()=>verifyBuild(binary,file));
    receipt.identifier='dev.secrettunnel.desktop.qa'; receipt.profile='release';
    await fs.writeFile(file,JSON.stringify(receipt));
    await assert.rejects(()=>verifyBuild(binary,file));
  } finally { await fs.rm(root,{recursive:true}); }
});
