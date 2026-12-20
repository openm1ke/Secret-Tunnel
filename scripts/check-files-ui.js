async page => {
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  page.setDefaultTimeout(10_000);
  await page.addInitScript(() => {
    localStorage.setItem("secret-tunnel.appearance", localStorage.getItem("secret-tunnel.appearance") || "light");
    localStorage.setItem("secret-tunnel.language", localStorage.getItem("secret-tunnel.language") || "ru");
    const servers = [
      { id: "origin-a", name: "Fixture A", host: "203.0.113.10", port: 22, user: "test", key_path: "fixture", strict_host_key_checking: "yes" },
      { id: "origin-b", name: "Fixture B", host: "203.0.113.11", port: 22, user: "test", key_path: "fixture", strict_host_key_checking: "yes" },
    ];
    const config = {
      selected_server_id: "origin-a", selected_proxy_id: "local", servers,
      proxies: [{ id: "local", name: "Local", host: "127.0.0.1", port: 1080 }],
      settings: { ssh_engine: "embedded", redirect_processes: [], domain_rules: [], check_updates: false },
    };
    const first = "05a5c130-15dd-43c5-a3f6-b23456789011";
    const second = "05a5c130-15dd-43c5-a3f6-b23456789012";
    const folders = { documents: { name: "Документы", parent: null, created_at: 1797031100 } };
    window.__files = { config, jobs: [], objects: [], calls: [], key: false, first, second, folders, revision: 1 };
    const trash = {}, versions = {};
    const catalog = () => structuredClone({
      trash, versions, can_recycle: true,
      files: window.__files.objects, folders, revision: { bytes: 580, sha256: Array(32).fill(window.__files.revision) },
      reserved_bytes: 420000000, limit_bytes: window.__files.adaptive ? 5368709120 : 1073741824, can_upload: true,
      capacity: window.__files.prepared ? undefined : {
        adaptive: !!window.__files.adaptive, fixed_bytes: 1073741824, free_bytes: 7110000000,
        reserve_bytes: 2147483648, pending_bytes: 8388608, low_inodes: false,
        objects: window.__files.objectLimit ? 128 : 14, max_objects: 128,
        available_bytes: window.__files.objectLimit ? 0 : window.__files.adaptive ? 4948709120 : 653741824,
      },
    });
    window.__callbacks={};
    window.__listeners={};
    let nextCallback=1;
    window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
    window.__TAURI_INTERNALS__ = {
      transformCallback: callback => {const id=nextCallback++;window.__callbacks[id]=callback;return id;}, unregisterCallback: id => {delete window.__callbacks[id];},
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: async (method, args) => {
        const fixture = window.__files;
        switch (method) {
          case "plugin:event|listen": window.__listeners[args.event]=args.handler;return args.handler;
          case "plugin:event|unlisten": return;

          case "get_config": return config;
          case "save_server": config.servers=config.servers.map(server=>server.id===args.server.id ? args.server : server);return config;
          case "transfer_preview": return {roots:["recovered-origin"],servers:[{...config.servers[0],id:"recovered-origin",host_key_sha256:"SHA256:fixture",jump_id:null}]};
          case "transfer_import":
            fixture.badKey=false;
            config.servers.push({...config.servers[0],id:"recovered-origin",name:"Imported original key",key_path:"original-key",jump_server_id:null});
            return ["recovered-origin"];
          case "tunnel_status": return {state:"stopped",server_id:"",ip:"",country_code:"",ssh_route:[],rx_total:0,tx_total:0,app_version:"0.3.50"};
          case "redirect_status": return {running:false,component_available:true,platform:"macos"};
          case "application_icons": return {};
          case "get_logs":
          case "session_history":
          case "speedtest_history":
          case "scan_installed_applications":
          case "traffic_history": return [];
          case "desktop_files_available": return true;
          case "share_service": {
            const op = args.action.op;
            fixture.calls.push([args.serverId, "share", op]);
            if (op === "install") {
              if (!args.action.accept_terms || args.action.expected !== "plan") throw new Error("Missing consent");
              fixture.installed = true;
            }
            if (op === "remove") fixture.installed = false;
            return {phase: fixture.installed ? "active" : op === "remove" ? "removed" : "available", webroot: true, admin: true, expected: "plan",
              version: fixture.installed ? "0.3.51" : "", worker: !!fixture.installed,
              https: !!fixture.installed && !fixture.outage, ready: !!fixture.installed && !fixture.outage, update:false};
          }
          case "share_links": {
            const { op, file, service } = args.action;
            fixture.calls.push([args.serverId, "links", op]);
            if (op === "create") {
              if (args.serverId !== "origin-a" || service !== "plan" || file.ttl !== 900 || file.id !== fixture.objects[2].id
                || file.revision.sha256[0] !== fixture.revision) throw new Error("Wrong share target");
              fixture.link = { id: crypto.randomUUID(), name: fixture.objects[2].name, expires: Math.floor(Date.now()/1000) + 900, state: "active" };
            }
            if (op === "revoke") fixture.link = {...fixture.link, state: "revoked"};
            if (op === "forget") fixture.link = null;
            return {items: fixture.link ? [fixture.link] : [], unreadable: 0,
              url: op === "copy" ? "https://203.0.113.10:8443/#fixture-private-key" : null};
          }
          case "files_traffic": {
            if (fixture.damaged && !args.policy) throw new Error("Unreadable file speed policy");
            fixture.damaged = false;
            if (args.policy) fixture.traffic = args.policy;
            const policy = fixture.traffic ?? {limit_kib_s: 0, prioritize_tunnel: true};
            const effective = policy.prioritize_tunnel && !fixture.idle
              ? Math.min(policy.limit_kib_s || 512, fixture.slow ? 128 : 512) : policy.limit_kib_s;
            return {policy, priority_kib_s: 512, delayed_kib_s: 128, tunnel_active: !fixture.idle, effective_kib_s: effective};
          }
          case "files_capacity": {
            if (args.serverId !== "origin-a" || args.bytes !== 1073741824 || args.objects !== 128 ||
              args.adaptive === !!fixture.adaptive) throw new Error("Stale or incorrect Drive capacity");
            fixture.adaptive = args.adaptive;
            return;
          }
          case "files_setup": {
            if (args.serverId !== "origin-b") throw new Error("Setup targeted the wrong server");
            fixture.calls.push([args.serverId, "setup"]);
            fixture.prepared = true;
            return false;
          }
          case "files_key":
            if (args.create) fixture.key = true;
            if (args.serverId === "origin-a" && fixture.bound) return { fingerprint: "1122-3344-5566-7788", server_only: true, ssh: true };
            if (args.serverId === "origin-a" && fixture.recovered) return { fingerprint: "1122-3344-5566-7788", server_only: true };
            return fixture.key ? { fingerprint: "0000-1111-2222-3333", server_only: false } : null;
          case "drive_bind_ssh":
            if (args.serverId !== "origin-a" || args.expected !== "1122-3344-5566-7788" || fixture.bound) {
              throw new Error("Unconfirmed Drive identity");
            }
            fixture.bound = true;
            return { fingerprint: args.expected, server_only: true, ssh: true };
          case "files_key_backup":
            if (args.serverId !== "origin-a" || !args.restore) throw new Error("Wrong target for recovery");
            if (args.passphrase !== "example-backup-phrase") throw "Проверьте пароль и файл резервной копии.";
            fixture.recovered = true;
            return true;
          case "download_jobs": {
            const command = args.command;
            fixture.calls.push([args.serverId, command.op, command.id ?? null]);
            if (command.op === "snapshot") return {
              version: 1, jobs: fixture.jobs, worker_running: args.serverId === "origin-a",
              staging_reserved_bytes: fixture.jobs.length * 210000000, staging_limit_bytes: 268435456,
              max_input_bytes: (fixture.jobs.length ? 27 : 127) * 1024 ** 2,
            };
            if (command.op === "enqueue") fixture.jobs.push({
              id: command.id, state: "queued", received_bytes: 0, max_bytes: command.max_bytes,
              fault: null, object_id: null,
            });
            if (command.op === "forget") fixture.jobs = fixture.jobs.filter(job => job.id !== command.id);
            return {};
          }
          case "ssh_key_state": return {fingerprint:"SHA256:fixture-final-key"};
          case "drive_page":
            if(fixture.badKey)throw "Ключ SSH не открывает этот Drive. Проверьте ключ конечного сервера, адрес, порт и пользователя."; {
            fixture.calls.push([args.serverId, "page"]);
            if (args.serverId === "origin-b" && !fixture.prepared) throw "FILES_SETUP_REQUIRED";
            if (fixture.badKey) throw "Ключ SSH не открывает этот Drive.";
            const key_info = await window.__TAURI_INTERNALS__.invoke("files_key", args);
            if (fixture.locked && !fixture.recovered) return { ...catalog(), key_info, files: [], folders: {}, revision: null, folder_error: "Locked" };
            return { ...catalog(), key_info };
          }
          case "drive_edit": {
            const change = args.edit.change;
            if (args.serverId !== "origin-a" || args.edit.revision.sha256[0] !== fixture.revision) throw new Error("Stale edit");
            if (change.op === "trash" && fixture.full) throw "DRIVE_TRASH_FULL";
            fixture.calls.push([args.serverId, change.op]);
            fixture.revision++;
            switch (change.op) {
              case "create": folders[crypto.randomUUID()] = { parent: change.parent, name: change.name, created_at: 1797032200 }; break;
              case "rename_folder": folders[change.id].name = change.name; break;
              case "move_folder": folders[change.id].parent = change.parent; break;
              case "remove_folder": delete folders[change.id]; break;
              case "rename_file": fixture.objects.find(item => item.id === change.id).name = change.name; break;
              case "move_files":
                for (const id of change.ids) fixture.objects.find(file => file.id === id).folder = change.parent;
                break;
              case "trash":
                for (const id of change.ids) trash[id] = 1797032300;
                break;
              case "restore":
                for (const id of change.ids) delete trash[id];
                break;
              case "restore_version":
                if (!versions[change.id].includes(change.version)) throw new Error("Wrong version");
                versions[change.version] = [change.id];
                delete versions[change.id];
                break;
              case "trash_version":
                delete versions[change.id];
                trash[change.version] = 1797032300;
                break;
              default: throw new Error("Unexpected edit");
            }
            return catalog();
          }
          case "drive_batch_progress": {
            if (args.cancel && fixture.batchResolve) {
              fixture.batchPaused = true;
              fixture.batchResolve = null;
              fixture.batchReject("Передача остановлена");
            }
            return {busy:!!fixture.batchResolve,recovery:fixture.recovery,done:1024,total:4096,queue:{completed:0,count:2,name:"Резюме.txt",completed_bytes:0,total_bytes:8192}};
          }
          case "drive_batch": {
            const action=args.action;
            if(action.op==="status")return fixture.batch ?? null;
            if(action.op==="files"||action.op==="folder"||action.op==="paths"){
              fixture.calls.push([args.serverId,"batch",action.op,action.folder,action.paths]);
              fixture.destination=action.folder;
              fixture.batch={entries:[{name:"Резюме.txt",bytes:4096,state:"queued"},{name:"Второй.txt",bytes:4096,state:"queued"}],completed:0,count:2,total_bytes:8192,completed_bytes:0};
              fixture.batchPaused=false;
              return fixture.batch;
            }
            if(action.op==="discard"){fixture.batch=null;return {};}
            if(action.op==="run"){
              if(fixture.failBatch){fixture.failBatch=false;throw new Error("Сеть недоступна.");}
              if (!fixture.batchPaused) return new Promise((resolve, reject) => {
                fixture.batchResolve = resolve;
                fixture.batchReject = reject;
              });
              fixture.objects.unshift({id:first,name:"Резюме.txt",bytes:4096,folder:fixture.destination,original_bytes:2324,uploaded_at:1797010000,expected:{bytes:4096,sha256:Array(32).fill(17)}});
              fixture.objects.push({id:crypto.randomUUID(),name:"Второй.txt",bytes:4096,folder:fixture.destination,original_bytes:2324,uploaded_at:1797010000,expected:{bytes:4096,sha256:Array(32).fill(18)}});
              fixture.batch=null;return {};
            }
            throw new Error("Unexpected batch action");
          }
          case "drive_upload_state": return fixture.upload ? { ...fixture.upload } : null;
          case "drive_pause": {
            if (args.id !== fixture.upload.id) throw new Error("Wrong paused upload");
            fixture.upload.stage = "paused";
            fixture.pause("paused");
            return;
          }
          case "drive_upload": {
            const action = args.action;
            fixture.calls.push([args.serverId, action.op, action.id]);
            if (action.op === "pick") {
              fixture.destination = action.folder;
              if (action.version) {
                if (action.version.revision.sha256[0] !== fixture.revision) throw new Error("Version targets a stale file");
                const current = fixture.objects.find(file => file.id === action.version.id);
                const id = crypto.randomUUID();
                fixture.objects.push({ ...current, id, uploaded_at: 1797032200, bytes: 58025, original_bytes: 57111,
                  expected: { bytes: 58025, sha256: Array(32).fill(27) } });
                versions[id] = [current.id];
                fixture.revision++;
                return "version";
              }
              fixture.upload = { id: first, name: "Резюме.txt", stage: "sending", bytes: 4096, offset: 1024 };
              return new Promise(resolve => { fixture.pause = resolve; });
            }
            if (action.id !== fixture.upload.id) throw new Error("Wrong resumed upload");
            fixture.upload = null;
            if (action.op === "cancel") return "cancelled";
            fixture.objects.unshift({ id: first, name: "Резюме.txt", bytes: 4096, folder: fixture.destination,
              original_bytes: 2324, uploaded_at: 1797010000,
              expected: { bytes: 4096, sha256: Array(32).fill(17) } });
            return "sent";
          }
          case "drive_save": fixture.calls.push([args.serverId, "save", args.id, args.name, args.expected]); return true;
          case "drive_remove":
            if (args.fullQuota && fixture.full) {
              fixture.calls.push([args.serverId, "cancel-full", args.id]);
              return false;
            }
            if (args.revision.sha256[0] !== fixture.revision || !args.title.includes("manual.pdf") || !trash[args.id]) throw new Error("Unconfirmed removal");
            fixture.calls.push([args.serverId, "remove", args.id]);
            fixture.objects = fixture.objects.filter(file => file.id !== args.id);
            delete trash[args.id];
            fixture.revision++;
            return true;
          default: return null;
        }
      },
    };
  });

  await page.setViewportSize({ width: 1200, height: 900 });
  await page.goto(new URL(page.url()).origin + "/");
  try {
    await page.getByRole("button", { name: "Файлы", exact: true }).click();
  } catch (error) {
    throw new Error(JSON.stringify({ error: String(error), errors, body: (await page.locator("body").innerText()).slice(0, 1000) }));
  }
  const panel = page.getByRole("article", {name: "Файлы"});
  const firstView = panel.locator(".filesViews button").first();
  const speed = panel.getByRole("combobox", {name: "Скорость файлов"});
  const priority = panel.getByRole("checkbox", {name: "Приоритет туннеля"});
  const activeCap = panel.getByText("Действует лимит 512 КиБ/с", {exact: true});
  await activeCap.waitFor();
  await speed.selectOption("2048");
  await priority.uncheck();
  await activeCap.waitFor({state: "hidden"});
  await priority.check();
  await activeCap.waitFor();
  await speed.selectOption("256");
  await activeCap.waitFor({state: "hidden"});
  if (await speed.inputValue() !== "256") throw new Error("Priority must respect a lower manual limit");
  await speed.selectOption("0");
  await activeCap.waitFor();
  await page.evaluate(() => { window.__files.slow = true; });
  const delayed = panel.getByText("Высокая задержка · лимит 128 КиБ/с", {exact: true});
  await delayed.waitFor();
  await page.evaluate(() => { window.__files.idle = true; });
  await delayed.waitFor({state: "hidden"});
  await page.evaluate(() => { window.__files.slow = false; window.__files.idle = false; });
  await activeCap.waitFor();
  await panel.getByRole("button", {name: "Создать ключ файлов"}).waitFor();
  if ((await firstView.innerText()).trim() !== "Drive" || await firstView.getAttribute("aria-pressed") !== "true") {
    throw new Error("Drive is not first and selected");
  }
  if (await page.evaluate(() => window.__files.calls.some(call => call[1] === "snapshot" || call[1] === "setup"))) {
    throw new Error("Opening Drive should not poll downloads or provision a server");
  }
  await panel.getByRole("button", {name: "Download", exact: true}).click();
  const add = panel.getByRole("button", { name: "Добавить загрузку" });
  if (await add.isEnabled()) throw new Error("Download allowed without the file key");
  await panel.getByRole("button", { name: "Создать ключ файлов" }).click();
  await panel.getByLabel("HTTPS-ссылка").fill("https://files.example/manual.pdf?token=fixture-only");
  await panel.getByText(/лимит до 127 МиБ/).waitFor();
  await panel.getByLabel("Лимит файла, МиБ").fill("128");
  if (await add.isEnabled()) throw new Error("Download allowed above staging budget");
  await panel.getByLabel("Лимит файла, МиБ").fill("100");
  await add.click();
  await panel.locator(".filesList").getByText("В очереди", { exact: false }).waitFor();
  await panel.getByText(/лимит до 27 МиБ/).waitFor();
  await page.evaluate(() => {
    const state = window.__files;
    state.jobs[0] = { ...state.jobs[0], state: "ready", received_bytes: 149, object_id: state.first };
    state.objects = [{ id: state.first, bytes: 190, original_bytes: 149, uploaded_at: 1797028100 }, { id: state.second, bytes: 259 },
      ...[["Берег.jpg", "jpeg", 2458310], ["Данные.xlsx", "zip", 83753], ["Запись.mp3", "mp3", 3900000],
        ["Обзор.mp4", "mp4", 251876041], ["Презентация.pptx", "zip", 5438025], ["Проект.zip", "zip", 59822547],
        ["Руководство.bin", "pdf", 14577]].map(([name, signature, bytes], index) => ({
          id: crypto.randomUUID(), name, signature, bytes: bytes + 4000, original_bytes: bytes, uploaded_at: 1797030000 - 7200 * index,
          expected: { bytes: bytes + 4000, sha256: Array(32).fill(1) },
        })),
    ];
  });
  await panel.getByRole("button", { name: "Обновить список" }).click();
  await panel.getByText("Готово в Drive", { exact: false }).waitFor();
  await panel.getByRole("button", { name: "Убрать из истории" }).click();
  await panel.getByText("Загрузок пока нет.").waitFor();
  await panel.getByRole("button", { name: "Drive", exact: true }).click();
  await panel.getByText("manual.pdf", { exact: true }).waitFor();
  const row = name => panel.getByRole("row").filter({ hasText: name });
  const button = name => panel.getByRole("button", {name, exact: true});
  await page.evaluate(() => { window.__files.locked = true; });
  await button("Обновить список").click();
  await panel.getByText("Не удалось расшифровать Drive", {exact: true}).waitFor();
  if (await button("Отправить файлы").isEnabled() || await button("Создать ключ файлов").count()) {
    throw new Error("Locked Drive must prevent new writes");
  }
  await button("Подключить ключ с другого ПК").click();
  const phrase = panel.getByLabel("Пароль резервной копии");
  await phrase.fill("wrong-password-example");
  await button("Выбрать резервную копию").click();
  await panel.getByText("Проверьте пароль и файл резервной копии.", {exact: true}).waitFor();
  if (await phrase.inputValue()) throw new Error("Backup password retained");
  await phrase.fill("example-backup-phrase");
  await button("Выбрать резервную копию").click();
  await panel.getByText("manual.pdf", {exact: true}).waitFor();
  await button("Ключ файлов").click();
  await panel.getByText("1122-3344-5566-7788").waitFor();
  if (await button("Подключить ключ с другого ПК").count()) throw new Error("Scoped key can be overwritten");
  await button("Доступ с других устройств").click();
  await button("Отмена").click();
  if (await page.evaluate(() => !!window.__files.bound)) throw new Error("SSH key bound without consent");
  await button("Доступ с других устройств").click();
  await button("Включить доступ по SSH").click();
  await panel.getByText(/Доступ по SSH включён/).waitFor();
  await panel.getByText("manual.pdf", {exact: true}).waitFor();
  if (await button("Доступ с других устройств").count()) throw new Error("SSH binding can be replaced");
  await button("Ключ файлов").click();
  await page.evaluate(() => { window.__files.badKey = true; });
  await button("Обновить список").click();
  await panel.getByText("Ключ SSH не открывает этот Drive.").waitFor();
  if (await panel.getByText("manual.pdf", {exact: true}).count() || await button("Отправить файлы").count()) {
    throw new Error("Stale catalog after key error");
  }
  await page.evaluate(() => { window.__files.badKey = false; });
  await button("Обновить список").click();
  await panel.getByText("manual.pdf", {exact: true}).waitFor();
  const capacity = panel.locator(".driveCapacity summary");
  await capacity.click();
  await button("Включить автоматический лимит").click();
  await capacity.filter({hasText: "Автоматический лимит"}).waitFor();
  await panel.getByText("Резерв для системы", {exact: false}).first().waitFor();
  await page.screenshot({path: "output/playwright/files-capacity.png"});
  await page.evaluate(() => { window.__files.objectLimit = true; });
  await panel.getByRole("button", {name: /Вернуть лимит/}).click();
  await panel.getByText(/Достигнут лимит объектов/).waitFor();
  if (await button("Отправить файлы").isEnabled()) throw new Error("Drive admitted an upload at the object limit");
  await page.evaluate(() => { window.__files.objectLimit = false; });
  await button("Включить автоматический лимит").click();
  await capacity.filter({hasText: "Автоматический лимит"}).waitFor();
  await capacity.click();
  const dialog = panel.getByRole("dialog");
  const action = async (item, name) => {
    await button("Действия с " + item).click();
    await panel.locator(".driveMenu").getByRole("button", { name, exact: true }).click();
  };
  const input = async (value, save) => {
    await dialog.getByRole("textbox").fill(value);
    await dialog.getByRole("button", {name: save}).click();
  };
  const destination = async label => {
    await dialog.getByRole("combobox").selectOption({ label });
    await dialog.getByRole("button", {name: "Переместить"}).click();
  };
  await row("Файл 05a5c130").getByText("259", {exact: false}).waitFor();
  await row("Руководство.bin").getByText("PDF").waitFor();
  await row("Данные.xlsx").getByText("Таблица").waitFor();
  await row("Берег.jpg").locator("time").waitFor();
  await action("Берег.jpg", "Поделиться по ссылке");
  await button("Установить Share").waitFor();
  if (await button("Установить Share").isEnabled() || await button("Создать ссылку").isEnabled()) throw new Error("Share should require explicit setup");
  await page.screenshot({path:"output/playwright/files-share-setup.png"});
  await panel.getByRole("checkbox", { name: /Управляю сервером/ }).check();
  await button("Установить Share").click();
  await panel.getByText("Служба Share и HTTPS готовы.").waitFor();
  await panel.getByLabel("Срок действия").selectOption("900");
  await button("Создать ссылку").click();
  await button("Копировать ссылку").waitFor();
  await page.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", {value: {writeText: async text => {window.__files.copied = text.endsWith("#fixture-private-key")}}});
  });
  await button("Копировать ссылку").click();
  await panel.getByText(/Ссылка скопирована/).waitFor();
  if (!await page.evaluate(() => window.__files.copied && !document.body.innerText.includes("fixture-private-key") &&
    !Object.values(localStorage).some(value => value.includes("fixture-private-key")))) throw new Error("Link handling");
  await page.screenshot({path:"output/playwright/files-share-active.png"});
  await page.evaluate(() => {window.__files.outage = true;});
  await button("Проверить службу").click();
  await panel.getByText("HTTPS на порту 8443 недоступен").waitFor();
  if (await button("Копировать ссылку").isEnabled()) throw new Error("Share requires working external TLS");
  await button("Отозвать").click();
  await button("Подтвердить отзыв").click();
  await panel.getByText("Доступ закрыт").waitFor();
  await button("Убрать из истории").click();
  await panel.locator(".shareRemove summary").click();
  if (await button("Удалить службы Share").isEnabled()) throw new Error("Removal needs separate confirmation");
  await panel.getByRole("checkbox", {name:/Остановить выдачу/}).check();
  await button("Удалить службы Share").click();
  await panel.getByText("Службы Share удалены. Drive и Download продолжают работать.").waitFor();
  await button("Drive").click();
  await row("manual.pdf").getByRole("button", { name: "Сохранить", exact: true }).click();
  await panel.getByText("Файл сохранён.").waitFor();
  if (!await page.evaluate(() => window.__files.calls.some(call =>
    call[0] === "origin-a" && call[1] === "save" && call[2] === window.__files.first && call[3] === "manual.pdf"))) {
    throw new Error("Save did not target the selected object and server");
  }
  if (await page.evaluate(() => Object.values(localStorage).some(value => value.includes("fixture-only") || value.includes("manual.pdf")))) {
    throw new Error("Source query or filename was persisted in the browser");
  }
  await button("Новая папка").click();
  await input("документы", "Создать");
  await dialog.getByRole("alert").waitFor();
  await input("Медиа", "Создать");
  await button("Медиа").waitFor();
  if (await page.locator(".logTitle").count()) await page.locator(".logTitle").click();
  await page.locator(".workspaceContent").evaluate(element => { element.scrollTop = 0; });
  await page.screenshot({path: "output/playwright/files-drive-light.png"});
  await button("Загружен").click();
  if (await panel.locator('th[aria-sort="descending"]').textContent() !== "Загружен") throw new Error("Date sort");
  await button("Размер").click();
  await button("Размер").click();
  if (await panel.locator("tbody tr:has(.driveCheck input)").first().locator(".driveName").textContent() !== "Обзор.mp4") {
    throw new Error("Size sort did not put the largest file first");
  }
  await row("Берег.jpg").getByRole("checkbox").check();
  await row("Запись.mp3").getByRole("checkbox").check();
  await button("Переместить").click();
  await destination("Мои файлы / Медиа");
  await row("Берег.jpg").waitFor({state: "detached"});
  await button("Действия с Медиа").click();
  if (await button("Удалить").isEnabled()) throw new Error("Nonempty folder can be deleted");
  await page.keyboard.press("Escape");
  await button("Медиа").click();
  await row("Берег.jpg").waitFor();
  await row("Запись.mp3").waitFor();
  await button("Новая папка").click();
  await input("Фото", "Создать");
  await action("Фото", "Переименовать");
  await input("Снимки", "Сохранить");
  await button("Снимки").waitFor();
  await action("Берег.jpg", "Переименовать");
  await input("Море.jpg", "Сохранить");
  await action("Море.jpg", "Переместить");
  await destination("Мои файлы / Медиа / Снимки");
  await button("Мои файлы").click();
  await action("Медиа", "Переместить");
  if (await dialog.locator("option").filter({hasText: "Снимки"}).isEnabled()) throw new Error("Cyclic move allowed");
  await dialog.getByRole("button", {name: "Отмена"}).click();
  await panel.getByRole("searchbox").fill("море");
  await row("Море.jpg").getByRole("button", {name: "Мои файлы / Медиа / Снимки"}).click();
  await row("Море.jpg").waitFor();
  await panel.getByRole("navigation", {name: "Путь к папке"}).getByRole("button", {name: "Медиа"}).click();
  await action("Снимки", "Переместить");
  await destination("Мои файлы / Документы");
  await button("Мои файлы").click();
  await button("Документы").click();
  await button("Снимки").click();
  await button("Обновить список").click();
  await row("Море.jpg").waitFor();
  await button("Новая папка").click();
  await input("Временная", "Создать");
  await action("Временная", "Удалить");
  await dialog.getByRole("button", { name: "Удалить" }).click();
  await button("Временная").waitFor({state: "detached"});
  await button("Мои файлы").click();
  await page.evaluate(() => { window.__files.full = true; });
  await action("manual.pdf", "В корзину");
  await panel.getByRole("alert").getByText("manual.pdf").waitFor();
  await button("Удалить без корзины…").click();
  await row("manual.pdf").waitFor();
  if (!await page.evaluate(() => window.__files.calls.some(call => call[1] === "cancel-full" && call[2] === window.__files.first))) {
    throw new Error("Cancelled removal targeted wrong file");
  }
  await page.evaluate(() => { window.__files.full = false; });
  await action("manual.pdf", "В корзину");
  await panel.getByText("Перемещено в корзину.").waitFor();
  await panel.getByText("manual.pdf", { exact: true }).waitFor({ state: "detached" });
  const trashButton = panel.getByRole("button", {name: /^Корзина/});
  await trashButton.click();
  await row("manual.pdf").getByRole("button", {name: "Восстановить"}).click();
  await panel.getByText("Корзина пуста.").waitFor();
  await button("Мои файлы").click();
  await action("manual.pdf", "В корзину");
  await trashButton.click();
  await action("manual.pdf", "Удалить навсегда");
  await panel.getByText("Файл удалён навсегда.").waitFor();
  await panel.getByText("Корзина пуста.").waitFor();
  await button("Мои файлы").click();
  const upload = panel.getByRole("button", { name: "Отправить файлы" });
  await button("Медиа").click();
  await page.evaluate(()=>{
    const id=window.__listeners["tauri://drag-drop"];
    if(!id)throw new Error("Native drop listener not installed");
    window.__callbacks[id]({event:"tauri://drag-drop",id:1,payload:{paths:["/fixture/Folder"],position:{x:300,y:300}}});
  });
  const queue = panel.getByRole("region", {name: "Очередь загрузки"});
  const progress = queue.getByRole("progressbar", {name: "Текущий файл"});
  await progress.waitFor();
  if (await progress.evaluate(e => e.value / e.max) !== .25) throw new Error("Expected current file progress, not aggregate bytes");
  await queue.getByText("Завершено 0 из 2").waitFor();
  await queue.locator("summary").click();
  await queue.getByText("Второй.txt", {exact: true}).waitFor();
  await page.screenshot({path: "output/playwright/files-queue.png"});
  await page.getByRole("button", {name:"Обзор", exact:true}).click();
  if (await queue.isVisible()) throw new Error("Transfer should not obscure other screens");
  await page.getByRole("button", {name:"Файлы", exact:true}).click();
  await progress.waitFor();
  if (!await panel.getByLabel("Сервер", {exact:true}).isDisabled()) throw new Error("Active transfer lost its owner");
  await page.evaluate(() => {window.__files.recovery = {phase:"waiting_network", attempt:1};});
  await queue.getByRole("status").getByText("Ожидаем сеть",{exact:true}).waitFor();
  await page.evaluate(() => {window.__files.recovery = {phase:"retrying", attempt:2};});
  await queue.getByRole("status").getByText("Повторная попытка · 2",{exact:true}).waitFor();
  await page.evaluate(() => {window.__files.recovery = null;});
  await queue.locator("summary").click();
  await panel.getByRole("button", { name: "Пауза" }).click();
  if(!await page.evaluate(()=>window.__files.calls.some(call=>call[1]==="batch"&&call[2]==="paths"&&call[4][0]==="/fixture/Folder")))throw new Error("Drop did not enqueue native paths");
  await panel.getByRole("button", {name:"Продолжить очередь"}).waitFor();
  await capacity.click();
  await panel.getByRole("button", {name: /Вернуть лимит/}).click();
  await capacity.filter({hasText: "Фиксированный лимит"}).waitFor();
  await capacity.click();
  await panel.getByRole("button", {name:"Продолжить очередь"}).click();
  await row("Второй.txt").waitFor();
  if (await queue.count()) throw new Error("Completed queue still shown");
  await row("Резюме.txt").getByRole("button", { name: "Сохранить", exact: true }).click();
  await panel.getByText("Файл сохранён.").waitFor();
  if (!await page.evaluate(() => window.__files.calls.some(call =>
      call[0] === "origin-a" && call[1] === "save" && call[3] === "Резюме.txt" && call[4]?.sha256[0] === 17))) {
    throw new Error("The decrypted name and expected digest did not reach Save");
  }
  if (await page.evaluate(() => Object.values(localStorage).some(value => value.includes("Резюме.txt")))) {
    throw new Error("The private filename was persisted in the browser");
  }
  await upload.click();
  await panel.getByRole("button", { name: "Пауза" }).click();
  await queue.getByText("Очередь приостановлена", {exact:true}).waitFor();
  await page.evaluate(() => { window.__files.failBatch = true; });
  await queue.getByRole("button", {name:"Продолжить очередь"}).click();
  await queue.getByText("Передача прервана", {exact:true}).waitFor();
  await panel.getByText(/Сеть недоступна/).waitFor();
  if (!await queue.getByRole("button", {name:"Продолжить очередь"}).isEnabled()) throw Error("No recovery after batch failure");
  await panel.getByRole("button", {name:"Удалить очередь"}).click();
  await panel.getByRole("button", {name:"Подтвердить удаление очереди"}).click();
  await panel.getByRole("region", {name:"Очередь загрузки"}).waitFor({state:"detached"});
  await action("Резюме.txt", "Загрузить новую версию");
  await button("Версии файла Резюме.txt").click();
  await dialog.getByText("Текущая версия", {exact: true}).waitFor();
  await page.screenshot({path: "output/playwright/files-versions.png"});
  await dialog.getByRole("button", { name: "Сохранить" }).last().click();
  await panel.getByText("Файл сохранён.").waitFor();
  if (!await page.evaluate(() => window.__files.calls.filter(call => call[1] === "save").at(-1)[4].sha256[0] === 17)) {
    throw new Error("Saving a previous version picked the wrong blob");
  }
  await action("Резюме.txt", "История версий");
  await dialog.getByRole("button", {name: "Восстановить"}).click();
  await panel.getByText("Версия восстановлена. Предыдущая сохранена в истории.").waitFor();
  await row("Резюме.txt").getByRole("button", {name: "Сохранить", exact: true}).click();
  await panel.getByText("Файл сохранён.").waitFor();
  if (!await page.evaluate(() => window.__files.calls.filter(call => call[1] === "save").at(-1)[2] === window.__files.first)) {
    throw new Error("Restore did not switch the head");
  }
  await row("Резюме.txt").getByRole("checkbox").check();
  await row("Запись.mp3").getByRole("checkbox").check();
  await button("В корзину").click();
  await trashButton.click();
  await row("Резюме.txt").waitFor();
  await page.screenshot({path: "output/playwright/files-trash.png"});
  await button("Версии файла Резюме.txt").click();
  if (await dialog.getByRole("button", { name: "Восстановить" }).count()) throw new Error("Changing version from trash");
  await dialog.getByRole("button", { name: "Закрыть" }).click();
  await panel.getByRole("checkbox", { name: "Выбрать все файлы" }).check();
  await panel.locator(".driveTools").getByRole("button", {name: "Восстановить"}).click();
  await panel.getByText("Корзина пуста.").waitFor();
  await button("Мои файлы").click();
  await button("Медиа").click();
  await button("Версии файла Резюме.txt").click();
  await dialog.getByRole("button", {name: "В корзину"}).click();
  await button("Версии файла Резюме.txt").waitFor({state: "detached"});
  await row("Резюме.txt").waitFor();
  await panel.getByLabel("Сервер", { exact: true }).selectOption("origin-b");
  await button("Настроить файлы").click();
  await panel.getByText("Хранилище Drive готово.", { exact: false }).waitFor();
  await button("Настроить файлы").waitFor({state: "detached"});
  await panel.locator(".driveUsage").waitFor();
  if (await capacity.count()) throw new Error("Old agent offered a capacity toggle");
  if (await page.evaluate(() => window.__files.calls.filter(call => call[1] === "setup").length) !== 1) {
    throw new Error("Wrong setup count");
  }
  await button("Download").click();
  await panel.getByText("Воркер остановлен").waitFor();
  await button("Настроить файлы").waitFor();
  await page.evaluate(() => {
    localStorage.setItem("secret-tunnel.appearance", "dark");
    localStorage.setItem("secret-tunnel.language", "en");
  });
  await page.reload();
  await page.evaluate(() => {
    const state = window.__files;
    state.key = true;
    state.folders.documents.name = "Documents";
    state.damaged = true;
    state.objects = [
      { id: state.first, name: "Резюме.txt", bytes: 4096, original_bytes: 2572, uploaded_at: 1797028900 },
      { id: state.second, name: "Image with a very long file name for compact windows.png", bytes: 2848103, original_bytes: 2847000, uploaded_at: 1797028100 },
      ...Array.from({ length: 50 }, (_, index) => ({ id: crypto.randomUUID(), name: "Slide " + (index + 1) + ".pptx",
        bytes: 9096, original_bytes: 7558, uploaded_at: 1797010000 - 1200 * index })),
    ];
  });
  await page.setViewportSize({ width: 860, height: 820 });
  await page.getByRole("button", { name: "Files", exact: true }).click();
  const english = page.getByRole("article", { name: "Files" });
  await english.getByRole("button", {name: "Reset file speed settings"}).click();
  await english.getByRole("checkbox", { name: "Prioritize tunnel traffic" }).waitFor();
  await english.getByText("Current limit · 512 KiB/s", {exact: true}).waitFor();
  await english.getByRole("button", {name: "Download", exact: true}).click();
  await english.getByRole("heading", { name: "Downloads" }).waitFor();
  const overflow = await english.evaluate(element => element.scrollWidth > element.clientWidth + 1);
  if (overflow || errors.length) throw new Error(JSON.stringify({ overflow, errors }));
  await page.screenshot({ path: "output/playwright/files-download-dark.png" });
  if (await page.locator(".logTitle").count()) await page.locator(".logTitle").click();
  await english.getByRole("button", {name: "Drive", exact: true}).click();
  await english.getByRole("button", {name: "Upload files"}).waitFor();
  await english.locator(".driveTable").waitFor();
  await english.locator(".driveCapacity summary").click();
  await english.getByRole("button", { name: "Enable automatic limit" }).waitFor();
  if (await english.evaluate(element => element.scrollWidth > element.clientWidth + 1)) throw new Error("Drive overflow");
  await page.screenshot({ path: "output/playwright/files-drive-dark.png" });
  await english.getByRole("button", {name: "Show more"}).click();
  await english.getByText("Резюме.txt", {exact: true}).waitFor();
  await english.getByRole("button", {name: "Upload files", exact: true}).click();
  await page.waitForFunction(() => !!window.__files.batchResolve);
  await page.getByRole("button", {name:"Overview", exact:true}).click();
  await page.evaluate(() => {
    window.__files.batch = null;
    window.__files.batchResolve({});
    window.__files.batchResolve = null;
  });
  await page.getByText("Files uploaded to Drive.", {exact: true}).waitFor();
  await page.getByRole("button", {name:"Files", exact:true}).click();
  await english.getByRole("button", {name: "Share", exact: true}).click();
  await english.getByRole("button", {name: "Install Share", exact: true}).waitFor();
  if (await english.evaluate(element => element.scrollWidth > element.clientWidth + 1)) throw new Error("Share overflow");
  await page.screenshot({path:"output/playwright/files-share-dark.png"});
  await page.evaluate(()=>{window.__files.badKey=true;window.__files.config.servers.push({id:'local-relay',name:'Local relay',host:'203.0.113.15',port:22,user:'relay',key_path:'relay-key',jump_server_id:null});window.__files.config.servers[0].jump_server_id='local-relay';});
  await page.waitForTimeout(2700);
  await english.getByRole("button",{name:"Drive",exact:true}).click();
  await english.getByRole("button",{name:"Refresh list",exact:true}).click();
  await english.getByRole("region",{name:"Encrypted Drive access"}).waitFor();
  await english.getByText("SHA256:fixture-final-key",{exact:true}).waitFor();
  await english.getByRole("button",{name:"Import profile from another PC",exact:true}).click();
  const transfer=page.getByRole("dialog");
  await transfer.getByLabel("Transfer link",{exact:true}).fill("secrettunnel:encrypted-fixture");
  await transfer.getByLabel("Transfer code",{exact:true}).fill("fixture-code");
  await transfer.getByRole("button",{name:"Decrypt and verify",exact:true}).click();
  await transfer.getByRole("button",{name:"Add servers",exact:true}).click();
  await transfer.getByRole("button",{name:"Done",exact:true}).click();
  await page.waitForFunction(()=>document.querySelector('#files-server')?.value==='recovered-origin');
  await english.locator(".driveTable").waitFor();
  if(await page.evaluate(()=>window.__files.config.servers.find(s=>s.id==='recovered-origin').jump_server_id!=='local-relay'))throw Error("Imported final key lost the working local relay route");
  if(await page.evaluate(()=>window.__files.config.selected_server_id!=='origin-a'))throw Error("Drive import changed active tunnel profile");
  if(await page.evaluate(()=>window.__files.config.servers.find(s=>s.id==='origin-a').key_path!=='fixture'))throw Error("Drive import overwrote original profile");

  if (errors.length) throw new Error(JSON.stringify(errors));
  return "PASS: Drive first, provisioning, Share setup, TTL, copy, offline revoke, removal, trash, restore, purge, versions, folders, search, moves, sorting, file transfer, keys, servers, pagination and themes";
}
