// UI state transitions only. Real retained rules are checked on macOS separately.
async page => {
  const errors=[];page.on('pageerror',e=>errors.push(e.message));page.setDefaultTimeout(10000);
  await page.evaluate(()=>{localStorage.setItem('secret-tunnel.language','ru');localStorage.setItem('secret-tunnel.appearance','light');});
  await page.addInitScript(()=>{
    localStorage.setItem('secret-tunnel.language',localStorage.getItem('secret-tunnel.language')||'ru');localStorage.setItem('secret-tunnel.appearance',localStorage.getItem('secret-tunnel.appearance')||'light');
    const config={selected_server_id:'demo',selected_proxy_id:'local',servers:[{id:'demo',name:'Demo',host:'203.0.113.10',port:22,user:'demo',key_path:'demo',jump_server_id:null,strict_host_key_checking:'yes'}],proxies:[{id:'local',name:'Local',host:'127.0.0.1',port:1080}],settings:{dns:{resolver:'1.1.1.1',domains:'selected'},redirect_cli_path:'',redirect_processes:['org.example.Probe'],domain_rules:[],ipinfo_token:'',ssh_engine:'embedded',hide_sensitive:true,verify_proxy_on_start:false,auto_reconnect:false,reconnect_delay_seconds:3,start_tunnel_on_launch:false,clear_logs_on_start:false,check_updates:false}};
    window.__macGuard={running:false,starting:false,platform:'macos',requires_administrator:false,supports_system_ssh:true,supports_domains:false,component_available:true,last_error:'',application_guard:null};
    window.__macGuardConfig=config;window.__macGuardStops=0;
    window.__TAURI_INTERNALS__={transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke:async(command,args)=>{
      switch(command){
        case 'get_config':return config;
        case 'save_settings':config.settings=args.settings;return config;
        case 'save_application_settings':config.settings={...config.settings,...args.patch};return config;
        case 'tunnel_status':return {state:'running',state_emoji:'',ssh_engine:'embedded',server_id:'demo',server_name:'Demo',ssh_route:['Demo'],app_version:'0.3.46',proxy_id:'local',proxy_name:'Local',proxy_host:'127.0.0.1',proxy_port:1080,pid:null,started_at:null,ip:'',country_code:'',country_name:'',country_flag:'',rx_total:0,tx_total:0,last_error:'',dns:config.settings.dns,checks:{running:false,report:null}};
        case 'redirect_status':return window.__macGuard;
        case 'start_redirect':window.__macGuard.running=true;window.__macGuard.application_guard={active:true,ready:true};return 'OK';
        case 'stop_redirect':window.__macGuardStops++;window.__macGuard.running=false;window.__macGuard.application_guard=null;return 'OK';
        case 'scan_installed_applications':return [{id:'org.example.Probe',name:'Probe',executable:'/Applications/Probe.app',patterns:['org.example.Probe'],source:'macos'}];
        case 'application_icons':return {};
        case 'traffic_history':case 'get_logs':case 'session_history':case 'redirect_leaks':case 'redirect_followed':return [];
        case 'update_status':return {error:'',ready:false,running:false};
        default:return null;
      }
    }};
  });
  await page.setViewportSize({width:1280,height:900});
  await page.goto(new URL(page.url()).origin+'/');
  await page.getByRole('button',{name:'Приложения',exact:true}).click();
  const checkbox=page.getByRole('checkbox',{name:'Сохранять защиту приложений после выхода',exact:true});
  if(await checkbox.isChecked())throw new Error('Legacy config silently enables Mac guard');
  await checkbox.check();await page.getByText('Изменения применены',{exact:true}).waitFor();
  if(!(await page.evaluate(()=>window.__macGuardConfig.settings.macos_app_guard)))throw new Error('Mac guard preference not saved');
  await page.getByRole('button',{name:'Включить перехват',exact:true}).click();
  await page.getByText('Расширение подтвердило сохранённые правила',{exact:true}).waitFor();
  if(!(await checkbox.isDisabled()))throw new Error('Active protection can be silently unchecked');
  if(await page.locator('.toast button').count())await page.locator('.toast button').click();
  await page.locator('.appsPanel').screenshot({path:'output/playwright/macos-guard-applications.png'});
  await page.getByRole('button',{name:'Остановить защиту приложений',exact:true}).click();
  if(await page.evaluate(()=>window.__macGuardStops)!==1)throw new Error('Explicit Stop not sent');
  await checkbox.uncheck();await page.waitForFunction(()=>window.__macGuardConfig.settings.macos_app_guard===false);
  if(await page.evaluate(()=>window.__macGuardConfig.settings.macos_app_guard))throw new Error('Opt-out not saved after Stop');
  await page.evaluate(()=>{localStorage.setItem('secret-tunnel.language','en');localStorage.setItem('secret-tunnel.appearance','dark');});
  await page.reload();await page.getByRole('button',{name:'Apps',exact:true}).click();
  await page.setViewportSize({width:860,height:900});
  await page.getByRole('checkbox',{name:'Keep app protection after quitting',exact:true}).waitFor();
  if(await page.locator('.appsPanel').evaluate(el=>el.scrollWidth>el.clientWidth+1))throw new Error('Mac guard panel overflows');
  await page.locator('.appsPanel').screenshot({path:'output/playwright/macos-guard-en-dark.png'});
  if(errors.length)throw Error(errors.join('\n'));
  return 'PASS: old config defaults off, opt-in save, extension readiness, disabled active toggle, explicit Stop, RU/EN and themes; native IPC mocked.';
}
