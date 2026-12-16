// UI-only checks; real interception is tested by check-windows-system-dns.py.
async page => {
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.addInitScript(() => {
    localStorage.setItem('secret-tunnel.language', localStorage.getItem('secret-tunnel.language') || 'ru');
    const config = {
      selected_server_id: 'exit', selected_proxy_id: 'local',
      servers: [{id:'exit',name:'Test exit',host:'203.0.113.10',port:22,user:'demo',key_path:'demo',strict_host_key_checking:'yes',connect_timeout:8,server_alive_interval:15,server_alive_count_max:3}],
      proxies: [{id:'local',name:'Local',host:'127.0.0.1',port:1080}],
      settings: {redirect_cli_path:'',redirect_processes:[],domain_rules:[],ipinfo_token:'',ssh_engine:'embedded',hide_sensitive:true,verify_proxy_on_start:false,auto_reconnect:true,reconnect_delay_seconds:3,start_tunnel_on_launch:false,clear_logs_on_start:false,check_updates:false},
    };
    window.__dnsFixture = {
      config, calls: [],
      status: {state:'running',app_version:'0.3.44',ssh_engine:'embedded',server_name:'Test exit',ssh_route:['Test exit'],proxy_host:'127.0.0.1',proxy_port:1080,ip:'',country_code:'',rx_total:0,tx_total:0,checks:{running:false,report:null}},
      redirect: {running:false,starting:false,platform:'windows',requires_administrator:true,administrator:true,supports_system_ssh:true,supports_domains:true,component_available:true,last_error:'',system_dns_protected:false,system_dns_blocking:false},
    };
    window.__TAURI_INTERNALS__ = {
      transformCallback:()=>0,unregisterCallback:()=>{},
      metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},
      invoke: async (command,args) => {
        const fixture = window.__dnsFixture;
        fixture.calls.push(command);
        switch (command) {
          case 'get_config': return fixture.config;
          case 'tunnel_status': return fixture.status;
          case 'redirect_status': return fixture.redirect;
          case 'save_application_settings': fixture.config.settings={...fixture.config.settings,...args.patch}; return fixture.config;
          case 'save_settings':
            fixture.config.settings = args.settings;
            if(fixture.failDnsApply) throw Error('Fixture DNS apply failed; protection retained');
            if(fixture.redirect.running || fixture.redirect.system_dns_protected) {
              fixture.redirect.system_dns_protected = Boolean(args.settings.windows_system_dns);
              fixture.redirect.system_dns_blocking = fixture.redirect.system_dns_protected && !fixture.redirect.running;
            }
            return fixture.config;
          case 'start_redirect': case 'restart_redirect':
            Object.assign(fixture.redirect,{running:true,system_dns_protected:Boolean(fixture.config.settings.windows_system_dns),system_dns_blocking:false}); return 'Started';
          case 'stop_redirect':
            Object.assign(fixture.redirect,{running:false,starting:false,application_guard:null,system_dns_protected:false,system_dns_blocking:false}); return 'Stopped';
          case 'stop_tunnel':
            fixture.status.state='stopped';
            fixture.redirect.system_dns_blocking=fixture.redirect.system_dns_protected;return 'Disconnected';
          case 'start_tunnel':
            fixture.status.state='running';fixture.redirect.system_dns_blocking=false;return 'Connected';
          case 'scan_installed_applications': return fixture.apps ?? [];
          case 'traffic_history': case 'get_logs': case 'session_history': return [];
          case 'update_status': return {running:false,ready:false,error:''};
          case 'application_icons': return {};
          default: return null;
        }
      },
    };
  });
  await page.setViewportSize({width:1280,height:1100});
  await page.goto(new URL(page.url()).origin + '/');await page.locator('.overviewDetails > summary').click();
  await page.getByRole('button',{name:'Настройки',exact:true}).click();
  const setting = page.getByRole('checkbox',{name:'Системный DNS Windows через SSH',exact:true});
  if (await setting.isChecked()) throw Error('Legacy config silently enabled system DNS');
  await setting.check();
  await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();
  await page.waitForFunction(()=>window.__dnsFixture.config.settings.windows_system_dns === true);
  await page.getByRole('button',{name:'Приложения',exact:true}).click();
  const start = page.getByRole('button',{name:'Включить перехват',exact:true});
  if (!await start.isEnabled()) throw Error('DNS-only interception requires an application');
  await start.click();
  await page.locator('.appsFooter > .advanced > summary').click();
  await page.getByRole('button',{name:'Применить выбор',exact:true}).waitFor();
  await page.evaluate(()=>window.__dnsFixture.calls=[]);
  await page.getByRole('button',{name:'Применить выбор',exact:true}).click();
  await page.waitForFunction(()=>window.__dnsFixture.calls.includes('restart_redirect'));
  if (await page.evaluate(()=>window.__dnsFixture.calls.includes('stop_redirect'))) throw Error('Apply releases DNS guard');
  await page.getByRole('button',{name:'Обзор',exact:true}).click();await page.locator('.overviewDetails > summary').click();
  await page.evaluate(()=>window.__dnsFixture.calls=[]);
  await page.getByRole('button',{name:'Отключить',exact:true}).click();
  await page.getByText('Защита DNS включена: прямые запросы заблокированы, ожидаем SSH и перехват.',{exact:true}).first().waitFor();
  await page.getByRole('button',{name:'Выключить перехват',exact:true}).waitFor();
  if (await page.evaluate(()=>window.__dnsFixture.calls.includes('stop_redirect'))) throw Error('Disconnect releases interception');
  if (!await page.evaluate(()=>window.__dnsFixture.redirect.running)) throw Error('Disconnect stopped the retained redirector');
  await page.getByRole('button',{name:'Подключить',exact:true}).click();
  await page.getByText('Защита DNS включена: обычный DNS направляется через SSH.',{exact:true}).first().waitFor();
  await page.getByRole('button',{name:'Настройки',exact:true}).click();
  await setting.uncheck();
  await page.getByText('Защита DNS включена: обычный DNS направляется через SSH.',{exact:true}).first().waitFor();
  await page.getByText('Защита пока включена. Нажмите «Сохранить настройки», чтобы выключить её.',{exact:true}).waitFor();
  await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();
  await page.getByText('Защита системного DNS Windows выключена.',{exact:true}).first().waitFor();
  await setting.check();
  await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();
  await page.getByText('Защита DNS включена: обычный DNS направляется через SSH.',{exact:true}).first().waitFor();
  await page.evaluate(()=>window.__dnsFixture.failDnsApply=true);
  await setting.uncheck();
  await page.getByRole('button',{name:'Сохранить настройки',exact:true}).click();
  await page.getByText('Fixture DNS apply failed; protection retained',{exact:false}).waitFor();
  await page.getByText('Защита DNS включена: обычный DNS направляется через SSH.',{exact:true}).first().waitFor();
  await page.evaluate(()=>window.__dnsFixture.failDnsApply=false);
  // A draft is not the state of the running guard, including a failed redirector.
  await page.evaluate(()=>{window.__dnsFixture.status.state='stopped';Object.assign(window.__dnsFixture.redirect,{running:true,system_dns_blocking:true});});
  await page.getByText('Защита DNS включена: прямые запросы заблокированы, ожидаем SSH и перехват.',{exact:true}).first().waitFor();
  await page.getByRole('group',{name:'Подключение',exact:true}).screenshot({path:'output/playwright/windows-dns-settings-ru-light.png'});
  await page.getByRole('button',{name:'Обзор',exact:true}).click();await page.locator('.overviewDetails > summary').click();
  await page.getByRole('button',{name:'Выключить перехват',exact:true}).click();
  await page.getByText('Защита системного DNS Windows выключена.',{exact:true}).first().waitFor();
  await page.evaluate(()=>Object.assign(window.__dnsFixture.redirect,{running:false,system_dns_protected:true,system_dns_blocking:true}));
  await page.getByRole('button',{name:'Выключить защиту DNS',exact:true}).click();
  await page.getByText('Защита системного DNS Windows выключена.',{exact:true}).first().waitFor();
  await page.getByRole('button',{name:'Приложения',exact:true}).click();
  await page.getByRole('checkbox',{name:'Блокировать выбранные приложения при сбое туннеля',exact:true}).check();
  await page.getByText('Дополнительно: правила вручную и компонент перехвата',{exact:true}).click();
  const manualRules = page.getByRole('textbox',{name:'Имена exe или полные пути через запятую',exact:true});
  const component = page.getByPlaceholder('Путь к ProxyBridge_CLI.exe',{exact:true});
  const save = page.getByRole('button',{name:'Сохранить выбор',exact:true});
  for (const width of [960, 1280]) {
    await page.setViewportSize({width,height:900});
    const footer = await page.locator('.appsFooter').boundingBox();
    const rules = await manualRules.boundingBox();
    const path = await component.boundingBox();
    const button = await save.boundingBox();
    if (!footer || !rules || !path || !button || rules.width < footer.width * 0.9 ||
        path.width < footer.width * 0.8 || button.y <= path.y + path.height) {
      throw Error(`Advanced rules and component path must use full rows at ${width}px`);
    }
  }
  await manualRules.fill('demo.exe');
  await save.click();
  await page.waitForFunction(()=>window.__dnsFixture.config.settings.windows_app_guard===true && window.__dnsFixture.config.settings.windows_system_dns===true && window.__dnsFixture.config.settings.ssh_engine==='embedded');
  await page.evaluate(()=>{window.__dnsFixture.status.state='stopped';Object.assign(window.__dnsFixture.redirect,{running:false,starting:true,system_dns_protected:true,application_guard:{active:true,ready:false,error:''}});});
  await page.getByText('Служба удерживает трафик и восстанавливает перехватчик',{exact:true}).waitFor();
  await page.getByRole('button',{name:'Остановить защиту приложений',exact:true}).click();
  await page.waitForFunction(()=>window.__dnsFixture.redirect.application_guard===null && !window.__dnsFixture.redirect.system_dns_protected);
  await page.reload();await page.locator('.overviewDetails > summary').click();
  await page.getByRole('button',{name:'Приложения',exact:true}).click();
  const mode = page.getByLabel('Режим перехвата',{exact:true});
  await mode.selectOption('all_apps');
  await start.click();
  await page.waitForFunction(()=>window.__dnsFixture.config.settings.windows_route_mode==='all_apps' &&
    window.__dnsFixture.config.settings.redirect_processes.length===0 &&
    window.__dnsFixture.config.settings.windows_system_dns && window.__dnsFixture.redirect.running);
  await page.locator('.appsControl').getByText('Перехват всех приложений включён',{exact:true}).waitFor();
  if (!await mode.isDisabled()) throw Error('Routing mode must remain fixed while interception is active');
  await page.getByRole('button',{name:'Выключить',exact:true}).click();
  await mode.selectOption('tun');
  if (await start.isEnabled()) throw Error('TUN enabled without Wintun');
  await page.evaluate(()=>window.__dnsFixture.redirect.tun_available=true);
  await start.click();
  await page.waitForFunction(()=>window.__dnsFixture.config.settings.windows_route_mode==='tun' &&
    !window.__dnsFixture.config.settings.windows_system_dns && window.__dnsFixture.redirect.running);
  await page.locator('.appsControl').getByText('TUN включён',{exact:true}).waitFor();
  await page.getByRole('button',{name:'Выключить',exact:true}).click();
  await mode.selectOption('selected');
  await page.evaluate(()=>{
    const example = (id,name) => {
      const path = `C:\\Programs\\${id}.exe`;
      return {id,name,executable:path,patterns:[path],source:'installed'};
    };
    window.__dnsFixture.apps = [example('Browser','Браузер'),example('Messenger','Мессенджер'),example('Player','Проигрыватель')];
  });
  await page.setViewportSize({width:1250,height:940});
  await page.getByRole('button',{name:'Обновить',exact:true}).click();
  await page.getByRole('checkbox',{name:'Направлять Браузер через туннель',exact:true}).check();
  await page.getByRole('checkbox',{name:'Направлять Мессенджер через туннель',exact:true}).check();
  await page.getByText('Дополнительно: правила вручную и компонент перехвата',{exact:true}).click();
  const dismiss = page.getByRole('button',{name:'Скрыть сообщение',exact:true});
  if (await dismiss.isVisible()) await dismiss.click();
  const log = page.locator('.logTitle');
  if (await log.count() && await log.getAttribute('aria-expanded') === 'true') await log.click();
  await page.mouse.move(5,5);
  await page.locator('.appsPanel').screenshot({path:'output/playwright/windows-apps-routing.png'});
  await page.evaluate(()=>{localStorage.setItem('secret-tunnel.language','en');localStorage.setItem('secret-tunnel.appearance','dark');});
  await page.reload();await page.locator('.overviewDetails > summary').click();
  await page.getByRole('button',{name:'Settings',exact:true}).click();
  await page.getByRole('checkbox',{name:'Windows system DNS through SSH',exact:true}).waitFor();
  await page.getByRole('group',{name:'Connection',exact:true}).screenshot({path:'output/playwright/windows-dns-settings-en-dark.png'});
  await page.evaluate(()=>window.__dnsFixture.redirect.platform='macos');
  await page.getByRole('checkbox',{name:'Windows system DNS through SSH',exact:true}).waitFor({state:'detached'});
  if (errors.length) throw Error(errors.join('\n'));
  return 'PASS: legacy DNS, disconnect/recovery and Guard, all-app start with an empty app list, separate TUN availability and status, RU/EN and themes. IPC mocked.';
}
