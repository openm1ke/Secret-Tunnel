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
    window.__TAURI_INTERNALS__ = {transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke: async command => {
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
  await page.setViewportSize({width:1180,height:1000});
  await page.goto(new URL(page.url()).origin + '/');await page.locator('.overviewDetails > summary').click();
  const detail = page.locator('details.transportHealth');
  await detail.locator('summary').click();
  await detail.getByText('Маршрут сеанса: Entry → Exit',{exact:true}).waitFor();
  if ((await detail.innerText()).includes('Edited profile')) throw new Error('Configured profile replaced the running route');
  await detail.getByText('7200 с назад',{exact:true}).waitFor();
  await page.getByRole('heading',{name:'Отдельный SSH для UDP',exact:true}).waitFor();
  await detail.getByText('Нет данных в этом сеансе',{exact:true}).waitFor();
  await detail.screenshot({path:'output/playwright/transport-health-light.png'});
  await page.evaluate(() => {window.__transportFixture.transport_health.heartbeat='stale';window.__transportFixture.transport_health.rtt_ms=null;});
  await detail.getByText('Нет свежего подтверждения',{exact:true}).waitFor();
  await page.evaluate(() => {window.__transportFixture.priority_udp_health=null;window.__transportFixture.priority_udp_ssh={separate:false,error:'Fixture failure'};});
  await page.getByRole('heading',{name:'Отдельный SSH для UDP',exact:true}).waitFor({state:'detached'});
  await page.evaluate(() => {window.__transportFixture.state='stopped';});
  await detail.waitFor({state:'detached'});
  await page.evaluate(() => localStorage.setItem('secret-tunnel.appearance','dark'));
  await page.reload();await page.locator('.overviewDetails > summary').click();
  await detail.locator('summary').click();
  await detail.getByText('Показатели агента устарели',{exact:true}).first().waitFor();
  await detail.screenshot({path:'output/playwright/transport-health-dark.png'});
  await page.evaluate(() => localStorage.setItem('secret-tunnel.language','en'));
  await page.reload();await page.locator('.overviewDetails > summary').click();
  await detail.locator('summary').click();
  await detail.getByText('Session route: Entry → Exit',{exact:true}).waitFor();
  await detail.getByText('No data in this session',{exact:true}).waitFor();
  await detail.screenshot({path:'output/playwright/transport-health-en.png'});
  if(errors.length) throw new Error(errors.join('\n'));
  return 'PASS: actual session route, idle payload, independent UDP channel, stale heartbeat/agent telemetry, fallback, stop, light/dark and English; native IPC mocked.';
}
