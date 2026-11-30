// Run with playwright-cli run-code --filename scripts/check-desktop-csp.js
async page => {
  await page.addInitScript(() => {
    window.__cspViolations = [];
    document.addEventListener('securitypolicyviolation', e => window.__cspViolations.push(e.effectiveDirective));
    const config = {selected_server_id:'demo',selected_proxy_id:'local',servers:[{id:'demo',name:'Demo',host:'203.0.113.10',port:22,user:'demo',key_path:'~/.ssh/demo',jump_server_id:null,strict_host_key_checking:'yes',connect_timeout:8,server_alive_interval:15,server_alive_count_max:3}],proxies:[{id:'local',name:'Local',host:'127.0.0.1',port:1080}],settings:{redirect_cli_path:'',redirect_processes:[],domain_rules:[],ipinfo_token:'',ssh_engine:'embedded',hide_sensitive:true,verify_proxy_on_start:true,auto_reconnect:false,reconnect_delay_seconds:3,start_tunnel_on_launch:false,clear_logs_on_start:false,check_updates:false}};
    window.__TAURI_INTERNALS__ = {transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke: async command => {
      switch(command) {
        case 'get_config': return config;
        case 'tunnel_status': return {state:'stopped',app_version:'0.3.40',ssh_engine:'embedded',server_name:'Demo',ssh_route:[],proxy_host:'127.0.0.1',proxy_port:1080,ip:'',country_code:'',rx_total:0,tx_total:0,checks:{running:false,report:null}};
        case 'traffic_history': case 'get_logs': case 'scan_installed_applications': return [];
        case 'redirect_status': return {running:false,starting:false,platform:'macos',requires_administrator:false,supports_system_ssh:true,supports_domains:false,component_available:false,last_error:''};
        case 'update_status': return {running:false,ready:false,error:''};
        case 'application_icons': return {};
        default: return null;
      }
    }};
  });
  await page.route('https://raw.githubusercontent.com/**', route => route.fulfill({status:200,headers:{'access-control-allow-origin':'*'},body:'# Local help fixture\nNo remote scripts.'}));
  await page.goto('http://127.0.0.1:18443/');
  await page.getByRole('button',{name:/^Серверы/}).click();
  await page.getByRole('button',{name:'Сохранить',exact:true}).waitFor();
  await page.getByRole('button',{name:'О программе',exact:true}).click();
  await page.getByRole('button',{name:'Проверить',exact:true}).waitFor();
  const result = await page.evaluate(async () => {
    const before = window.__cspViolations.length;
    const inline = document.createElement('script'); inline.textContent='window.__unsafeScriptRan=true';document.body.append(inline);
    const style = document.createElement('div');style.setAttribute('style','width:37px');document.body.append(style);
    const blocked = await fetch('https://blocked.invalid/probe').then(()=>false,()=>true);
    const otherPathBlocked = await fetch('https://raw.githubusercontent.com/other/repo/main/probe').then(()=>false,()=>true);
    const helpAllowed = await fetch('https://raw.githubusercontent.com/openm1ke/Secret-Tunnel/main/docs/help/knowledge.md').then(r=>r.ok,()=>false);
    const frame=document.createElement('iframe');frame.src='data:text/html,test';document.body.append(frame);
    const image=document.createElement('img');image.src='data:image/svg+xml,%3Csvg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/%3E';document.body.append(image);
    await new Promise(resolve=>setTimeout(resolve,150));
    const flags=await document.fonts.load('16px "Twemoji Country Flags"','🇫🇷');
    const result={inlineBlocked:window.__unsafeScriptRan!==true,networkBlocked:blocked,otherPathBlocked,helpAllowed,inlineStylesWork:getComputedStyle(style).width==='37px',imageWorks:image.naturalWidth===1,flagsWork:flags.length>0,violations:window.__cspViolations.slice(before)};
    [inline,style,frame,image].forEach(e=>e.remove());return result;
  });
  if (!result.inlineBlocked || !result.networkBlocked || !result.otherPathBlocked || !result.helpAllowed || !result.inlineStylesWork || !result.imageWorks || !result.flagsWork || !result.violations.some(v=>v.startsWith('frame-src'))) throw new Error(JSON.stringify(result));
  console.log('PASS production CSP: '+JSON.stringify(result));
  return result;
}
