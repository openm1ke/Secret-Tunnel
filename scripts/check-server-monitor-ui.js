async page => {
  const errors=[];
  page.on("pageerror",e=>errors.push(e.message));
  page.setDefaultTimeout(10000);
  await page.addInitScript(()=>{
    localStorage.setItem("secret-tunnel.appearance",localStorage.getItem("monitor-theme")||"light");
    localStorage.setItem("secret-tunnel.language",localStorage.getItem("monitor-language")||"ru");
    const config={selected_server_id:"a",selected_proxy_id:"local",
      servers:[{id:"a",name:"Test A",host:"203.0.113.1",port:22,user:"demo",key_path:"fixture"},{id:"b",name:"Test B",host:"198.51.100.2",port:22,user:"demo",key_path:"fixture"}],
      proxies:[{id:"local",name:"Local",host:"127.0.0.1",port:1080}],settings:{ssh_engine:"embedded",redirect_processes:[],domain_rules:[],check_updates:false}};
    const sample={schema:1,sampled_at:1797180000,request_ms:2500,collection_ms:410,os:"Ubuntu QA",uptime_seconds:1000,cpu_percent:27.5,cpu_count:2,load1:0.5,
      memory_total:8589934592,memory_available:4294967296,swap_total:0,swap_free:0,rx_bytes_per_second:2048,tx_bytes_per_second:1024,
      disks:[{scope:"root",total_bytes:10737418240,free_bytes:536870912,total_inodes:2000,free_inodes:500},{scope:"home",total_bytes:10737418240,free_bytes:536870912,total_inodes:2000,free_inodes:500}],
      ssh:"active",fail2ban:"unavailable",sshd_jail:"unavailable",banned:null,agent_version:null,updates:{status:"not_requested",available:null,security:null,cache_at:null}};
    const f=window.__monitor={calls:[],hold:false,resolve:null,fail:false,sample};
    window.__TAURI_INTERNALS__={metadata:{currentWindow:{label:"main"},currentWebview:{label:"main"}},transformCallback:()=>0,unregisterCallback:()=>{},invoke:async(method,args)=>{
      if(method==="get_config")return config;
      if(method==="tunnel_status")return {state:"stopped",server_id:"",ip:"",country_code:"",ssh_route:[],app_version:"0.3.54"};
      if(method==="redirect_status")return {running:false,component_available:true,platform:"macos"};
      if(method==="server_health"){
        f.calls.push(args.serverId);
        if(f.fail)throw new Error("SSH fixture unavailable");
        if(f.hold)return new Promise(resolve=>{f.resolve=resolve});
        return {...sample,os:"Ubuntu "+args.serverId.toUpperCase(),updates:args.includeUpdates?{status:"cached",available:3,security:1,cache_at:1700000000,checked_at:1797180000}:sample.updates};
      }
      if(method==="desktop_files_available")return true;
      if(method==="application_icons")return {};
      if(["get_logs","traffic_history","session_history","speedtest_history","scan_installed_applications"].includes(method))return [];
      return null;
    }};
  });
  await page.goto(new URL("/",page.url()).href);
  await page.getByRole("button",{name:"Серверы",exact:true}).click();
  await page.locator(".workspaceToolsNav").getByRole("button",{name:"Монитор сервера",exact:true}).click();
  const panel=page.locator(".serverMonitor");
  await panel.getByText("Выберите сервер и обновите состояние. Активный туннель не требуется.").waitFor();
  if(await page.evaluate(()=>window.__monitor.calls.length)!==0)throw Error("Unexpected background SSH");
  await panel.getByRole("button",{name:"Обновить состояние",exact:true}).click();
  await panel.getByText("Ubuntu A").waitFor();
  await panel.getByText("Счётчик недоступен",{exact:true}).waitFor();
  await panel.getByText("Кэш обновлений ещё не проверялся.").waitFor();
  await panel.getByRole("button",{name:"Проверить локальный кэш обновлений",exact:true}).click();
  await panel.getByText("Доступно пакетов: 3 · С пометкой security: 1",{exact:true}).waitFor();
  await panel.getByRole("button",{name:"Обновить состояние",exact:true}).click();
  await panel.getByText("Доступно пакетов: 3 · С пометкой security: 1",{exact:true}).waitFor();
  if(await panel.locator(".serverMetricWarning").count()!==1)throw Error("Disk warning missing");
  await page.screenshot({path:"output/playwright/server-monitor-light.png"});
  await page.evaluate(()=>{window.__monitor.hold=true});
  await panel.getByRole("button",{name:"Обновить состояние",exact:true}).click();
  await page.waitForFunction(()=>window.__monitor.resolve!==null);
  await panel.getByRole("combobox").selectOption("b");
  await page.evaluate(()=>{window.__monitor.resolve({...window.__monitor.sample,os:"OLD A"});window.__monitor.hold=false});
  await panel.getByRole("button",{name:"Обновить состояние",exact:true}).click();
  await panel.getByText("Ubuntu B").waitFor();
  if(await panel.getByText("OLD A").count())throw Error("Old server result leaked into current selection");
  await page.evaluate(()=>{window.__monitor.fail=true});
  await panel.getByRole("button",{name:"Обновить состояние",exact:true}).click();
  await panel.getByRole("alert").waitFor();
  if(await panel.getByText("Снимок получен",{exact:true}).count())throw Error("Failed SSH kept a healthy snapshot");
  await page.evaluate(()=>{window.__monitor.fail=false});
  await panel.getByRole("button",{name:"Обновить состояние",exact:true}).click();
  await panel.getByText("Ubuntu B").waitFor();
  await page.clock.install();
  await page.clock.fastForward(76000);
  await panel.getByText("Снимок устарел",{exact:true}).waitFor();
  const before=await page.evaluate(()=>window.__monitor.calls.length);
  await panel.getByRole("checkbox").check();
  await page.waitForFunction(n=>window.__monitor.calls.length>n,before);
  await panel.getByRole("checkbox").uncheck();
  await page.clock.resume();
  await page.evaluate(()=>{localStorage.setItem("monitor-language","en");localStorage.setItem("monitor-theme","dark")});
  await page.reload();await page.getByRole("button",{name:"Servers",exact:true}).click();
  await page.locator(".workspaceToolsNav").getByRole("button",{name:"Server monitor",exact:true}).click();
  await page.locator(".serverMonitor").getByRole("button",{name:"Refresh state",exact:true}).click();
  await page.locator(".serverMonitor").getByText("Ubuntu A").waitFor();
  await page.setViewportSize({width:860,height:740});
  if(await panel.evaluate(e=>e.scrollWidth>e.clientWidth+1))throw Error("Monitor overflow");
  await page.screenshot({path:"output/playwright/server-monitor-dark.png"});
  if(errors.length)throw Error(errors.join("\n"));
  return "PASS: manual and opt-in polling, unknown service/DNS cache, disk warning, late SSH results, error clearing, stale snapshot, English/dark and narrow desktop. IPC mocked.";
}

