// UI-only fixtures via playwright-cli run-code --filename; no native interception.
async page => {
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(() => {
    if (!localStorage.getItem('secret-tunnel.language')) localStorage.setItem('secret-tunnel.language', 'ru');
    if (!localStorage.getItem('secret-tunnel.appearance')) localStorage.setItem('secret-tunnel.appearance', 'light');
    const queues = {send_bytes:16384,send_budget:8388608,receive_bytes:0,receive_budget:268435456};
    const main = {heartbeat:'confirmed',ack_age_ms:100,rtt_ms:23,pending_ms:null,timeout_ms:60000,payload_age_ms:7200000,
      active_flows:8,flow_limit:256,rejected_total:0,queues,peer:{fresh:false,sample_age_ms:17000,queues}};
    const config = {selected_server_id:'edited',selected_proxy_id:'local',servers:[{id:'edited',name:'Edited profile',host:'203.0.113.10',port:22,user:'demo',key_path:'~/.ssh/demo',jump_server_id:null,strict_host_key_checking:'yes',connect_timeout:8,server_alive_interval:15,server_alive_count_max:3}],proxies:[{id:'local',name:'Local',host:'127.0.0.1',port:1080}],settings:{redirect_cli_path:'',redirect_processes:[],domain_rules:[],ipinfo_token:'',ssh_engine:'embedded',hide_sensitive:true,verify_proxy_on_start:false,auto_reconnect:false,reconnect_delay_seconds:3,start_tunnel_on_launch:false,clear_logs_on_start:false,check_updates:false}};
    window.__transportFixture = {state:'running',app_version:'0.3.41',ssh_engine:'embedded',server_name:'Exit',ssh_route:['Entry','Exit'],proxy_host:'127.0.0.1',proxy_port:1080,ip:'',country_code:'',rx_total:10000,tx_total:1000,checks:{running:false,report:null},transport_health:main,
      priority_udp_ssh:{separate:true,error:null},priority_udp_health:{...main,heartbeat:'checking',rtt_ms:null,ack_age_ms:null,payload_age_ms:null}};
    const common={session:1,at_ms:Date.now(),protocol:'UDP',process:null,pid:null,application:null,uid:null,identity:'unknown',destination_hidden:false,destination:'203.0.113.42',requested_destination:null,port:443,name:null,action:'tunnel',channel:'unknown',proxy_port:null,route:['Entry','Exit'],rule:null,outcome:'observed',error:null};
    const seed=[
      {...common,id:4,source:'interceptor',process:'Example Helper (Renderer)',pid:123,identity:'process_log',proxy_port:1081},
      {...common,id:3,source:'socks',channel:'main',proxy_port:1081,outcome:'failed',error:'fixture-private-error',failure_stage:'relay'},
      {...common,id:2,source:'vpn',application:'Probe',uid:10194,identity:'uid_cache',action:'captured',rule:{id:'vpn_allowed_apps',label:''}},
      {...common,id:1,source:'rule',name:{source:'component_domain',names:['fixture-private.example'],ambiguous:false},rule:{id:'2',label:'fixture-private-rule'}}
    ];
    window.__capture=false;window.__events=[];window.__hold=false;
    window.__observe=async({action,reveal})=>{
      if(action==='start'){window.__capture=true;window.__events=seed;}
      if(action==='stop')window.__capture=false;
      if(action==='clear')window.__events=[];
      const events=JSON.parse(JSON.stringify(window.__events));
      if(!reveal)for(const e of events){e.destination_hidden=true;e.destination=null;e.requested_destination=null;e.name=null;e.error=null;e.route=[];if(e.rule)e.rule={id:'hidden',label:''};}
      const result={capturing:window.__capture,session:1,redacted:!reveal,evicted:0,dropped:7,limit:256,events};
      if(reveal&&window.__hold){window.__hold=false;await new Promise(r=>window.__release=r);}
      return result;
    };
    Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async text=>{window.__copied=text;}}});
    window.__TAURI_INTERNALS__ = {transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke: async (command,args) => {
      if(command==='connection_observations')return window.__observe(args);
      switch(command) {
        case 'get_config': return config;
        case 'tunnel_status': return window.__transportFixture;
        case 'traffic_history': case 'get_logs': case 'scan_installed_applications': case 'session_history': return [];
        case 'redirect_status': return {running:false,starting:false,platform:'macos',requires_administrator:false,supports_system_ssh:true,supports_domains:false,component_available:false,last_error:''};
        case 'update_status': return {running:false,ready:false,error:''};
        case 'application_icons': return {};
        default: return null;
      }
    }};
  });
  await page.setViewportSize({width:1180,height:1100});
  await page.goto(new URL(page.url()).origin + '/');await page.locator('.overviewDetails > summary').click();
  const detail=page.locator('details.connectionObservations');
  await detail.locator(':scope > summary').click();
  await detail.getByText('Сбор выключен',{exact:false}).first().waitFor();
  await detail.getByRole('button',{name:'Начать сбор',exact:true}).click();
  await detail.locator('li.observationRow').last().waitFor();
  if(await detail.locator('li.observationRow').count()!==4)throw new Error('Distinct evidence was merged');
  await detail.getByText('Example Helper (Renderer)',{exact:true}).waitFor();
  for(const row of await detail.locator('li.observationRow details summary').all())await row.click();
  let content=await detail.innerText();
  for(const secret of ['203.0.113.42','fixture-private'])if(content.includes(secret))throw new Error('Unrevealed private data in DOM');
  await detail.getByRole('button',{name:'Копировать показанные'}).click();
  if((await page.evaluate(()=>window.__copied)).includes('203.0.113.42'))throw new Error('Private clipboard');
  const second=detail.locator('li.observationRow').nth(1);
  await second.getByText('Приложение неизвестно',{exact:true}).first().waitFor();
  await second.getByText('В туннель · Основной SSH · вход SOCKS: 1081',{exact:true}).waitFor();
  await detail.locator('.observationList').evaluate(e=>e.scrollTop=0);
  await detail.screenshot({path:'output/playwright/connection-observations-light.png'});
  const reveal=detail.getByRole('checkbox',{name:'Показать назначения и ошибки'});
  await reveal.check();
  await detail.locator('li.observationRow').last().waitFor();
  for(const row of await detail.locator('li.observationRow details summary').all())await row.click();
  await detail.getByText('fixture-private-error',{exact:true}).waitFor();
  await detail.getByText('2 fixture-private-rule',{exact:false}).waitFor();
  const search=detail.getByRole('textbox',{name:'Поиск наблюдений'});
  await search.fill('Renderer');
  await detail.getByRole('button',{name:'Копировать показанные'}).click();
  const shown=JSON.parse(await page.evaluate(()=>window.__copied));
  if(shown.events.length!==1||shown.events[0].process!=='Example Helper (Renderer)')throw new Error('Search/copy mismatch');
  await search.fill('');
  // Hold a revealed response across a privacy toggle: it must never restore old fields.
  await page.evaluate(()=>{window.__hold=true;});
  await page.waitForFunction(()=>typeof window.__release==='function');
  await reveal.uncheck();
  await detail.getByText('Назначение скрыто',{exact:false}).first().waitFor();
  await page.evaluate(()=>window.__release());
  await detail.getByRole('button',{name:'Копировать показанные'}).click();
  if((await detail.innerText()).includes('fixture-private')||(await page.evaluate(()=>window.__copied)).includes('203.0.113.42'))throw new Error('Late revealed response escaped redaction');
  await detail.getByRole('button',{name:'Остановить сбор',exact:true}).click();
  await detail.getByRole('button',{name:'Начать сбор',exact:true}).waitFor();
  if(await detail.locator('li.observationRow').count()!==4)throw new Error('Stop erased history');
  await detail.getByRole('button',{name:'Очистить наблюдения'}).click();
  await detail.locator('li.observationRow').first().waitFor({state:'detached'});
  await page.evaluate(()=>localStorage.setItem('secret-tunnel.appearance','dark'));
  await page.reload();await page.locator('.overviewDetails > summary').click();
  await detail.locator(':scope > summary').click();
  await detail.getByRole('button',{name:'Начать сбор',exact:true}).click();
  await detail.locator('li.observationRow').last().waitFor();
  await detail.screenshot({path:'output/playwright/connection-observations-dark.png'});
  await page.evaluate(()=>localStorage.setItem('secret-tunnel.language','en'));
  await page.reload();await page.locator('.overviewDetails > summary').click();
  await detail.locator(':scope > summary').click();
  await detail.getByRole('button',{name:'Start capture',exact:true}).click();
  await detail.locator('li.observationRow').last().waitFor();
  await detail.screenshot({path:'output/playwright/connection-observations-en.png'});
  if(errors.length)throw new Error(errors.join('\n'));
  return 'PASS: four independent evidence sources, actual channel vs SOCKS entry, unknown identities, hidden API/clipboard, search, late response redaction, start/stop/clear, light/dark/English. Native IPC mocked.';
}
