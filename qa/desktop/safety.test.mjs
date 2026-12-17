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


// A listening driver is not proof that the native webview window exists.
import {waitForWebview} from './readiness.mjs';

test('HTTP 200 without explicit ready does not start a native session', async () => {
  const states=[{http:200,ready:false},{http:503,ready:true},{http:200,ready:"true"},{http:200,ready:true}];
  let calls=0;
  const result=await waitForWebview({base:'unused',isRunning:()=>true,interval:0,timeout:5000,
    fetchStatus:async()=>{const state=states[calls++];return {ok:state.http===200,status:state.http,json:async()=>({value:{ready:state.ready}})};}});
  assert.equal(calls,4);assert.equal(result.ready,true);assert.equal(result.attempts,4);
});

test('a never-ready window fails with the last observed driver state', async () => {
  await assert.rejects(waitForWebview({base:'unused',isRunning:()=>true,interval:1,timeout:20,
    fetchStatus:async()=>({ok:true,status:200,json:async()=>({value:{ready:false}})})}),/deadline exceeded:.*"ready":false/);
});

test('an exited application fails readiness without requesting a session', async () => {
  let polled=false;
  await assert.rejects(waitForWebview({base:'unused',isRunning:()=>false,
    fetchStatus:async()=>{polled=true;throw Error('must not poll')}}),/application exited/);
  assert.equal(polled,false);
});
