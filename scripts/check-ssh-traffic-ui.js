// UI-only fixtures via playwright-cli run-code --filename; no native interception.
async page => {
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.addInitScript(() => {
    if (!localStorage.getItem('secret-tunnel.language')) localStorage.setItem('secret-tunnel.language', 'ru');
    if (!localStorage.getItem('secret-tunnel.appearance')) localStorage.setItem('secret-tunnel.appearance', 'light');
    const now = Math.floor(Date.now()/1000);
    const mib = 1024*1024;
    const installed = ['Discord', 'Dorion', 'Dead by Daylight'].map((name,i) => {
      const executable = (i === 2 ? 'DeadByDaylight-Win64-Shipping' : name) + '.exe';
      return {id:executable, name, executable, source:'installed', patterns:[executable]};
    });
    const channels = [
      {app:null,rx:52*mib,tx:6*mib,rx_bps:250000,tx_bps:16000},
      {app:installed[2].id,rx:8*mib,tx:5*mib,rx_bps:11000,tx_bps:7000},
      {app:installed[0].id,rx:3*mib,tx:2*mib,rx_bps:8000,tx_bps:6000},
      {app:installed[1].id,rx:0,tx:0,rx_bps:0,tx_bps:0}
    ];
    const session = {id:'live',started_at:now-1270,ended_at:now,server:'Frankfurt',route:[],country:'DE',
      active:true,rx:63*mib,tx:13*mib,channels,apps:[
        {name:'Firefox',rx:51*mib,tx:6*mib,flows:42},
        {name:installed[2].id,rx:8*mib,tx:5*mib,flows:18},
        {name:'Discord.exe',rx:4*mib,tx:2*mib,flows:10}
      ]};
    const old = {...session,id:'old',started_at:now-87000,ended_at:now-86000,active:false,
      rx:2*mib,tx:mib,apps:[{name:'Dorion.exe',rx:2*mib,tx:mib,flows:3}],
      channels:[{app:null,rx:0,tx:0},{app:'Dorion.exe',rx:2*mib,tx:mib}]};
    const legacy = {...old,id:'legacy',started_at:now-172800,ended_at:now-170000,channels:undefined,
      apps:[{name:'Без перехвата (SOCKS)',rx:2*mib,tx:mib,flows:1}]};
    const config = {selected_server_id:'edited',selected_proxy_id:'local',servers:[{id:'edited',name:'Frankfurt',host:'203.0.113.10',port:22,user:'demo',key_path:'~/.ssh/demo',jump_server_id:null,strict_host_key_checking:'yes',connect_timeout:8,server_alive_interval:15,server_alive_count_max:3}],proxies:[{id:'local',name:'Local',host:'127.0.0.1',port:1080}],settings:{redirect_cli_path:'',redirect_processes:installed.map(a=>a.id),domain_rules:[],ipinfo_token:'',ssh_engine:'embedded',hide_sensitive:true,verify_proxy_on_start:false,auto_reconnect:false,reconnect_delay_seconds:3,start_tunnel_on_launch:false,clear_logs_on_start:false,check_updates:false}};
    window.__traffic = {state:'running',app_version:'0.4.38',started_at:session.started_at,ssh_engine:'embedded',
      server_name:session.server,server_id:'edited',ssh_route:[session.server],proxy_host:'127.0.0.1',proxy_port:1080,
      ip:'',country_code:'DE',rx_total:session.rx,tx_total:session.tx,checks:{running:false,report:null},
      priority_udp_ssh:{separate:true,requested:3,connected:3,error:null,channels}};
    window.__TAURI_INTERNALS__ = {transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke: async command => {
      switch(command) {
        case 'get_config': return config;
        case 'tunnel_status': return window.__traffic;
        case 'traffic_history': case 'get_logs': return [];
        case 'scan_installed_applications': return installed;
        case 'session_history': return [session,old,legacy];
        case 'redirect_status': return {running:true,starting:false,platform:'windows',requires_administrator:false,supports_domains:false,component_available:false,last_error:''};
        case 'update_status': return {running:false,ready:false,error:''};
        case 'application_icons': return {};
        default: return null;
      }
    }};
  });
  const openStats = async () => {
    await page.goto(new URL(page.url()).origin + '/');
    await page.getByRole('button',{name:'Диагностика',exact:true}).click();
    await page.getByRole('button',{name:'Статистика',exact:true}).click();
    await page.locator('.sshChannels').waitFor();
  };
  await page.setViewportSize({width:1280,height:800});
  await openStats();
  const live = page.locator('.sshChannels');
  const row = name => live.locator('tbody tr').filter({hasText:name});
  await row('Dead by Daylight').waitFor();
  await row('Discord').getByText('64 Кбит/с',{exact:true}).waitFor();
  await row('Dorion').getByText('0 бит/с').first().waitFor();
  await page.locator('.statsTotals').getByText('67.0 МБ',{exact:true}).waitFor();
  await page.locator('.statsColumns tr').filter({hasText:'Discord'}).getByText('4.0 МБ').waitFor();
  await row('Discord').getByText('3.0 МБ').waitFor();
  await page.getByText('Без привязки к приложению',{exact:true}).waitFor();
  if (await page.locator('.sessionChannels').count() !== 1) throw Error('Unexpected legacy channel details');
  await page.screenshot({path:'output/playwright/stats.png'});
  await page.locator('.sessionChannels summary').click();
  await page.locator('.sessionChannels').getByText('↓ 2.0 МБ').waitFor();
  await page.evaluate(() => Object.assign(window.__traffic.priority_udp_ssh.channels[3],{rx_bps:5000,tx_bps:2500,rx:8192,tx:4096}));
  await row('Dorion').getByText('40 Кбит/с').waitFor();
  await row('Dorion').getByText('4 КБ',{exact:true}).waitFor();
  await page.evaluate(() => localStorage.setItem('secret-tunnel.appearance','dark'));
  await page.setViewportSize({width:819,height:720});
  await openStats();
  if (await live.evaluate(el=>el.scrollWidth>el.clientWidth+1 || document.documentElement.scrollWidth>innerWidth+1)) throw Error('Channels overflow');
  await page.evaluate(() => {window.__traffic.state='stopped';});
  await live.waitFor({state:'detached'});
  await page.evaluate(() => localStorage.setItem('secret-tunnel.language','en'));
  await page.reload();
  await page.getByRole('button',{name:'Diagnostics',exact:true}).click();
  await page.getByRole('button',{name:'Statistics',exact:true}).click();
  await live.getByText('SSH channels',{exact:true}).waitFor();
  await page.getByText('Traffic by SSH channel',{exact:true}).waitFor();
  if (errors.length) throw Error(errors.join('; '));
  return 'PASS: app and SSH totals, live rates, idle, history, small viewport, disconnect';
}
