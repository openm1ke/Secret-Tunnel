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
    config.servers[0].name='Основной сервер';config.servers.push({...config.servers[0],id:'backup',name:'Резервный сервер',host:'198.51.100.10'});
    config.settings.backup_server_id='backup';
    window.__transportFixture.dns={resolver:'9.9.9.9',domains:'selected'};
    window.__dnsPlatform = 'macos';
    window.__dnsChecks = [];
    window.__redirectStarts = 0;
    Object.assign(window.__transportFixture,{server_id:'backup',server_name:'Резервный сервер',ssh_route:['Резервный сервер'],failover:{enabled:true,backup:true,switches:1,retry_in_ms:0,target_name:'Резервный сервер'}});
    window.__TAURI_INTERNALS__ = {transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke: async (command,args) => {
      if(command==='save_settings'){config.settings=args.settings;window.__savedSettings=args.settings;return config;}
      switch(command) {
        case 'check_dns_support':
          window.__dnsChecks.push(args.dns);
          if (window.__dnsCheckError) throw new Error(window.__dnsCheckError);
          return null;
        case 'start_redirect': window.__redirectStarts++; return null;
        case 'get_config': return config;
        case 'tunnel_status': return window.__transportFixture;
        case 'traffic_history': case 'get_logs': case 'scan_installed_applications': case 'session_history': return [];
        case 'redirect_status': return {running:false,starting:false,platform:window.__dnsPlatform,requires_administrator:false,supports_system_ssh:true,supports_domains:false,component_available:false,last_error:''};
        case 'update_status': return {running:false,ready:false,error:''};
        case 'application_icons': return {};
        default: return null;
      }
    }};
  });
  await page.setViewportSize({width:1280,height:1100});
  await page.goto(new URL(page.url()).origin + '/');await page.locator('.overviewDetails > summary').click();
  await page.getByText('DNS текущего сеанса: 9.9.9.9',{exact:false}).waitFor();
  await page.getByRole('button',{name:'Настройки',exact:true}).click();
  const select=page.getByRole('combobox',{name:'DNS через туннель',exact:true});
  if(await select.inputValue()!=='1.1.1.1')throw Error('Missing backward-compatible DNS default');
  const domains=page.getByRole('combobox',{name:'DNS для доменных адресов SOCKS',exact:true});
  if(await domains.inputValue()!=='system')throw Error('Legacy domain DNS changed');
  await domains.selectOption('selected');
  await select.selectOption('8.8.8.8');
  await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();
  await page.waitForFunction(()=>window.__savedSettings?.dns?.resolver==='8.8.8.8' && window.__savedSettings?.dns?.domains==='selected');
  await select.selectOption('94.140.14.14');
  const transport=page.getByRole('combobox',{name:'DNS от VPS до резолвера',exact:true});
  if(await transport.inputValue()!=='tls' || await domains.inputValue()!=='selected' || !(await domains.isDisabled()))
    throw Error('AdGuard preset did not enable DoT and selected domain DNS');
  await page.getByText('AdGuard DNS блокирует рекламные и отслеживающие домены.',{exact:false}).waitFor();
  await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();
  await page.waitForFunction(()=>window.__savedSettings?.dns?.resolver==='94.140.14.14'
    && window.__savedSettings.dns.domains==='selected'
    && window.__savedSettings.dns.tls?.server_name==='dns.adguard-dns.com'
    && window.__savedSettings.dns.tls.port===853);
  await page.getByRole('button',{name:'Обзор',exact:true}).click();await page.locator('.overviewDetails > summary').click();
  await page.getByRole('button',{name:'Настройки',exact:true}).click();
  if(await select.inputValue()!=='94.140.14.14')throw Error('Saved AdGuard preset lost after tab navigation');
  await page.getByRole('group',{name:'Подключение',exact:true}).screenshot({path:'output/playwright/adguard-dns-ru-light.png'});
  await select.selectOption('8.8.8.8');
  await transport.selectOption('plain');
  await select.selectOption('custom');
  const custom=page.getByRole('textbox',{name:'Адрес DNS',exact:true});
  await custom.fill('dns.example.test');
  if(await page.getByRole('button',{name:'Сохранить настройки',exact:true}).isEnabled())throw Error('Hostname accepted as DNS IP');
  await custom.fill('0.0.0.0');
  if(await page.getByRole('button',{name:'Сохранить настройки',exact:true}).isEnabled())throw Error('Unspecified DNS accepted');
  await custom.fill('127.0.0.1');
  await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();
  await page.waitForFunction(()=>window.__savedSettings?.dns?.resolver==='127.0.0.1' && window.__savedSettings?.dns?.domains==='selected');
  await page.getByRole('group',{name:'Подключение',exact:true}).screenshot({path:'output/playwright/dns-settings-ru-light.png'});
  await page.getByRole('button',{name:'Обзор',exact:true}).click();await page.locator('.overviewDetails > summary').click();
  await page.getByText('DNS текущего сеанса: 9.9.9.9',{exact:false}).waitFor();
  await page.evaluate(()=>{localStorage.setItem('secret-tunnel.appearance','dark');localStorage.setItem('secret-tunnel.language','en');});
  await page.reload();await page.locator('.overviewDetails > summary').click();
  await page.getByText('Current session DNS: 9.9.9.9',{exact:false}).waitFor();
  await page.getByRole('button',{name:'Settings',exact:true}).click();
  await page.getByRole('combobox',{name:'DNS through the tunnel',exact:true}).waitFor();
  await page.getByRole('group',{name:'Connection',exact:true}).screenshot({path:'output/playwright/dns-settings-en-dark.png'});
  await page.evaluate(() => { window.__dnsPlatform = 'windows'; });
  await page.getByRole('combobox',{name:'DNS for SOCKS domain names',exact:true}).selectOption('selected');
  const support = page.getByRole('button',{name:'Check DNS support on the server',exact:true});
  await support.click();
  const supported = page.getByText('The server supports the selected DNS mode.',{exact:true});
  await supported.waitFor();
  await page.evaluate(() => { window.__dnsCheckError = 'fixture DoT unsupported'; });
  await page.getByRole('combobox',{name:'DNS from VPS to resolver',exact:true}).selectOption('tls');
  await supported.waitFor({state:'detached'});
  await support.click();
  await page.getByText(/fixture DoT unsupported/).waitFor();
  const observed = await page.evaluate(() => ({ policies: window.__dnsChecks, starts: window.__redirectStarts, saved: window.__savedSettings }));
  if(observed.policies.length!==2 || observed.policies[0].domains!=='selected' || observed.policies[0].tls
    || !observed.policies[1].tls || observed.starts || observed.saved)throw Error('DNS support check wrote settings or used a different policy');
  if(errors.length)throw Error(errors.join('\n'));
  return 'PASS: AdGuard automatic DoT/selected DNS and saved preset; default/preset/custom DNS, immutable active policy, Windows read-only selected/DoT checks, obsolete result cleared, Russian/English/light/dark. Native IPC mocked.';
}
