// Run through playwright-cli run-code --filename. Real DOM, isolated Tauri IPC.
async page => {
  const testUrl = new URL(page.url()).origin + '/';
  const errors = [], passed = [];
  await page.evaluate(() => { localStorage.removeItem('editor-test-language'); localStorage.removeItem('editor-test-theme'); });
  page.on('pageerror', error => errors.push(error.message));
  const assert = (value, message) => { if (!value) throw Error(message); };
  await page.addInitScript(() => {
    localStorage.setItem('secret-tunnel.language', localStorage.getItem('editor-test-language') || 'ru');
    localStorage.setItem('secret-tunnel.appearance', localStorage.getItem('editor-test-theme') || 'light');
    const clone = value => JSON.parse(JSON.stringify(value));
    const server = (id,name,host) => ({id,name,host,port:22,user:'demo',key_path:'/demo/'+id+'.key',host_key_sha256:'SHA256:'+'A'.repeat(43),jump_server_id:null,compression:false,strict_host_key_checking:'yes',connect_timeout:1,server_alive_interval:15,server_alive_count_max:3});
    const f = window.__editorFixture = {
      config: {selected_server_id:'alpha',selected_proxy_id:'one',servers:[server('alpha','Alpha SSH','203.0.113.10'),server('beta','Beta SSH','198.51.100.20')],proxies:[{id:'one',name:'Proxy One',host:'127.0.0.1',port:1080},{id:'two',name:'Proxy Two',host:'127.0.0.1',port:1081}],settings:{redirect_cli_path:'',redirect_processes:[],domain_rules:[],ipinfo_token:'',ssh_engine:'embedded',hide_sensitive:true,verify_proxy_on_start:false,auto_reconnect:false,reconnect_delay_seconds:3,start_tunnel_on_launch:false,clear_logs_on_start:false,check_updates:false}},
      calls: [], holds: {}, pending: {}, failures: {}, keyStates: {},
      hold(command) { this.holds[command] = (this.holds[command] || 0) + 1; },
      release(command, override) { const item = this.pending[command]?.shift(); if (!item) throw Error('No pending '+command); item.resolve(override === undefined ? item.output : override); },
    };
    window.__TAURI_INTERNALS__ = {transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke: async (command,args) => {
      f.calls.push({command,args:command==='ssh_key_unlock'?{keyPath:args.keyPath,hasPassphrase:Boolean(args.passphrase),remember:args.remember===true}:clone(args || {})});
      if(f.failures[command]) {delete f.failures[command];throw Error('fixture write failed');}
      let output=null;
      if(command==='get_config') output=clone(f.config);
      if(command==='save_server') {f.config.servers=f.config.servers.filter(s=>s.id!==args.server.id).concat(clone(args.server));output=clone(f.config);}
      if(command==='save_proxy') {f.config.proxies=f.config.proxies.filter(p=>p.id!==args.proxy.id).concat(clone(args.proxy));output=clone(f.config);}
      if(command==='delete_server') {f.config.servers=f.config.servers.filter(s=>s.id!==args.id);if(f.config.selected_server_id===args.id)f.config.selected_server_id=f.config.servers[0]?.id || '';output=clone(f.config);}
      if(command==='delete_proxy') {f.config.proxies=f.config.proxies.filter(p=>p.id!==args.id);if(f.config.selected_proxy_id===args.id)f.config.selected_proxy_id=f.config.proxies[0]?.id || '';output=clone(f.config);}
      if(command==='select_server') {f.config.selected_server_id=args.id;output=clone(f.config);}
      if(command==='select_proxy') {f.config.selected_proxy_id=args.id;output=clone(f.config);}
      if(command==='save_application_settings') {f.config.settings={...f.config.settings,...clone(args.patch)};output=clone(f.config);}
      if(command==='save_settings') {f.config.settings=clone(args.settings);output=clone(f.config);}
      if(command==='default_settings') output={...clone(f.config.settings),reconnect_delay_seconds:3,ipinfo_token:'',auto_reconnect:false};
      if(command==='test_server') output='fixture SSH passed';
      if(command==='ssh_key_state') output=clone(f.keyStates[args.keyPath] || {encrypted:false,unlocked:true,fingerprint:'fixture'});
      if(command==='ssh_key_unlock') {f.unlockExactPhrase=args.passphrase==='  fixture 🔑 phrase  ';f.keyStates[args.keyPath].unlocked=true;f.keyStates[args.keyPath].remembered=args.remember===true;output=clone(f.keyStates[args.keyPath]);}
      if(command==='ssh_key_remove_saved') {f.keyStates[args.keyPath].remembered=false;f.keyStates[args.keyPath].unlocked=false;}
      if(command==='ssh_key_forget') {Object.values(f.keyStates).filter(key=>key.fingerprint===args.fingerprint).forEach(key=>key.unlocked=false);}
      if(command==='plugin:dialog|open') output='/demo/chosen.key';
      if(command==='desktop_files_available') output=true;
      if(command==='tunnel_status') output=f.statusOverride || {state:'stopped',app_version:'0.3.43',ssh_engine:'embedded',ssh_route:[],ip:'',country_code:'',country_name:'',rx_total:0,tx_total:0,last_error:'',checks:{running:false,report:null}};
      if(command==='scan_installed_applications')output=f.apps || [];
      if(['get_logs','traffic_history','session_history','speedtest_history'].includes(command))output=[];
      if(['start_redirect','restart_redirect'].includes(command))output='applied';
      if(command==='redirect_status')output=f.redirectOverride || {running:false,starting:false,platform:'windows',requires_administrator:true,supports_domains:true,administrator:false,component_available:false,last_error:''};
      if(command==='application_icons')output={};
      if(command==='update_status')output={running:false,ready:false,error:''};
      if(f.holds[command]) {f.holds[command]--;return new Promise(resolve => (f.pending[command] ||= []).push({resolve,output}));}
      return output;
    }};
  });
  const nav = title => page.getByRole('navigation').getByRole('button',{name:title==='Серверы'?/^Серверы(?:\s|$)/:title==='Servers'?/^Servers(?:\s|$)/:title,exact:!['Серверы','Servers'].includes(title)});
  const reset = async (tab='Серверы') => {await page.goto(testUrl);if(tab==='Локальный прокси')await nav('Настройки').click();await nav(tab).click();await page.getByRole('listbox').getByRole('option').first().waitFor();};
  const option = name => page.getByRole('listbox').getByRole('option',{name:new RegExp(name)});
  const name = () => page.getByRole('textbox',{name:'Название',exact:true});
  const save = () => page.getByRole('button',{name:'Сохранить',exact:true});
  const idle = async () => {await page.waitForFunction(()=>![...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Сохранить')?.disabled);};
  const hold = command => page.evaluate(command=>window.__editorFixture.hold(command),command);
  const pending = command => page.waitForFunction(command=>window.__editorFixture.pending[command]?.length,command);
  const release = command => page.evaluate(command=>window.__editorFixture.release(command),command);
  const caseOf = async (title,run) => {try {await run();passed.push(title);}catch(error){throw Error(title+': '+error.message);}};

  await caseOf('hidden desktop pauses polling and refreshes on return',async()=>{
    await page.goto(testUrl);
    await page.waitForFunction(()=>window.__editorFixture.calls.some(c=>c.command==='redirect_status'));
    const count = () => page.evaluate(()=>window.__editorFixture.calls.filter(c=>c.command==='redirect_status').length);
    await page.evaluate(()=>{
      Object.defineProperty(document,'visibilityState',{configurable:true,value:'hidden'});
      document.dispatchEvent(new Event('visibilitychange'));
    });
    const before = await count();
    await page.waitForTimeout(3000);
    assert(await count()===before,'polled while hidden');
    await page.evaluate(()=>{
      delete document.visibilityState;
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await page.waitForFunction(n=>window.__editorFixture.calls.filter(c=>c.command==='redirect_status').length>n,before,{timeout:2000});
  });
  await caseOf('workspace keeps five main sections and every advanced destination',async()=>{
    await page.goto(testUrl);
    await page.locator('.workspacePrimaryNav button').first().waitFor();
    assert(await page.locator('.workspacePrimaryNav button').count()===5,'wrong primary section count');
    await nav('Серверы').click();
    for(const text of ['SSH-терминал','Монитор сервера'])assert(await page.locator('.workspaceToolsNav').getByRole('button',{name:text,exact:true}).isVisible(),'missing '+text);
    for(const text of ['Профили','Каталог серверов'])assert(await page.locator('.workspaceSubnav').getByRole('button',{name:text,exact:true}).count()===1,'missing '+text);
    await nav('Настройки').click();
    for(const text of ['Общие','Локальный прокси','О программе'])assert(await page.locator('.workspaceSubnav').getByRole('button',{name:text,exact:true}).count()===1,'missing '+text);
    await nav('Диагностика').click();
    for(const text of ['Приватность','Скорость','Статистика'])assert(await page.locator('.workspaceSubnav').getByRole('button',{name:text,exact:true}).count()===1,'missing '+text);
    await nav('Приложения').click();assert(await page.locator('.workspaceSubnav').getByRole('button',{name:'Домены',exact:true}).count()===1,'domain rules lost');
  });
  await caseOf('overview hides technical detail and journal until requested',async()=>{
    await page.goto(testUrl);await page.locator('.overviewDetails').waitFor({state:'attached'});
    assert(!await page.locator('.overviewDetails').evaluate(el=>el.open),'details start open');
    assert(await page.locator('.logDock').count()===0,'journal occupies overview');
    await page.getByRole('button',{name:'Журнал',exact:true}).click();await page.locator('.logDock').waitFor();
    await page.locator('.logTitle').click();await page.locator('.logDock').waitFor({state:'detached'});
    await page.locator('.overviewDetails > summary').click();await page.getByRole('combobox',{name:'Локальный прокси для приложений',exact:true}).waitFor();
  });
  await caseOf('stopped SSH does not hide active blocking or claim DNS is running',async()=>{
    await page.goto(testUrl);
    await page.evaluate(()=>{window.__editorFixture.redirectOverride={running:true,starting:false,platform:'windows',component_available:true,application_guard:{active:true,ready:true,error:''},last_error:''};});
    const summary=page.locator('.overviewSummary');
    await summary.getByText('Служба блокировки активна',{exact:true}).waitFor();
    await summary.getByText('Без SSH',{exact:true}).waitFor();
    await summary.getByText('Нет данных в этом сеансе',{exact:true}).waitFor();
    assert(await summary.getByText('DNS over TLS',{exact:true}).count()===0,'stopped tunnel claims DNS active');
  });
  await caseOf('workspace reflows at desktop widths in both themes and languages',async()=>{
    for(const [language,theme] of [['ru','light'],['en','dark']]) {
      await page.evaluate(([language,theme])=>{localStorage.setItem('editor-test-language',language);localStorage.setItem('editor-test-theme',theme);},[language,theme]);
      await page.reload();await page.locator('.overviewSummary').waitFor();
      for(const [width,height] of [[1024,768],[1280,800],[1440,900]]) {
        await page.setViewportSize({width,height});
        assert(await page.locator('.workspaceContent').evaluate(el=>el.scrollWidth<=el.clientWidth+1),'workspace horizontal overflow');
        assert(await page.locator('.sidebar').evaluate(el=>el.scrollHeight<=el.clientHeight+1),'sidebar hides primary navigation');
      }
      await page.screenshot({path:`output/playwright/workspace-${language}-${theme}.png`});
    }
    await page.evaluate(()=>{localStorage.setItem('editor-test-language','ru');localStorage.setItem('editor-test-theme','light');});
    await page.setViewportSize({width:1180,height:1000});
  });
  await caseOf('overview renders connected and disconnected demo states for the guide',async()=>{
    await page.goto(testUrl);await page.setViewportSize({width:1280,height:900});
    await page.locator('.overviewSummary').getByText('Выключен',{exact:true}).waitFor();
    await page.screenshot({path:'output/playwright/workspace-guide-off.png'});
    await page.evaluate(()=>{
      window.__editorFixture.statusOverride={state:'running',app_version:'0.3.57',ssh_engine:'embedded',server_name:'Выход DE',ssh_route:['Шлюз RU','Выход DE'],ip:'203.0.113.42',country_code:'DE',country_name:'Германия',rx_total:10000,tx_total:1000,started_at:Date.now()/1000-1800,last_error:'',checks:{running:false,report:null},dns:{resolver:'94.140.14.14',domains:'selected',tls:{server_name:'dns.adguard-dns.com',port:853}}};
      window.__editorFixture.redirectOverride={running:true,starting:false,platform:'windows',component_available:true,last_error:'',application_guard:{active:true,ready:true,error:''}};
    });
    await page.locator('.overviewSummary').getByText('DNS over TLS',{exact:true}).waitFor();
    await page.screenshot({path:'output/playwright/workspace-guide-on.png'});
    await page.setViewportSize({width:1180,height:1000});
  });
  await caseOf('save keeps the edited server independent of the connection',async()=>{
    await reset();await option('Beta SSH').click();await name().fill('Beta edited');await save().click();await idle();
    assert(await name().inputValue()==='Beta edited','editor jumped after save');
    assert(await page.evaluate(()=>window.__editorFixture.config.selected_server_id)==='alpha','save changed connection profile');
    assert(await option('Beta edited').getAttribute('aria-selected')==='true','wrong editing highlight');
  });
  await caseOf('new Russian name creates an ID; manual ID stays fixed',async()=>{
    await reset();await page.getByRole('button',{name:'Добавить',exact:true}).click();await name().fill('Москва');
    await page.locator('.serverEditor .advanced > summary').click();
    const id=page.getByRole('textbox',{name:'ID',exact:true});assert(await id.inputValue()==='moskva','missing transliteration');
    await id.fill('manual-id');await name().fill('Омск');await page.getByLabel('Адрес сервера',{exact:true}).fill('203.0.113.30');await save().click();await idle();
    assert(await id.inputValue()==='manual-id','manual ID changed');assert(await name().inputValue()==='Омск','new profile lost focus');
  });
  await caseOf('unsaved draft survives tab changes and polling',async()=>{
    await reset();await page.getByRole('button',{name:'Добавить',exact:true}).click();await name().fill('Unsaved new server');
    await page.getByRole('button',{name:'Обзор',exact:true}).click();await page.locator('.overviewDetails > summary').click();await nav('Серверы').click();
    await page.waitForTimeout(2700);assert(await name().inputValue()==='Unsaved new server','tab or poll discarded draft');
  });
  await caseOf('late server save cannot move focus or overwrite another draft',async()=>{
    await reset();await option('Beta SSH').click();await name().fill('Beta submitted');await hold('save_server');await save().click();await pending('save_server');
    await option('Alpha SSH').click();await name().fill('Alpha still editing');await release('save_server');await idle();
    assert(await name().inputValue()==='Alpha still editing','late save overwrote another editor');
  });
  await caseOf('edits made during save remain dirty through the next poll',async()=>{
    await reset();await option('Beta SSH').click();await name().fill('Beta submitted');await hold('save_server');await save().click();await pending('save_server');
    await name().fill('Beta newer unsaved');await release('save_server');await idle();await page.waitForTimeout(2700);
    assert(await name().inputValue()==='Beta newer unsaved','late save erased newer typing');await save().click();await idle();
    assert(await page.evaluate(()=>window.__editorFixture.config.servers.find(s=>s.id==='beta').name)==='Beta newer unsaved','newer edit not persisted');
  });
  await caseOf('stale configuration poll cannot undo a saved profile',async()=>{
    await reset();await option('Beta SSH').click();await hold('get_config');await pending('get_config');await name().fill('Beta after old poll');
    await save().click();await pending('get_config');await page.waitForFunction(()=>window.__editorFixture.config.servers.find(s=>s.id==='beta').name==='Beta after old poll');
    await release('get_config');await idle();assert(await name().inputValue()==='Beta after old poll','old poll replaced saved profile');
    assert(await option('Beta after old poll').count()===1,'old canonical list won');
  });
  await caseOf('failed save preserves the input and selection',async()=>{
    await reset();await option('Beta SSH').click();await name().fill('Beta unsaved after failure');await page.evaluate(()=>window.__editorFixture.failures.save_server=true);
    await save().click();await idle();await page.getByRole('alert').filter({hasText:'fixture write failed'}).waitFor();
    assert(await name().inputValue()==='Beta unsaved after failure','failure discarded draft');
  });
  await caseOf('deletion chooses a surviving profile without stealing newer focus',async()=>{
    await reset();await option('Beta SSH').click();await hold('delete_server');await page.getByRole('button',{name:'Удалить',exact:true}).click();await pending('delete_server');
    await option('Alpha SSH').click();await name().fill('Alpha during delete');await release('delete_server');await idle();
    assert(await name().inputValue()==='Alpha during delete','delete replaced later selection');assert(await option('Beta SSH').count()===0,'deleted row retained');
  });
  await caseOf('proxy save keeps its editor and connection selections separate',async()=>{
    await reset('Локальный прокси');await option('Proxy Two').click();await page.getByRole('spinbutton',{name:'Порт',exact:true}).fill('1088');await save().click();await idle();
    assert(await page.getByRole('spinbutton',{name:'Порт',exact:true}).inputValue()==='1088','proxy draft reset');
    assert(await page.evaluate(()=>window.__editorFixture.config.selected_proxy_id)==='one','proxy save changed connection');
  });
  await caseOf('late proxy save does not replace newer edits',async()=>{
    await reset('Локальный прокси');await option('Proxy Two').click();await name().fill('Proxy submitted');await hold('save_proxy');await save().click();await pending('save_proxy');
    await option('Proxy One').click();await name().fill('Proxy One unsaved');await release('save_proxy');await idle();
    assert(await name().inputValue()==='Proxy One unsaved','late proxy save changed draft');
  });
  await caseOf('key dialog result cannot modify a different server',async()=>{
    await reset();await option('Beta SSH').click();await hold('plugin:dialog|open');await page.getByRole('button',{name:'Выбрать файл ключа',exact:true}).click();await pending('plugin:dialog|open');
    await option('Alpha SSH').click();await release('plugin:dialog|open');await page.waitForTimeout(100);
    assert(await page.getByLabel('Приватный ключ SSH',{exact:true}).inputValue()==='/demo/alpha.key','key written to different server');
  });
  await caseOf('SSH result for the old host is not displayed on changed input',async()=>{
    await reset();await option('Beta SSH').click();await hold('test_server');await page.getByRole('button',{name:'Проверить SSH и агент',exact:true}).click();await pending('test_server');
    await page.getByLabel('Адрес сервера',{exact:true}).fill('203.0.113.99');await release('test_server');await page.waitForFunction(()=>![...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Проверить SSH и агент')?.disabled);
    assert(await page.locator('.checkResult.ok').count()===0,'stale host check shown as success');
    await save().click();await idle();assert(await page.evaluate(()=>window.__editorFixture.config.servers.find(s=>s.id==='beta').host_key_sha256)===null,'changed host kept old trusted pin');
  });
  await caseOf('settings save cannot erase changes made while it was pending',async()=>{
    await reset();await page.getByRole('button',{name:'Настройки',exact:true}).click();const dns=page.getByRole('combobox',{name:'DNS через туннель',exact:true});
    await dns.selectOption('9.9.9.9');await hold('save_settings');await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();await pending('save_settings');
    await dns.selectOption('8.8.8.8');await release('save_settings');await page.waitForFunction(()=>![...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Сохранить настройки')?.disabled);await page.waitForTimeout(2700);
    assert(await dns.inputValue()==='8.8.8.8','late settings save lost newer DNS choice');
  });
  await caseOf('DoT enforces selected DNS and validates certificate names before saving',async()=>{
    await reset();await page.getByRole('button',{name:'Настройки',exact:true}).click();
    const mode=page.getByRole('combobox',{name:'DNS от VPS до резолвера',exact:true});await mode.selectOption('tls');
    const domains=page.getByRole('combobox',{name:'DNS для доменных адресов SOCKS',exact:true});
    assert(await domains.isDisabled() && await domains.inputValue()==='selected','DoT permitted system DNS');
    const tlsName=page.getByRole('textbox',{name:'TLS-имя DNS-сервера',exact:true});
    await tlsName.fill('https://invalid.example');assert(await page.getByRole('button',{name:'Сохранить настройки',exact:true}).isDisabled(),'invalid TLS name allowed save');
    await page.getByRole('combobox',{name:'DNS через туннель',exact:true}).selectOption('9.9.9.9');
    assert(await tlsName.inputValue()==='dns.quad9.net','preset TLS name was not updated');
    await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();await idle();
    assert(await page.evaluate(()=>window.__editorFixture.config.settings.dns.tls.server_name)==='dns.quad9.net','TLS policy was lost at IPC');
    await mode.selectOption('plain');assert(!await domains.isDisabled(),'plain mode kept domain resolver locked');
  });
  await caseOf('backup selection is an unsaved edit and survives polling',async()=>{
    await reset();await page.getByRole('button',{name:'Настройки',exact:true}).click();const backup=page.getByRole('combobox',{name:'Резервный маршрут',exact:true});await backup.selectOption('beta');await page.waitForTimeout(2700);
    assert(await backup.inputValue()==='beta','poll discarded backup change');
  });
  await caseOf('settings reset retains edits made while defaults were loading',async()=>{
    await reset();await page.getByRole('button',{name:'Настройки',exact:true}).click();await hold('default_settings');await page.getByRole('button',{name:'Вернуть по умолчанию',exact:true}).click();await pending('default_settings');
    const dns=page.getByRole('combobox',{name:'DNS через туннель',exact:true});await dns.selectOption('9.9.9.9');await release('default_settings');await page.waitForFunction(()=>![...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Сохранить настройки')?.disabled);
    assert(await dns.inputValue()==='9.9.9.9','defaults erased later edit');
  });
  await caseOf('connection selection accepts the command before an older poll returns',async()=>{
    await reset();await page.getByRole('button',{name:'Обзор',exact:true}).click();await page.locator('.overviewDetails > summary').click();await hold('get_config');await pending('get_config');
    await page.getByRole('combobox',{name:'Сервер',exact:true}).selectOption('beta');await page.locator('.workspaceSession').getByText('Beta SSH',{exact:true}).waitFor();
    await release('get_config');await nav('Серверы').click();await idle();assert(await name().inputValue()==='Alpha SSH','connection selection moved the independent editor');
  });
  await caseOf('deleting the current server opens the surviving selection',async()=>{
    await reset();await option('Beta SSH').click();await page.getByRole('button',{name:'Удалить',exact:true}).click();await idle();
    assert(await name().inputValue()==='Alpha SSH','deleted server stayed in a clean form');
  });
  await caseOf('new proxy keeps its manual ID and editing focus',async()=>{
    await reset('Локальный прокси');await page.getByRole('button',{name:'Добавить',exact:true}).click();await name().fill('Москва');await page.getByRole('textbox',{name:'ID',exact:true}).fill('three');
    await page.getByRole('spinbutton',{name:'Порт',exact:true}).fill('1082');await save().click();await idle();assert(await page.getByRole('textbox',{name:'ID',exact:true}).inputValue()==='three','new proxy lost focus');
  });
  await caseOf('failed proxy save retains newer input',async()=>{
    await reset('Локальный прокси');await option('Proxy Two').click();await page.getByRole('spinbutton',{name:'Порт',exact:true}).fill('1099');await page.evaluate(()=>window.__editorFixture.failures.save_proxy=true);await save().click();await idle();
    assert(await page.getByRole('spinbutton',{name:'Порт',exact:true}).inputValue()==='1099','failed proxy save erased input');
  });
  await caseOf('deleting the current proxy opens the surviving selection',async()=>{
    await reset('Локальный прокси');await option('Proxy Two').click();await page.getByRole('button',{name:'Удалить',exact:true}).click();await idle();assert(await name().inputValue()==='Proxy One','deleted proxy stayed in form');
  });
  await caseOf('key dialog does not overwrite a manually edited key path',async()=>{
    await reset();await option('Beta SSH').click();await hold('plugin:dialog|open');await page.getByRole('button',{name:'Выбрать файл ключа',exact:true}).click();await pending('plugin:dialog|open');
    await page.getByLabel('Приватный ключ SSH',{exact:true}).fill('/demo/manually-entered.key');await release('plugin:dialog|open');await page.waitForTimeout(100);
    assert(await page.getByLabel('Приватный ключ SSH',{exact:true}).inputValue()==='/demo/manually-entered.key','dialog erased manual key path');
  });
  await caseOf('English/dark and minimum-width form keep their controls',async()=>{
    await page.evaluate(()=>{localStorage.setItem('editor-test-language','en');localStorage.setItem('editor-test-theme','dark');});await page.reload();await page.setViewportSize({width:860,height:900});await nav('Servers').click();
    await page.getByRole('button',{name:'Save',exact:true}).waitFor();assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'horizontal overflow at minimum size');
    await page.screenshot({path:'output/playwright/editors-en-dark-860.png'});await page.evaluate(()=>{localStorage.removeItem('editor-test-language');localStorage.removeItem('editor-test-theme');});
    await page.setViewportSize({width:1280,height:1000});await reset();await page.screenshot({path:'output/playwright/editors-ru-light.png'});
  });
  await caseOf('SSH timeout releases the check button and ignores its late success',async()=>{
    await reset();await option('Beta SSH').click();await page.clock.install();await hold('test_server');await page.getByRole('button',{name:'Проверить SSH и агент',exact:true}).click();await pending('test_server');await page.clock.fastForward(36000);
    await page.locator('.checkResult.error').waitFor();assert(await page.getByRole('button',{name:'Проверить SSH и агент',exact:true}).isEnabled(),'check stayed blocked after timeout');await release('test_server');await page.waitForTimeout(50);
    assert(await page.locator('.checkResult.ok').count()===0,'late native success replaced timeout');await page.clock.resume();
  });
  await caseOf('only the Rust Core diagnostic is available',async()=>{
    await reset();await page.getByRole('button',{name:'Настройки',exact:true}).click();assert(await page.getByRole('combobox',{name:/^Движок SSH/}).count()===0,'unexpected engine selector');
    await nav('Серверы').click();await option('Beta SSH').click();await hold('test_server');const check=page.getByRole('button',{name:'Проверить SSH и агент',exact:true});await check.click();await pending('test_server');
    await page.clock.fastForward(12000);assert(await page.locator('.checkResult.running').count()===1,'Rust Core diagnostic ended too early');
    await release('test_server');await page.locator('.checkResult.ok').waitFor();await page.clock.resume();
  });
  const encryptedBeta = async (remember=false) => {
    await reset();
    await page.evaluate(remember=>{window.__editorFixture.keyStates['/demo/beta.key']={encrypted:true,unlocked:false,fingerprint:'SHA256:fixture-beta',can_remember:remember};},remember);
    await option('Beta SSH').click();await page.getByLabel('Парольная фраза ключа',{exact:true}).waitFor();
  };
  await caseOf('key passphrase is cleared immediately and never saved in a profile',async()=>{
    await encryptedBeta();
    assert(await page.getByRole('button',{name:'Разблокировать ключ',exact:true}).evaluate(button=>button.scrollWidth<=button.clientWidth),'unlock label is clipped');
    await page.screenshot({path:'output/playwright/key-unlock-ru.png'});
    await page.getByLabel('Парольная фраза ключа',{exact:true}).fill('  fixture 🔑 phrase  ');
    await hold('ssh_key_unlock');await page.getByRole('button',{name:'Разблокировать ключ',exact:true}).click();await pending('ssh_key_unlock');
    assert(await page.getByLabel('Парольная фраза ключа',{exact:true}).inputValue()==='','phrase remained in the input');
    assert(await page.evaluate(()=>window.__editorFixture.unlockExactPhrase),'phrase whitespace or Unicode changed');
    await release('ssh_key_unlock');await page.getByText('Ключ разблокирован до закрытия приложения',{exact:true}).waitFor();
    await save().click();await idle();
    assert(!await page.evaluate(()=>JSON.stringify(window.__editorFixture.config).includes('fixture 🔑 phrase')),'phrase leaked into saved config');
    await page.getByRole('button',{name:'Забыть разблокировку',exact:true}).click();await page.getByLabel('Парольная фраза ключа',{exact:true}).waitFor();
    assert(await page.getByLabel('Парольная фраза ключа',{exact:true}).inputValue()==='','forget restored a secret input');
  });
  await caseOf('remembering is opt-in and deleting a saved phrase resets that choice',async()=>{
    await encryptedBeta(true);const remember=page.getByRole('checkbox',{name:'Запомнить фразу в системном хранилище',exact:true});
    assert(!await remember.isChecked(),'remembering defaults to on');await remember.check();
    await page.getByLabel('Парольная фраза ключа',{exact:true}).fill('  fixture 🔑 phrase  ');
    await page.getByRole('button',{name:'Разблокировать ключ',exact:true}).click();
    await page.getByText('Фраза сохранена в системном хранилище',{exact:true}).waitFor();
    assert(await page.evaluate(()=>window.__editorFixture.calls.filter(call=>call.command==='ssh_key_unlock').at(-1).args.remember),'remember option did not reach IPC');
    await page.getByRole('button',{name:'Удалить сохранённую фразу',exact:true}).click();await remember.waitFor();
    assert(!await remember.isChecked(),'forgetting would silently save again on next unlock');
    assert(!await page.evaluate(()=>JSON.stringify(window.__editorFixture.config).includes('fixture 🔑 phrase')),'saved phrase leaked into config');
  });
  await caseOf('late unlock cannot mark a different server key unlocked',async()=>{
    await encryptedBeta();await page.getByLabel('Парольная фраза ключа',{exact:true}).fill('public fixture');
    await hold('ssh_key_unlock');await page.getByRole('button',{name:'Разблокировать ключ',exact:true}).click();await pending('ssh_key_unlock');
    await option('Alpha SSH').click();await release('ssh_key_unlock');await page.waitForTimeout(300);
    assert(await name().inputValue()==='Alpha SSH','unlock changed the selected editor');
    assert(await page.getByText('Ключ разблокирован до закрытия приложения',{exact:true}).count()===0,'late unlock validated another key');
  });
  await caseOf('failed unlock clears the field and allows a new attempt',async()=>{
    await encryptedBeta();await page.evaluate(()=>{window.__editorFixture.failures.ssh_key_unlock=true;});
    await page.getByLabel('Парольная фраза ключа',{exact:true}).fill('wrong fixture');await page.getByRole('button',{name:'Разблокировать ключ',exact:true}).click();
    await page.getByRole('alert').waitFor();assert(await page.getByLabel('Парольная фраза ключа',{exact:true}).inputValue()==='','failed phrase remained');
    await page.getByLabel('Парольная фраза ключа',{exact:true}).fill('  fixture 🔑 phrase  ');await page.getByRole('button',{name:'Разблокировать ключ',exact:true}).click();
    await page.getByText('Ключ разблокирован до закрытия приложения',{exact:true}).waitFor();
  });
  await caseOf('app choices auto-apply without saving an unrelated DNS draft',async()=>{
    await reset();await nav('Настройки').click();
    const dns=page.getByRole('combobox',{name:'DNS через туннель',exact:true});
    await dns.selectOption('9.9.9.9');
    await page.evaluate(()=>{window.__editorFixture.apps=[{id:'demo',name:'Demo App',executable:'C:\\Demo.exe',patterns:['demo.exe'],source:'manual'}];});
    await nav('Приложения').click();
    await page.getByRole('checkbox',{name:'Направлять Demo App через туннель',exact:true}).check();
    await page.getByText('Изменения применены',{exact:true}).waitFor();
    assert(await page.evaluate(()=>window.__editorFixture.config.settings.redirect_processes.includes('demo.exe')),'selection was not saved');
    assert(await page.evaluate(()=>window.__editorFixture.config.settings.dns?.resolver!=='9.9.9.9'),'app save applied unrelated DNS draft');
    await nav('Настройки').click();assert(await dns.inputValue()==='9.9.9.9','app save discarded DNS draft');
  });
  await caseOf('app auto-apply failure stays visible and can be retried',async()=>{
    await reset();await page.evaluate(()=>{window.__editorFixture.apps=[{id:'demo',name:'Demo App',executable:'C:\\Demo.exe',patterns:['demo.exe'],source:'manual'}];window.__editorFixture.failures.save_application_settings=true;});
    await nav('Приложения').click();await page.getByRole('checkbox',{name:'Направлять Demo App через туннель',exact:true}).check();
    await page.getByText('Не удалось применить изменения',{exact:true}).waitFor();
    assert(!(await page.evaluate(()=>window.__editorFixture.config.settings.redirect_processes.includes('demo.exe'))),'failed save reported as applied');
    await page.getByRole('button',{name:'Повторить применение',exact:true}).click();await page.getByText('Изменения применены',{exact:true}).waitFor();
    assert(await page.evaluate(()=>window.__editorFixture.config.settings.redirect_processes.includes('demo.exe')),'retry did not save');
  });
  assert(errors.length===0,errors.join('\n'));
  return {passed:passed.length,scenarios:passed,native:'mocked; no user configuration or networking touched'};
}
