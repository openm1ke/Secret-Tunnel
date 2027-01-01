// UI-only state matrix. Native IPC is mocked; real handshake evidence lives in Rust tests.
async page => {
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  page.setDefaultTimeout(10000);
  await page.evaluate(() => { localStorage.setItem('secret-tunnel.language','ru'); localStorage.setItem('secret-tunnel.appearance','light'); });
  await page.addInitScript(() => {
    localStorage.setItem('secret-tunnel.language',localStorage.getItem('secret-tunnel.language') || 'ru');
    localStorage.setItem('secret-tunnel.appearance',localStorage.getItem('secret-tunnel.appearance') || 'light');
    const config={selected_server_id:'edited',selected_proxy_id:'local',servers:[{id:'edited',name:'Edited profile',host:'203.0.113.10',port:22,user:'demo',key_path:'demo',jump_server_id:null,strict_host_key_checking:'yes'}],proxies:[{id:'local',name:'Local',host:'127.0.0.1',port:1080}],settings:{dns:{resolver:'8.8.8.8'},redirect_cli_path:'',redirect_processes:[],domain_rules:[],ipinfo_token:'',ssh_engine:'embedded',hide_sensitive:true,verify_proxy_on_start:false,auto_reconnect:false,reconnect_delay_seconds:3,start_tunnel_on_launch:false,clear_logs_on_start:false,check_updates:false}};
    const algorithms={kex:'curve25519-sha256',cipher:'chacha20-poly1305@openssh.com',host_key:'ssh-ed25519',strict_kex:true};
    window.__privacy={state:'running',started_at:Math.floor(Date.now()/1000)-30,ssh_engine:'embedded',server_name:'Live exit',ssh_route:['Wrong saved route'],app_version:'0.3.45',ip:'',country_code:'',rx_total:0,tx_total:0,
      dns:{resolver:'9.9.9.9',domains:'selected'},checks:{running:false,report:{checked_at:Date.now()/1000,tcp:{status:'passed',ms:21},udp:{status:'failed',detail:'fixture UDP timeout'},dns:{status:'passed',ms:32},ipv6:{status:'unsupported'}}},
      ssh_security:{bootstrap_dns:true,hops:[{name:'Entry',trust:'pinned',algorithms},{name:'Live exit',trust:'unverified',algorithms}]},
      transport_health:{heartbeat:'confirmed',ack_age_ms:100,rtt_ms:20,pending_ms:null,timeout_ms:60000,payload_age_ms:200,active_flows:2,flow_limit:512,rejected_total:0,queues:{send_bytes:0,send_budget:8388608,receive_bytes:0,receive_budget:268435456},peer:null},priority_udp_ssh:{separate:true,error:null},priority_udp_security:{bootstrap_dns:false,hops:[{name:'Second exit',trust:'pinned',algorithms:{...algorithms,cipher:'aes128-gcm@openssh.com'}}]}};
    window.__privacyRedirect={running:true,starting:false,platform:'macos',requires_administrator:false,supports_domains:false,component_available:true,last_error:''};
    window.__privacyNoPoll=false;window.__probeCount=0;
    window.__TAURI_INTERNALS__={transformCallback:()=>0,unregisterCallback:()=>{},metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},invoke:async command=>{
      if(window.__privacyNoPoll&&command==='tunnel_status')throw new Error('fixture IPC lost');
      switch(command){
        case 'desktop_files_available':return true;
        case 'get_config':return config;
        case 'tunnel_status':return window.__privacy;
        case 'redirect_status':return window.__privacyRedirect;
        case 'traffic_history':case 'get_logs':case 'scan_installed_applications':case 'session_history':return [];
        case 'application_icons':return {};
        case 'update_status':return {error:'',ready:false,running:false};
        case 'check_connection':window.__probeCount++;window.__privacy.checks.running=true;return null;
        default:return null;
      }
    }};
  });
  await page.setViewportSize({width:1180,height:1000});
  await page.goto(new URL(page.url()).origin+'/');
  await page.getByRole('button',{name:'Диагностика',exact:true}).click();
  const panel=page.getByRole('article',{name:'Приватность',exact:true});
  await panel.getByText('Entry → Live exit',{exact:true}).waitFor();
  if((await panel.innerText()).includes('Edited profile')||(await panel.innerText()).includes('Wrong saved route'))throw new Error('Saved route presented as active');
  await panel.getByText('9.9.9.9',{exact:true}).waitFor();
  await panel.getByText('Ключ хоста не проверен',{exact:true}).waitFor();
  const udpCipher = panel.getByText('aes128-gcm@openssh.com',{exact:true});
  if (await udpCipher.isVisible()) throw new Error('Cipher details initially expanded');
  await panel.getByRole('region',{name:'Параметры отдельного SSH'}).getByText('Алгоритмы SSH',{exact:true}).click();
  await panel.getByText('aes128-gcm@openssh.com',{exact:true}).waitFor();
  await panel.getByText('fixture UDP timeout',{exact:true}).waitFor();
  await panel.getByText('Имя первого SSH-сервера разрешается на устройстве до подключения туннеля.',{exact:true}).waitFor();
  await panel.getByText('DoT шифрует запросы агента на VPS. Системный DNS macOS может идти мимо SSH, даже если приложение выбрано для перехвата.',{exact:true}).waitFor();
  const help = page.locator('.troubleshoot');
  const symptom = name => help.getByRole('button',{name,exact:true});
  const finding = name => help.getByRole('heading',{name,exact:true}).waitFor();
  await help.locator('summary').click();
  await symptom('Файлы не загружаются').click();
  await finding('Проверьте доступ к папке');
  if(await help.locator('.helpActions button').count() !== 1) throw Error('A tunnel probe cannot check file permissions');
  await symptom('Не работают звонки').click();
  await finding('Нет ответа на проверку UDP');
  if(await page.evaluate(()=>window.__probeCount))throw Error('Opening help must not send requests');
  await help.scrollIntoViewIfNeeded();
  await help.screenshot({path:'output/playwright/troubleshooter-calls.png'});
  await page.evaluate(()=>{window.__privacyRedirect.last_error='fixture failure';});
  await finding('Ошибка перехвата');
  await panel.locator('.observation').getByText('Ошибка перехвата',{exact:true}).waitFor();
  await page.evaluate(()=>{window.__privacyRedirect.last_error=''; window.__privacy.checks.report.udp.status='passed'; window.__privacy.checks.report.dns.status='failed';});
  await symptom('Приложение не открывается').click();
  await finding('Не удалось проверить адрес сайта');
  await page.evaluate(()=>{window.__privacy.checks.report.checked_at=window.__privacy.started_at;});
  await finding('Нужна свежая проверка');
  await page.evaluate(()=>{window.__privacy.state='failed';window.__privacy.diagnostics={phase:'failed',error:'host_key_rejected'};});
  await finding('Не удалось подтвердить подлинность сервера');
  await page.evaluate(()=>{window.__privacy.diagnostics.error='ssh_authentication';});
  await finding('Сервер не принял данные для входа');
  await page.evaluate(()=>{window.__privacy.state='running';});
  await finding('Нужна свежая проверка');
  await symptom('Запустить проверку').click();
  await finding('Проверяем TCP, UDP и DNS…');
  await panel.getByRole('button',{name:'Проверяем…',exact:true}).waitFor();
  if(await page.evaluate(()=>window.__probeCount)!==1)throw new Error('Duplicate or automatic probe');
  await page.evaluate(()=>{window.__privacy.checks.running=false;window.__privacy.checks.report.checked_at=Date.now()/1000-121;});
  await panel.getByText('Результат устарел',{exact:true}).first().waitFor();
  if(await panel.locator('.privacyProbes .privacyConfirmed').count())throw new Error('Expired success remains confirmed');
  await page.evaluate(()=>{window.__privacy.state='reconnecting';});
  await finding('Связь восстанавливается');
  await panel.getByText('Не подключён',{exact:true}).waitFor();
  await panel.getByText('chacha20-poly1305@openssh.com',{exact:true}).first().waitFor({state:'detached'});
  await page.evaluate(()=>{window.__privacy.state='running';window.__privacy.checks.report.checked_at=Date.now()/1000;});
  await panel.getByText('Entry → Live exit',{exact:true}).waitFor();
  await help.locator('summary').click();
  await page.getByRole('button',{name:'Журнал',exact:true}).click();
  await panel.getByRole('heading',{name:'Приватность',exact:true}).scrollIntoViewIfNeeded();
  await page.screenshot({path:'output/playwright/privacy-light.png'});
  await panel.getByRole('region',{name:'Результаты проверок',exact:true}).scrollIntoViewIfNeeded();
  await page.screenshot({path:'output/playwright/privacy-probes.png'});
  const dnsSection = panel.locator('.privacyDns');
  await page.evaluate(()=>{
    Object.assign(window.__privacyRedirect,{
      platform:'windows', application_guard:{active:true,ready:true},
      system_dns_protected:true, system_dns_blocking:false,
    });
  });
  const routedDns = dnsSection.getByText('Защита DNS включена: обычный DNS направляется через SSH.',{exact:true});
  await routedDns.waitFor();
  await page.evaluate(()=>{
    window.__privacy.state='reconnecting';
    window.__privacy.recovery={cause:'resume',stage:'waiting_ssh'};
    window.__privacyRedirect.application_guard.ready=false;
    window.__privacyRedirect.system_dns_blocking=true;
  });
  const blockedDns = dnsSection.getByText('Защита DNS включена: прямые запросы заблокированы, ожидаем SSH и перехват.',{exact:true});
  await blockedDns.waitFor();
  await panel.getByText('Служба удерживает блокировку',{exact:true}).waitFor();
  await panel.getByText('После пробуждения',{exact:true}).waitFor();
  if(await dnsSection.getByText('Обычный DNS, без DoH/DoT',{exact:true}).count())throw new Error('Offline session still presents an active DNS transport');
  await page.evaluate(()=>{
    Object.assign(window.__privacyRedirect,{
      application_guard:{active:false,ready:false,error:'fixture status query failed'},
      system_dns_protected:false, system_dns_blocking:false,
    });
  });
  await dnsSection.getByText('Состояние защиты системного DNS Windows не подтверждено.',{exact:true}).waitFor();
  await page.evaluate(()=>{
    window.__privacyRedirect.application_guard=null;
  });
  await dnsSection.getByText('Защита системного DNS Windows выключена.',{exact:true}).waitFor();
  await page.evaluate(()=>{
    window.__privacy.state='running';
    window.__privacy.recovery={cause:'route_changed',stage:'checking'};
    window.__privacyRedirect.system_dns_protected=true;
  });
  await routedDns.waitFor();
  await panel.getByText('После смены сетевого маршрута',{exact:true}).waitFor();
  await panel.getByText(/SSH доступен\. Проверяем передачу через SOCKS/).waitFor();
  await page.evaluate(()=>{window.__privacy.recovery.stage='confirmed';});
  await panel.getByText(/Проверка передачи через SOCKS прошла/).waitFor();
  await help.locator('summary').click();
  await symptom('Видео зависает').click();
  await page.evaluate(()=>{window.__privacyNoPoll=true;});
  await panel.getByText('Нет свежих данных от приложения',{exact:true}).waitFor({timeout:16000});
  await finding('Нет свежих данных');
  if(await help.getByText('Запустить проверку').count())throw Error('Stale data offered a probe');
  await help.locator('summary').click();
  if(await panel.locator('.privacyConfirmed').count())throw new Error('IPC gap retained a confirmed status');
  if(await routedDns.count())throw new Error('IPC gap retained a confirmed DNS route');
  if(await panel.getByText('После смены сетевого маршрута',{exact:true}).count())throw new Error('IPC gap retained a recovery verdict');
  await page.evaluate(()=>{window.__privacyNoPoll=false;window.__privacy.ssh_engine='embedded';window.__privacy.ssh_security=null;window.__privacy.priority_udp_ssh=null;window.__privacy.priority_udp_security=null;});
  await panel.getByText('Нет наблюдаемых параметров SSH',{exact:true}).waitFor();
  await page.evaluate(()=>localStorage.setItem('secret-tunnel.appearance','dark'));
  await page.reload();await page.getByRole('button',{name:'Диагностика',exact:true}).click();
  await page.setViewportSize({width:860,height:900});
  await panel.getByText('Entry → Live exit',{exact:true}).waitFor();
  if(await panel.evaluate(el=>el.scrollWidth>el.clientWidth+1))throw new Error('Privacy panel overflows narrow desktop');
  await panel.getByRole('heading',{name:'Приватность',exact:true}).scrollIntoViewIfNeeded();
  await page.screenshot({path:'output/playwright/privacy-dark-narrow.png'});
  await page.evaluate(()=>localStorage.setItem('secret-tunnel.language','en'));
  await page.reload();await page.getByRole('button',{name:'Diagnostics',exact:true}).click();
  await page.getByRole('heading',{name:'Privacy',exact:true}).waitFor();
  await page.getByText('Host key not verified',{exact:true}).waitFor();
  await page.getByRole('heading',{name:'Privacy',exact:true}).scrollIntoViewIfNeeded();
  await page.screenshot({path:'output/playwright/privacy-en.png'});
  await help.locator('summary').click();
  await symptom('Can’t connect to the server').click();
  await symptom('Open servers').click();
  await page.locator('.profileTools').waitFor();
  if(errors.length)throw new Error(errors.join('\n'));
  return 'PASS: observed route/DNS/KEX, unverified host, second SSH, stale probes and IPC, reconnect, Windows DNS routed/blocked/unconfirmed/off, macOS DNS boundary, missing SSH telemetry, manual probes, themes, English and narrow desktop; IPC mocked.';
}
