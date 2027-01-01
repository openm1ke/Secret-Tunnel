// Run through playwright-cli run-code --filename. Real DOM, isolated Tauri IPC.
async page => {
  const testUrl = new URL(page.url()).origin + '/';
  const errors = [], passed = [];
  await page.evaluate(() => { localStorage.removeItem('editor-test-language'); localStorage.removeItem('editor-test-theme'); });
  page.on('pageerror', error => errors.push(error.message));
  const assert = (value, message) => { if (!value) throw Error(message); };
  await page.addInitScript(() => {
    if (window.top !== window) return;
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
  const caseOf = async (title,run) => {try {await run();passed.push(title);}catch(error){throw Error(title+': '+error.message+' JS: '+errors.join('; '));}};

  await caseOf('workspace panes use available width without overlapping fields or app controls',async()=>{
    await reset();
    await page.evaluate(()=>{
      const f=window.__editorFixture;
      f.config.servers[0].name='Exit '+ 'Z'.repeat(135);
      f.config.servers[1].name='Relay '+ 'Q'.repeat(140);
      f.config.servers[0].jump_server_id='beta';
      f.config.servers.push(...Array.from({ length: 10 }, (_, i) => ({...f.config.servers[1], id:'test-'+i, name:'Test '+i})));
      f.apps=Array.from({length:24},(_,i)=>({id:'demo-'+i,name:'Demo application '+i,executable:'C:\\Programs\\Demo'+i+'.exe',patterns:['demo'+i+'.exe'],source:'manual'}));
      f.config.settings={...f.config.settings,redirect_processes:f.apps.slice(0,8).flatMap(a=>a.patterns),windows_app_guard:true,windows_system_dns:true,priority_udp_ssh:false,ssh_tuning:{cipher:'auto',channel_buffer_messages:32,channel_receive_window_bytes:4194304,tcp_interactive_bytes:null}};
      f.statusOverride={state:'running',app_version:'0.4.1',server_id:'beta',server_name:'Demo exit',country_code:'',country_name:'',country_flag:'',last_error:'',proxy_id:'one',proxy_name:'Local',pid:null,proxy_host:'127.0.0.1',proxy_port:1080,ssh_engine:'embedded',ssh_route:['Relay','Exit'],ip:'203.0.113.8',rx_total:0,tx_total:0,started_at:Math.floor(Date.now()/1000)-120,dns:{resolver:'94.140.14.14',domains:'selected',tls:{server_name:'dns.adguard-dns.com',port:853}},checks:{running:false,report:null}};
      f.redirectOverride={running:true,starting:false,platform:'windows',administrator:true,component_available:true,application_guard:{active:true,ready:true},supports_domains:true};
    });
    await page.waitForTimeout(2700);
    for(const theme of ['light','dark']) {
      await nav('Настройки').click();await page.getByRole('combobox',{name:'Тема',exact:true}).selectOption(theme);
      for(const [width,height] of [[819,576],[960,720],[1024,720],[1280,800],[1920,1080]]) {
        await page.setViewportSize({width,height});
        for(const [tab,selector] of [['Серверы','.serverProfiles'],['Приложения','.appsPanel'],['Диагностика','.privacyPanel'],['Настройки','.settingsPanel'],['Обзор','.connect']]) {
          await nav(tab).click();await page.locator(selector).waitFor();
          assert(await page.locator(selector).evaluate(el=>el.scrollWidth<=el.clientWidth+1),tab+' pane overflows '+width);
          assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),tab+' viewport overflows '+width);
          if(tab==='Настройки') {
            assert(await page.locator('.settingsColumns').evaluate(el=>el.scrollWidth<=el.clientWidth+1),'settings overflow with a long profile name');
          }
          if(tab==='Серверы') {
            assert(await page.locator('.serverPath').evaluate(el=>el.clientHeight<60),'long route pushes the rest of the form down');
            assert(await page.locator('.profileItem').first().evaluate(el=>[...el.children].every(row=>row.clientHeight>=12)),'profile metadata clipped');
            const advanced = page.locator('.serverEditor .advanced > summary');
            await advanced.click();
            assert(await page.locator('.serverEditor .advanced select').first().evaluate(el=>el.clientWidth<=el.parentElement.clientWidth+1),'host verification selector exceeds form');
            await advanced.click();
            assert(await page.locator('.serverEditor > .formGrid').evaluate(el=>[...el.querySelectorAll('input,select')].every(input=>input.getBoundingClientRect().right<=el.getBoundingClientRect().right+1)),'server input exceeds form');
          }
          if(tab==='Приложения') {
            if (width===819 && theme==='light') {
              const modes = page.locator('.appPriority input');
              await modes.nth(0).check();
              await page.waitForFunction(()=>window.__editorFixture.config.settings.app_udp_routes?.[0]?.game===false);
              await modes.nth(1).check();
              await page.waitForFunction(()=>window.__editorFixture.config.settings.app_udp_routes?.[0]?.game===true);
              assert(!await modes.nth(0).isChecked(),'game replaces media');
              await modes.nth(2).check();
              await page.waitForFunction(()=>window.__editorFixture.config.settings.app_udp_routes?.length===2);
              await page.getByText('Правила сохранены. Для смены SSH переподключите туннель.', {exact:true}).waitFor();
              await page.evaluate(()=>{window.__editorFixture.statusOverride.started_at+=1;});
              await page.getByText('Правила действуют для новых соединений.', {exact:true}).waitFor();
            }
            const gap=await page.locator('.appGrid').evaluate(el=>el.getBoundingClientRect().top-el.previousElementSibling.getBoundingClientRect().bottom);
            assert(gap<45,'unused vertical space above apps: '+gap);
            assert(await page.locator('.appPriority').first().evaluate(el=>el.scrollWidth<=el.clientWidth+1),'priority control overflows');
          }
          if(tab==='Настройки' && width===1920) {
            assert(await page.locator('.settingsPanel').evaluate(el=>el.clientWidth>1100),'settings do not use wide pane');
          }
          if(width===1920 && theme==='dark')await page.screenshot({path:'output/playwright/refined-'+tab+'.png'});
        }
      }
    }
  });
  await nav('Настройки').click();await page.getByRole('combobox',{name:'Язык',exact:true}).selectOption('en');
  for(const theme of ['light','dark']) {
    await page.getByRole('navigation').getByRole('button',{name:'Settings',exact:true}).click();
    await page.getByRole('combobox',{name:'Theme',exact:true}).selectOption(theme);
    for(const width of [960,1920]) {
      await page.setViewportSize({width,height:1000});
      for(const [tab,selector] of [['Servers','.serverProfiles'],['Apps','.appsPanel'],['Diagnostics','.privacyPanel'],['Settings','.settingsPanel'],['Overview','.connect']]) {
        await page.getByRole('navigation').getByRole('button',{name:tab==='Servers'?/^Servers/:tab,exact:tab!=='Servers'}).click();await page.locator(selector).waitFor();
        assert(await page.locator(selector).evaluate(el=>el.scrollWidth<=el.clientWidth+1),tab+' English pane overflows '+width);
      }
    }
  }
  await page.getByRole('navigation').getByRole('button',{name:'Settings',exact:true}).click();
  await page.getByRole('combobox',{name:'Language',exact:true}).selectOption('ru');
  await page.getByRole('combobox',{name:'Тема',exact:true}).selectOption('light');
  await page.setViewportSize({width:1440,height:1000});
  for(const platform of ['macos','windows']) {
    await page.evaluate(platform=>{window.__editorFixture.redirectOverride.platform=platform;},platform);
    await page.waitForTimeout(2700);
    await nav('Серверы').click();await page.screenshot({path:'output/playwright/refined-doc-server-'+platform+'.png'});
    await nav('Настройки').click();await page.screenshot({path:'output/playwright/refined-doc-settings-'+platform+'.png'});
  }
  if(errors.length)throw Error(errors.join('\n'));
  return 'PASS: pane widths, form bounds, compact app controls and theme/size matrix';
}
