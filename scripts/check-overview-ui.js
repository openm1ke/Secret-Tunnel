// Exercise the built desktop with synthetic native replies. No SSH or interception.
async page => {
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  page.setDefaultTimeout(7500);
  await page.setViewportSize({width:1024, height:720});
  await page.clock.install();
  await page.addInitScript(() => {
    localStorage.setItem("secret-tunnel.language", "ru");
    localStorage.setItem("secret-tunnel.appearance", "light");
    const profile = (id, name, jump_server_id = null) => ({
      id, name, port:22, user:"demo", host:"203.0.113.1", key_path:"fixture", jump_server_id, strict_host_key_checking:"yes",
      host_key_sha256:null, connect_timeout:8, server_alive_interval:15, server_alive_count_max:3, compression:false,
    });
    const f = window.__overview = {
      calls:[], offline:false, rx:0, tx:0, delay:0,
      config:{
        selected_server_id:"a", selected_proxy_id:"local",
        proxies:[{id:"local", name:"Local", host:"127.0.0.1",port:1080}],
        servers:[profile("a","Берлин"), profile("b","Париж","a"),
          ...Array.from({ length: 5 }, (_, i) => profile("p" + i, "Резерв " + i))],
        settings:{redirect_processes:[], domain_rules:[], ssh_engine:"embedded", hide_sensitive:true, check_updates:false,
          auto_reconnect:true, reconnect_delay_seconds:3, redirect_cli_path:"", ipinfo_token:"", dns:{resolver:"1.1.1.1"}},
      },
      status:{state:"stopped", started_at:null, ssh_engine:"embedded", ssh_route:[], server_name:"", ip:"",
        country_code:"", last_error:"", checks:{running:false, report:null}, rx_total:0, tx_total:0},
      redirect:{running:false, starting:false, platform:"macos", component_available:true, last_error:"", supports_domains:false},
    };
    if (location.search === "?counts") {
      Object.assign(f.config.settings, {
        redirect_processes:["game.exe","chat.exe","player.exe"],
        app_udp_routes:[{patterns:["GAME.EXE"],game:true},{patterns:["chat.exe"],game:false},
          {patterns:["removed.exe"],game:true}],
      });
      f.redirect.platform = "windows";
    }
    window.__TAURI_INTERNALS__ = {
      metadata:{currentWindow:{label:"main"},currentWebview:{label:"main"}}, transformCallback:()=>0, unregisterCallback:()=>{},
      invoke: async (method, args) => {
        if (f.offline && method === "tunnel_status") throw Error("IPC unavailable");
        if (method === "transfer_preview") return {servers:[]};
        if (method === "device_access") {
          const {serverId, request} = args;
          if (serverId !== "s" && serverId !== "chain") throw Error("Unexpected server");
          (f.deviceOps ??= []).push(request);
          const device = {id:"1".repeat(32),access:{name:f.dashboard?"Телефон Анны":"Телевизор",tunnel:true,files:false},expires:null};
          if (request.op === "invite") return { device:{...device,expires:Date.now()/1000+600},link:"demo-link",code:"demo-code",qr_svg:'<svg xmlns="http://www.w3.org/2000/svg" width="320" height="320"></svg>' };
          if (f.center && serverId==="chain") {
            if(f.center==="offline")throw Error("offline");
            device.id="2".repeat(32);
          }
          if (f.dashboard) {
            if(request.op==="change") {
              if(request.revision!==f.rev || request.affected!==1) throw Error("missing revision");
              f.paused=request.paused;f.rev++;
            }
            const policy={role:"manager",issuer:"owner",created:1700000000,claimed:1700000120,paused:f.paused,revision:f.rev,hardware:"Android 14 realme RMX3630 · RAM 8 GiB · FS 112 GB"};
            return {owner:true,devices:[{...device,policy}],dashboard:{role:f.dashboard,me:"owner",events:[],states:{[device.id]:{installation:f.center==="linked"?"A".repeat(43)+"=":undefined,manageable:true,online:!f.paused,affected:1}}}};
          }
          if (f.limited && request.op === "list") return {owner:true, devices:[device], invitation_block:{hop:1,reason:f.limited}};
          if (f.pending && request.op === "list") return {owner:true, devices:[{...device,expires:Date.now()/1000+500}]};
          if (request.op === "revoke") f.revoked = true;
          return {last_started:{[device.id]:1700000000}, owner:!f.guest, devices:f.revoked && !f.guest ? [] : [device]};
        }
        if (method === "wizard_probe") return "fixture";
        if (method === "wizard_access") {
          f.config.servers = [profile("s", "Demo")];
          f.config.selected_server_id = "s";
          f.config.settings.redirect_processes = [];
          f.demo = true;
          return "s";
        }
        if (method === "save_application_settings" || method === "save_settings") {
          Object.assign(f.config.settings, args.patch ?? args.settings);
          return structuredClone(f.config);
        }
        if (method === "start_redirect") {
          if (f.status.state !== "running" || !f.config.settings.macos_app_guard ||
            !f.config.settings.redirect_processes.includes("demo.exe")) throw Error("Missing required first-run choices");
          f.redirect.running = true;
          f.redirect.application_guard = {active:true,ready:true,error:""};
          return "accepted";
        }
        if (method === "wizard_finish") return "ok";
        if (method === "scan_installed_applications" && f.demo)
          return [{id:"demo", name:"Demo", executable:"demo.exe", patterns:["demo.exe"], source:"manual"}];
        if (method === "get_config") return structuredClone(f.config);
        if (method === "select_server") {
          f.config.selected_server_id=args.id;
          return structuredClone(f.config);
        }
        if (["start_tunnel","stop_tunnel","restart_tunnel"].includes(method)) {
          f.calls.push(method);
          if (f.reject) throw Error(f.reject);
          f.status.state = method === "stop_tunnel" ? "stopping" : "starting";
          return "accepted";
        }
        if (method === "tunnel_status") return structuredClone(f.status);
        if (method === "redirect_status") return structuredClone(f.redirect);
        if (method === "traffic_history") return [{ts:Math.floor(Date.now()/1000)-f.delay, rx_bps:f.rx, tx_bps:f.tx, latency_ms:20}];
        if (method === "session_history") return structuredClone(f.sessions || []);
        if (["get_logs","scan_installed_applications","speedtest_history"].includes(method)) return [];
        if (method === "application_icons") return {};
        if (method === "update_status") return {ready:false, running:false, error:""};
        if (method === "ssh_key_state") return {encrypted:false,unlocked:true};
        return null;
      },
    };
  });

  const assert = (ok, message) => { if (!ok) throw Error(message); };
  const button = name => page.getByRole("button",{name,exact:true});
  const phase = name => page.locator('.hero[data-phase="'+name+'"]').waitFor();
  const update = async (delta, ms=2600) => {
    await page.evaluate(delta=>{
      const f=window.__overview, {status, redirect, config, ...rest}=delta;
      Object.assign(f, rest);
      Object.assign(f.status, status);
      Object.assign(f.redirect, redirect);
      Object.assign(f.config, config);
    },delta);
    await page.clock.fastForward(ms);
  };
  const lanes = async (rx,tx) => {
    await page.waitForFunction(([rx,tx]) =>
      !!document.querySelector(".lane.receive")===rx && !!document.querySelector(".lane.send")===tx, [rx,tx]);
  };
  const modal = page.locator(".overviewDetails");
  await page.goto(new URL("/?counts", page.url()).href);
  await phase("stopped");
  const counts = page.locator(".overviewSummary .appCounts");
  await counts.waitFor();
  assert((await counts.locator("b").allTextContents()).join() === "3,1,1,1", "Unexpected app categories");
  for (const width of [1280,1120,860]) {
    await page.setViewportSize({width,height:720});
    assert(await counts.evaluate(el => {
      const row = el.closest(".protectionRow");
      const y = node => node.getBoundingClientRect().top + node.getBoundingClientRect().height/2;
      return [row.querySelector(".rowLink"), ...el.children].every(node => Math.abs(y(node)-y(el)) < 2);
    }), "App counts wrapped or moved below the guard");
    assert(await counts.evaluate(el=>el.closest(".overviewSummary").scrollWidth <= el.closest(".overviewSummary").clientWidth+1), "Summary overflow");
  }
  const back = page.locator(".workspaceHeaderActions").getByRole("button",{name:"Назад"});
  await page.locator(".overviewSummary .rowLink").filter({hasText:"DNS текущего сеанса"}).click();
  await page.locator(".privacyPanel").waitFor();
  await back.click();
  await counts.click();
  await page.locator(".appsPanel").waitFor();
  await back.click();
  await counts.waitFor();
  assert(!await back.count(), "Back leaked into the overview");
  await page.setViewportSize({width:1024,height:720});
  await page.goto(new URL("/", page.url()).href);
  await phase("stopped");
  const picker = page.locator(".overviewServerPicker select");
  await picker.selectOption("b");
  await page.locator(".route").getByText("Париж",{exact:true}).waitFor();
  assert((await page.locator(".route").innerText()).includes("Берлин"),"Jump missing");
  assert(await button("Перезапуск").getAttribute("title")==="Перезапуск","Restart tooltip missing");
  await picker.focus();
  await page.keyboard.press("Tab");
  assert(await button("Старт").evaluate(el=>el===document.activeElement && getComputedStyle(el).outlineStyle!=="none"),"Start keyboard focus");
  await page.keyboard.press("Enter");
  await phase("starting");
  assert(await picker.isDisabled(), "Session target is editable");
  await lanes(false,false);
  assert(await page.locator(".exitLamp").evaluate(el=>getComputedStyle(el).animationName!=="none"),"Missing wait animation");
  await update({status:{state:"reconnecting",failover:{enabled:false,retry_in_ms:6000,backup:false,switches:0,target_name:"Париж"}}});
  await phase("waiting");
  await page.getByText(/Следующая попытка через/).waitFor();
  await update({status:{failover:null, state:"reconnecting"}});
  await phase("recovering");
  await lanes(false,false);
  await update({status:{state:"running", server_name:"Франкфурт", ssh_route:["Вена","Франкфурт"], started_at:1,
    checks:{running:false,report:{checked_at:1,tcp:{status:"passed",ms:15}}}}});
  await phase("running");
  await lanes(false,false);
  assert(await picker.locator("option:checked").innerText()==="Франкфурт","Actual server replaced by selected profile");
  assert(!(await page.locator(".route").innerText()).includes("Берлин"),"Saved hop leaked into running route");
  assert(await page.locator(".overviewRates strong").first().innerText()!=="—","Idle is a valid measurement");
  assert(!(await page.locator(".overviewSummary .confirmed").count()),"SSH alone confirmed a protection");
  await page.clock.fastForward(500);
  await page.waitForFunction(()=>getComputedStyle(document.querySelector(".exitLamp")).opacity==="1");
  assert(!await page.locator(".tunnelScene").evaluate(el=>el.getAnimations({subtree:true}).some(a=>a.effect.getTiming().iterations===Infinity)), "Idle scene keeps animating");
  assert(!await modal.locator(".connectionHealth").count(),"Closed details still mounted");
  await modal.locator("summary").click();
  await modal.getByText("Результат устарел").first().waitFor();
  assert(!await modal.locator(".passed").count(),"Expired probe still marked as passed");
  await modal.locator(":scope > summary").click();
  await page.locator(".workspaceContent").evaluate(el=>el.scrollTo(0,0));
  await update({rx:30000,tx:0});
  await lanes(true,false);
  await update({rx:0,tx:5000});
  await lanes(false,true);
  await update({rx:10000});
  await lanes(true,true);
  await page.emulateMedia({reducedMotion:"reduce"});
  assert(await page.locator(".lane").evaluateAll(nodes=>nodes.every(el=>getComputedStyle(el).animationName==="none")),"Reduced motion ignored");
  await page.emulateMedia({reducedMotion:"no-preference"});
  await page.evaluate(()=>{
    Object.defineProperty(document,"hidden",{value:true,configurable:true});
    document.dispatchEvent(new Event("visibilitychange"));
  });
  assert(await page.locator(".lane").evaluateAll(nodes=>nodes.every(el=>getComputedStyle(el).animationPlayState==="paused")),"Hidden lanes keep animating");
  await page.evaluate(()=>{delete document.hidden;document.dispatchEvent(new Event("visibilitychange"));});
  await update({delay:8});
  await lanes(false,false);
  await update({delay:0,redirect:{running:true,application_guard:{active:true,ready:true,error:""}}});
  await lanes(true,true);
  await button("Остановить защиту приложений").waitFor();
  await update({redirect:{application_guard:{active:true,ready:true,error:"Guard state unknown"}}});
  await page.locator(".overviewSummary .caution").filter({hasText:"Строгая блокировка не подтверждена"}).waitFor();
  await update({offline:true},11000);
  await phase("unknown");
  await lanes(false,false);
  assert(!await page.locator(".overviewSummary .confirmed").count(), "Stale protection still confirmed");
  assert(await button("Перезапуск").isDisabled(), "Can restart with stale IPC");
  assert(await button("Стоп").isEnabled(),"Stop must remain available");
  await update({offline:false,rx:0,tx:0});
  await phase("running");
  await button("Перезапуск").click();
  await phase("starting");
  await button("Стоп").click();
  await phase("stopping");
  await update({status:{state:"stopped",started_at:null},redirect:{running:false,application_guard:null},reject:"Host key mismatch 203.0.113.61"});
  await phase("stopped");
  await button("Старт").click();
  await page.getByText(/Сверьте отпечаток/).waitFor();
  await page.locator(".connectionFeedback summary").click();
  assert(!(await page.locator(".connectionFeedback").innerText()).includes("203.0.113.61"),"Native error leaked IP");
  assert(await page.evaluate(()=>window.__overview.calls.join())==="start_tunnel,restart_tunnel,stop_tunnel,start_tunnel","Extra or missing tunnel requests");
  await update({reject:"",status:{state:"failed",last_error:"AGENT_INCOMPATIBLE"}});
  await phase("error");
  await page.getByText(/Проверьте версию агента в профиле сервера/).waitFor();
  await button("Проверить профиль").click();
  const list=page.getByRole("listbox");
  await list.getByRole("option",{selected:true}).focus();
  await page.keyboard.press("End");
  assert(await list.getByRole("option").last().evaluate(el=>el===document.activeElement),"List keyboard navigation");
  await page.keyboard.press("Enter");
  await page.getByRole("searchbox",{name:"Поиск по названию"}).fill("Отсутствует");
  await page.getByText("Нет совпадений").waitFor();
  await button("Добавить").click();
  assert(await page.locator(".serverName input").evaluate(el=>el===document.activeElement),"Missing new profile focus");
  await button("Обзор").click();
  await update({config:{servers:[], selected_server_id:""},status:{state:"stopped",last_error:""}});
  await button("Импортировать").waitFor();
  await button("Мастер настройки").waitFor();
  await update({config:{servers:[{id:"x",name:"Тест"}],selected_server_id:"x",proxies:[]}});
  await page.getByText("Для запуска добавьте локальный прокси.").waitFor();
  assert(await button("Старт").isDisabled(),"Started without local proxy");
  await update({config:{servers:[], selected_server_id:"", proxies:[{id:"local",name:"Local",host:"127.0.0.1",port:1080}]}});
  await button("Мастер настройки").click();
  await button("Да, сервер уже куплен").click();
  await button("Продолжить").click();
  await page.locator(".setupForm input").first().fill("example.test");
  await page.locator(".setupForm input[type=password]").fill("test-only");
  await button("Проверить адрес").click();
  await button("Доверять и настроить").click();
  await button("Выбрать приложения").click();
  await button("Далее к подключению").waitFor();
  await button("Как работает Demo").waitFor();
  assert(await button("Далее к подключению").isDisabled(),"Skipped empty application selection");
  await page.locator(".appsPanel input.switch").first().check();
  await page.locator('.appApplyState[data-state="saved"]').waitFor();
  await page.locator(".appGuardSettings input").check();
  await page.locator('.appApplyState[data-state="saved"]').waitFor();
  await button("Как работает Demo").click();
  const dialog = page.locator("dialog.appDetails[open]");
  assert((await dialog.innerText()).includes("Подключите туннель"),"Saved rule must not claim capture");
  await page.keyboard.press("Escape");
  await button("Далее к подключению").click();
  await button("Старт").click();
  await phase("starting");
  await update({status:{state:"running",server_name:"Demo",server_id:"s",ssh_route:["Demo"]},redirect:{running:false,starting:false,last_error:""}});
  await page.getByText("Сервер подключён. Перехват приложений выключен.",{exact:true}).waitFor();
  await page.getByRole("button",{name:/^Включить перехват/}).click();
  await page.waitForFunction(()=>window.__overview.redirect.running);
  const now = await page.evaluate(() => Math.floor(Date.now()/1000));
  const ok = {status:"passed"};
  const report = {checked_at:now+1,tcp:ok,udp:ok,dns:ok};
  const session = {server:"Demo",active:true,started_at:now-10,apps:[{name:"Demo",rx:1024,tx:64}]};
  const guide = page.locator(".setupProgress");
  await update({status:{started_at:now,checks:{running:false,report}},sessions:[session]},3600);
  await guide.getByText("TCP, UDP и DNS отвечают").waitFor();
  assert(!(await guide.innerText()).includes("Замечен трафик"),"Earlier session counted as app traffic");
  await update({sessions:[{...session,started_at:now}]},4000);
  await guide.getByText(/Замечен трафик/).waitFor();
  await update({status:{checks:{running:false,report:{...report,dns:{status:"failed"}}}}});
  await guide.getByText("Есть ошибки. Откройте диагностику.").waitFor();
  await update({status:{checks:{running:false,report:{...report,checked_at:now-180}}}});
  assert(!(await guide.innerText()).includes("DNS отвечают"),"Stale probe treated as current");
  await page.locator(".setupProgress button").first().click();
  await page.locator(".privacyPanel").waitFor();
  const help = page.locator(".troubleshoot");
  await help.locator("summary").click();
  await help.getByText("Приложение не открывается",{exact:true}).click();
  await help.getByText("Нужна свежая проверка",{exact:true}).waitFor();
  await update({status:{checks:{running:false,report:{...report,ipv6:{status:"unsupported"}}}}});
  const ipv6 = page.locator(".privacyProbes > div").filter({hasText:"IPv6"});
  await ipv6.getByText("Недоступен на этом маршруте",{exact:true}).waitFor();
  assert(!await ipv6.locator(".privacyCaution").count(), "Unsupported IPv6 reported as a route failure");
  await button("Серверы").click();
  await update({config:{servers:await page.evaluate(() => {
    const s = window.__overview.config.servers.find(s=>s.id==="s");
    return [s,{...s,id:"chain",jump_server_id:"s",name:"Exit",host:"203.0.113.2"}];
  })}});
  await button("Мои устройства").click();
  await dialog.locator("select").selectOption("chain");
  await dialog.getByText(/Для цепочки нужны/).waitFor();
  assert((await dialog.innerText()).includes("Отзыв общего ключа"),"Missing key sharing warning");
  assert(!await page.evaluate(() => window.__overview.deviceOps),"Network called before consent");
  await button("Показать устройства").click();
  await dialog.locator(".grantToggle").click();
  await dialog.getByText(/Последний запуск/).waitFor();
  await button("Добавить устройство").click();
  assert(!await button("Телевизор").count(),"The device type is not a permission");
  await dialog.getByPlaceholder("Например, ТВ в гостиной").waitFor();
  await dialog.getByRole("textbox").fill("bad/name");
  assert(await button("Создать приглашение").isDisabled(),"Invalid device name accepted");
  await dialog.getByRole("textbox").fill("Планшет");
  await dialog.screenshot({path:"output/playwright/p2-devices.png"});
  await button("Создать приглашение").click();
  await dialog.locator("img").evaluate(img => img.decode());
  await button("Отменить приглашение").click();
  await button("Назад").click();
  await dialog.locator("img").waitFor();
  await button("Показать код").click();
  assert((await dialog.innerText()).includes("demo-code") && !await dialog.locator("input").count(),"Link shown alongside code");
  await page.evaluate(() => window.__overview.pending = true);
  await button("Обновить список").click();
  await dialog.getByText(/ещё не приняло/).waitFor();
  assert(await dialog.locator("img").count() === 1 && !(await dialog.innerText()).includes("demo-code"),"Pending QR lost or secret still visible");
  await page.evaluate(() => window.__overview.pending = false);
  await button("Обновить список").click();
  await button("Отозвать доступ").click();
  await button("Назад").click();
  assert(!await page.evaluate(() => window.__overview.revoked),"Revoked without confirmation");
  await button("Отозвать доступ").click();
  await button("Подтвердить").click();
  await dialog.getByText("Доступ отозван").waitFor();
  const ops = await page.evaluate(() => window.__overview.deviceOps);
  assert(ops[1].access.tunnel && !ops[1].access.files && ops[4].id === "1".repeat(32) && ops[4].pending === false,"Incorrect grants");
  for (const [reason, message] of [["management", /Ключ только для пересылки/], ["unreachable", /Не удалось проверить сервер/]]) {
    await page.evaluate(reason => window.__overview.limited = reason, reason);
    await button("Обновить список").click();
    await dialog.getByText(message).waitFor();
    assert(!await button("Добавить устройство").count() && await button("Отозвать доступ").count() === 1, "Relay restriction must preserve revocation");
  }
  await page.evaluate(()=>Object.assign(window.__overview,{dashboard:"owner",paused:false,rev:0}));
  await button("Обновить список").click();
  await dialog.getByText(/realme/).waitFor();
  await page.evaluate(()=>window.__overview.center="linked");
  await button("Все устройства").click();
  const cards=dialog.locator(".deviceCard");
  await cards.locator("summary").getByText(/Доступов · 2/).waitFor();
  assert(await cards.count()===1,"One installation should share a card");
  await cards.locator("summary").click();
  assert(await cards.getByText("Управлять доступом").count()===2,"Grant controls must remain independent");
  await page.evaluate(()=>window.__overview.center=true);
  await button("Обновить список").click();
  await cards.nth(1).waitFor();
  assert(await cards.count()===2,"Matching hardware/name must not merge independent grants");
  for(let i=0;i<2;i++) {
    await cards.nth(i).locator("summary").click();
    await cards.nth(i).getByText("Объединить доступы").click();
    if(i===0) {
      await dialog.getByLabel("Имя карточки").fill("Анна");
      await dialog.getByRole("button",{name:"Сохранить",exact:true}).click();
    } else await button("В карточку · Анна").click();
  }
  assert(await cards.count()===1,"Manual group did not combine");
  if(await cards.first().getAttribute("open")===null) await cards.locator("summary").click();
  assert(await button("Управлять доступом").count()===2,"Missing per-grant actions");
  await dialog.screenshot({path:"output/playwright/device-center.png"});
  await page.evaluate(()=>window.__overview.center="offline");
  await button("Обновить список").click();
  await dialog.getByText(/Не удалось проверить ·/).waitFor();
  await cards.locator("summary").click();
  await button("Объединить доступы").click();
  await button("Отделить доступ").click();
  await page.evaluate(()=>window.__overview.center=false);
  await button("По серверам").click();
  await dialog.screenshot({path:"output/playwright/device-roles.png"});
  await button("Добавить устройство").click();
  assert(await dialog.getByText("Мастер",{exact:true}).count()===1, "Owner cannot issue a master grant");
  await dialog.getByRole("textbox").fill("ТВ в гостиной");
  await dialog.screenshot({path:"output/playwright/device-invite.png"});
  await button("Назад").click();
  await button("Приостановить").click();
  await dialog.getByText(/перейдут владельцу: 1/).waitFor();
  await button("Назад").click();
  assert(!await page.evaluate(()=>window.__overview.paused),"Paused before confirmation");
  await button("Приостановить").click();
  await button("Подтвердить").click();
  await button("Возобновить").click();
  await button("Подтвердить").click();
  await button("Приостановить").waitFor();
  assert(await page.evaluate(()=>window.__overview.rev===2 && !window.__overview.paused),"Pause/resume round trip failed");
  await page.evaluate(()=>window.__overview.dashboard="master");
  await button("Обновить список").click();
  await dialog.getByText(/Мастер · Этот профиль/).waitFor();
  await button("Добавить устройство").click();
  assert(!await dialog.locator('option[value="master"]').count(),"Master may grant another master");
  await button("Назад").click();
  await page.evaluate(()=>window.__overview.dashboard=null);
  await page.evaluate(() => { window.__overview.limited = null; window.__overview.guest = true; });
  await button("Обновить список").click();
  await dialog.getByText(/Вам доступен только/).waitFor();
  assert(!await button("Добавить устройство").count() && !await button("Отозвать доступ").count(),"Guest can manage devices");
  await button("Принять приглашение").click();
  await page.locator(".transferPayload").fill("demo-profile");
  await page.locator(".transferCodeInput").fill("demo-code");
  await button("Расшифровать и проверить").click();
  await page.getByText(/Откройте приглашение из/).waitFor();
  assert(!await button("Добавить серверы").count(),"Full profile import offered in invitation mode");
  await page.keyboard.press("Escape");
  if (errors.length) throw Error(errors.join("\n"));
  return "PASS: home controls, keyboard, measured lanes, idle, reduced/hidden, recovery, real route, stale IPC, masked errors, first run and missing proxy; mocked IPC.";
}
