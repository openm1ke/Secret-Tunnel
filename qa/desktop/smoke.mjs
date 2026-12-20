// Real WKWebView/WebView2 + Rust IPC; never start SSH or enable capture here.
import assert from 'node:assert/strict';
import { verifyBuild } from './safety.mjs';
import { waitForWebview } from './readiness.mjs';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import WebDriver from 'webdriver';

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const binary = process.env.ST_QA_BINARY;
assert(binary && path.isAbsolute(binary), 'Set ST_QA_BINARY to the isolated debug executable');
const receipt = await verifyBuild(binary, path.join(repo, 'output/desktop-qa/build.json'));
await fs.mkdir(path.join(repo, 'output/desktop-qa'), {recursive:true});
const out = await fs.mkdtemp(path.join(repo, 'output/desktop-qa/run-'));
const root = await fs.mkdtemp(path.join(os.tmpdir(), 'secret-tunnel-desktop-qa-'));
await fs.writeFile(path.join(root, '.qa-owned'), 'secret-tunnel-desktop-qa-v1\n', {mode: 0o600});
const report = {status: 'FAIL', executable_sha256: receipt.sha256, cases: []};
let child, browser, session;
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(check, timeout = 15000) {
  const end = performance.now() + timeout;
  let error;
  while (performance.now() < end) {
    try { if (await check()) return; } catch (e) { error = e; }
    await delay(100);
  }
  throw new Error(`Deadline exceeded: ${error ?? 'condition false'}`);
}
async function scenario(name, run) {
  const start = performance.now();
  try { await run(); report.cases.push({name, status:'PASS', ms:Math.round(performance.now()-start)}); }
  catch (error) { report.cases.push({name, status:'FAIL', error:String(error)}); throw error; }
}
const socket = net.createServer();
await new Promise(resolve => socket.listen(0, '127.0.0.1', resolve));
const port = socket.address().port;
await new Promise(resolve => socket.close(resolve));
const base = `http://127.0.0.1:${port}`;
async function request(method, resource, body) {
  const response = await fetch(`${base}/session/${session}${resource}`, {
    method, headers: {'Content-Type':'application/json'},
    body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(15000),
  });
  const data = await response.json();
  if (!response.ok || data.value?.error) throw new Error(JSON.stringify(data.value));
  return data.value;
}
async function script(code, args = []) { return request('POST', '/execute/sync', {script: code, args}); }
async function ipc(command, args = {}) {
  const result = await request('POST', '/execute/async', {
    script: 'const [command,args,done]=arguments; window.__TAURI_INTERNALS__.invoke(command,args).then(value=>done({ok:true,value})).catch(error=>done({ok:false,error:String(error)}));',
    args:[command,args],
  });
  if (!result.ok) throw new Error(result.error);
  return result.value;
}
async function element(xpath) {
  let id;
  await until(async () => {
    const result = await request('POST', '/element', {using:'xpath', value:xpath});
    id = result['element-6066-11e4-a52e-4f735466cecf'];
    return !!id;
  }, 5000);
  return id;
}
async function click(xpath) { await request('POST', `/element/${await element(xpath)}/click`, {}); }
async function type(xpath, text) {
  const id = await element(xpath);
  await request('POST', `/element/${id}/clear`, {});
  await request('POST', `/element/${id}/value`, {text});
}
async function nav(text) { await click(`//nav//button[span[normalize-space()='${text}']]`); }
async function diskConfig() { return JSON.parse(await fs.readFile(path.join(root,'config.json'),'utf8')); }
try {
  await scenario('refuse-unisolated-launch', async () => {
    const env = {...process.env}; delete env.SECRET_TUNNEL_QA_ROOT;
    const result = spawnSync(binary, [], {env, timeout:10000, encoding:'utf8'});
    assert.equal(result.status, 2);
    assert.match(result.stderr, /Refusing to start non-isolated QA app/);
  });
  const env = {...process.env, SECRET_TUNNEL_QA_ROOT:root, TAURI_WEBDRIVER_PORT:String(port)};
  delete env.SECRET_TUNNEL_TEST_CONFIG_DIR; delete env.SECRET_TUNNEL_TEST_VARIANT;
  const log = await fs.open(path.join(out,'application.log'),'w');
  child = spawn(binary, [], {env, stdio:['ignore',log.fd,log.fd]});
  await log.close();
  await scenario('native-window-and-ipc', async () => {
    report.webdriver_readiness = await waitForWebview({base,
      isRunning:() => child.exitCode === null && child.signalCode === null});
    browser = await WebDriver.newSession({hostname:'127.0.0.1', port, path:'/', logLevel:'error',
      connectionRetryCount:0, connectionRetryTimeout:15000,
      capabilities:{browserName:'tauri', 'wdio:tauriServiceOptions':{windowLabel:'main'}}});
    session = browser.sessionId;
    await until(() => script('return !!window.__TAURI_INTERNALS__ && !!document.querySelector("nav.tabs");'));
    const config = await ipc('get_config');
    assert.equal(config.servers.length, 1);
    assert.equal(config.settings.start_tunnel_on_launch, false);
    assert.equal(config.settings.check_updates, false);
    assert.equal((await ipc('tunnel_status')).state, 'stopped');
  });
  await scenario('idle-tunnel-scene-and-keyboard-controls', async () => {
    await until(() => script("return document.querySelector('.hero')?.dataset.phase === 'stopped'"));
    assert.equal(await script('return document.querySelector(".tunnelAction").textContent;'), 'Старт');
    assert.equal(await script('return document.querySelector(".restartButton").getAttribute("aria-label");'), 'Перезапуск');
    assert.equal(await script('return document.querySelectorAll(".tunnelScene .lane").length;'), 0);
    assert.equal(await script('return getComputedStyle(document.querySelector(".exitLamp")).animationName;'), 'none');
    assert.equal(await script('return document.querySelector(".hero").scrollWidth <= document.querySelector(".hero").clientWidth + 1;'), true);
    await script('document.querySelector(".tunnelAction").focus();');
    assert.equal(await script('return document.activeElement.matches(".tunnelAction");'), true);
    assert.equal((await ipc('tunnel_status')).state, 'stopped');
  });
  await scenario('workspace-navigation-and-on-demand-journal', async () => {
    assert.equal(await script('return document.querySelectorAll(".workspacePrimaryNav button").length;'), 5);
    assert.equal(await script('return !!document.querySelector(".logDock");'), false);
    assert.equal(await script('return document.querySelector(".overviewDetails").open;'), false);
    await click("//header[contains(@class,'workspaceHeader')]//button[normalize-space()='Журнал']");
    await until(() => script('return !!document.querySelector(".logDock");'));
    await click("//button[contains(@class,'logTitle')]");
    await until(() => script('return !document.querySelector(".logDock");'));
    await nav('Серверы');
    assert.equal(await script('return [...document.querySelectorAll(".workspaceSubnav button")].map(b=>b.textContent).join("|");'), 'Профили|Каталог серверов');
    assert.equal(await script('return [...document.querySelectorAll(".workspaceToolsNav button")].map(b=>b.textContent).join("|");'), 'SSH-терминал|Монитор сервера');
  });
  await scenario('edit-server-through-ui-persists-native-config', async () => {
    await nav('Серверы');
    await type("//label[span[normalize-space()='Название']]/input", 'QA saved server');
    await click("//button[normalize-space()='Сохранить']");
    await until(async () => (await diskConfig()).servers[0].name === 'QA saved server');
    assert.equal((await ipc('get_config')).servers[0].name, 'QA saved server');
    await until(() => script('return document.querySelector(".profileItem[aria-selected=true] .profileName")?.textContent.startsWith("QA saved server");'));
  });
  await scenario('native-validation-rejects-invalid-profile-without-writing', async () => {
    const before = await fs.readFile(path.join(root,'config.json'));
    const config = await ipc('get_config');
    await assert.rejects(() => ipc('save_server', {server:{...config.servers[0], port:0}}));
    assert.deepEqual(await fs.readFile(path.join(root,'config.json')), before);
  });
  await scenario('application-patch-preserves-other-native-settings', async () => {
    const before = await ipc('get_config');
    const processRule = process.platform === 'win32' ? 'QaUnusedApplication.exe' : 'dev.secrettunnel.qa.uninstalled';
    const updated = await ipc('save_application_settings', {patch:{redirect_processes:[processRule]}});
    assert.deepEqual(updated.settings.redirect_processes,[processRule]);
    for (const [key,value] of Object.entries(before.settings)) {
      if(key!=='redirect_processes')assert.deepEqual(updated.settings[key],value,`Unexpected change: ${key}`);
    }
    await assert.rejects(() => ipc('save_application_settings',{patch:{dns:{}}}));
    await ipc('save_application_settings',{patch:{redirect_processes:before.settings.redirect_processes}});
  });
  await scenario('language-theme-and-reload', async () => {
    await nav('Настройки');
    await script('const s=document.querySelector("select[aria-label=Язык]");s.value="en";s.dispatchEvent(new Event("change",{bubbles:true}));');
    await until(() => script('return document.documentElement.lang === "en";'));
    await script('const s=document.querySelector(".appearanceFields select:not([aria-label])");s.value="light";s.dispatchEvent(new Event("change",{bubbles:true}));');
    await until(() => script('return document.documentElement.dataset.theme === "light";'));
    await script('window.__qa_page_before_reload = true;');
    await request('POST','/refresh',{});
    // WKWebView replaces the automation bridge during navigation. A query sent
    // into the old document can lose its callback; readiness is still asserted below.
    await delay(500);
    await until(() => script('return !window.__qa_page_before_reload && !!document.querySelector("nav.tabs") && document.documentElement.lang === "en" && document.documentElement.dataset.theme === "light";'));
    assert.equal(await script('return document.documentElement.dataset.theme;'), 'light');
    assert.equal((await ipc('get_config')).servers[0].name, 'QA saved server');
  });
  await fs.writeFile(path.join(out,'window.png'), Buffer.from(await request('GET','/screenshot'), 'base64'));
  report.status = 'PASS';
} catch (error) {
  report.error = String(error);
  process.exitCode = 1;
} finally {
  if (browser) await browser.deleteSession().catch(() => {});
  if (child && child.exitCode === null && child.signalCode === null) {
    const exited = new Promise(resolve => child.once('exit', resolve));
    child.kill('SIGTERM');
    await Promise.race([exited, delay(3000)]);
    if (child.exitCode === null && child.signalCode === null) { child.kill('SIGKILL'); await exited; }
  }
  report.cleaned_up = !child || child.exitCode !== null || child.signalCode !== null;
  await fs.writeFile(path.join(out,'results.json'), JSON.stringify(report,null,2));
  if (await fs.readFile(path.join(root,'.qa-owned'),'utf8') === 'secret-tunnel-desktop-qa-v1\n') {
    await fs.rm(root,{recursive:true});
  }
  console.log(JSON.stringify({...report, artifacts:path.relative(repo,out)},null,2));
}
