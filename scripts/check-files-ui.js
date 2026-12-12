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
    window.__files = { jobs: [], objects: [], calls: [], key: false, first, second, folders, revision: 1 };
    const trash = {}, versions = {};
    const catalog = () => structuredClone({
      trash, versions, can_recycle: true,
      files: window.__files.objects, folders, revision: { bytes: 580, sha256: Array(32).fill(window.__files.revision) },
      reserved_bytes: 420000000, limit_bytes: 1073741824, can_upload: true,
    });
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 0, unregisterCallback: () => {},
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main" } },
      invoke: async (method, args) => {
        const fixture = window.__files;
        switch (method) {
          case "get_config": return config;
          case "tunnel_status": return {state:"stopped",server_id:"",ip:"",country_code:"",ssh_route:[],rx_total:0,tx_total:0,app_version:"0.3.50"};
          case "redirect_status": return {running:false,component_available:true,platform:"macos"};
          case "application_icons": return {};
          case "get_logs":
          case "session_history":
          case "speedtest_history":
          case "scan_installed_applications":
          case "traffic_history": return [];
          case "desktop_files_available": return true;
          case "files_key":
            if (args.create) fixture.key = true;
            return fixture.key;
          case "download_jobs": {
            const command = args.command;
            fixture.calls.push([args.serverId, command.op, command.id ?? null]);
            if (command.op === "snapshot") return {
              version: 1, jobs: fixture.jobs, worker_running: args.serverId === "origin-a",
              staging_reserved_bytes: fixture.jobs.length * 100, staging_limit_bytes: 5000,
            };
            if (command.op === "enqueue") fixture.jobs.push({
              id: command.id, state: "queued", received_bytes: 0, max_bytes: command.max_bytes,
              fault: null, object_id: null,
            });
            if (command.op === "forget") fixture.jobs = fixture.jobs.filter(job => job.id !== command.id);
            return {};
          }
          case "drive_page": {
            fixture.calls.push([args.serverId, "page"]);
            return catalog();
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
  const add = panel.getByRole("button", { name: "Добавить загрузку" });
  if (await add.isEnabled()) throw new Error("Download allowed without the file key");
  await panel.getByRole("button", { name: "Создать ключ файлов" }).click();
  await panel.getByLabel("HTTPS-ссылка").fill("https://files.example/manual.pdf?token=fixture-only");
  await add.click();
  await panel.getByText("В очереди", { exact: false }).waitFor();
  await page.evaluate(() => {
    const state = window.__files;
    state.jobs[0] = { ...state.jobs[0], state: "ready", received_bytes: 149, object_id: state.first };
    state.objects = [{ id: state.first, bytes: 190, original_bytes: 149, uploaded_at: 1797028100 }, { id: state.second, bytes: 259 },
      ...[["Берег.jpg", "jpeg", 2458310], ["Данные.xlsx", "zip", 83753], ["Запись.mp3", "mp3", 3900000],
        ["Обзор.mp4", "mp4", 251876041], ["Презентация.pptx", "zip", 5438025], ["Проект.zip", "zip", 59822547],
        ["Руководство.bin", "pdf", 14577]].map(([name, signature, bytes], index) => ({
          id: crypto.randomUUID(), name, signature, bytes: bytes + 4000, original_bytes: bytes, uploaded_at: 1797030000 - 7200 * index,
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
  await page.locator(".logTitle").click();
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
  const upload = panel.getByRole("button", { name: "Отправить файл" });
  await button("Медиа").click();
  await upload.click();
  await panel.getByRole("button", { name: "Пауза" }).click();
  await panel.getByText("Отправка приостановлена", { exact: false }).waitFor();
  await panel.getByRole("button", { name: "Продолжить" }).click();
  await panel.getByText("Файл сохранён в Drive.").waitFor();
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
  await panel.getByRole("button", { name: "Отменить отправку" }).click();
  await panel.getByText("Отправка отменена.").waitFor();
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
  await panel.getByText("Воркер остановлен").waitFor();
  await page.evaluate(() => {
    localStorage.setItem("secret-tunnel.appearance", "dark");
    localStorage.setItem("secret-tunnel.language", "en");
  });
  await page.reload();
  await page.evaluate(() => {
    const state = window.__files;
    state.key = true;
    state.folders.documents.name = "Documents";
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
  await english.getByRole("heading", { name: "Downloads" }).waitFor();
  const overflow = await english.evaluate(element => element.scrollWidth > element.clientWidth + 1);
  if (overflow || errors.length) throw new Error(JSON.stringify({ overflow, errors }));
  await page.screenshot({ path: "output/playwright/files-download-dark.png" });
  await page.locator(".logTitle").click();
  await english.getByRole("button", {name: "Drive", exact: true}).click();
  await english.getByRole("button", {name: "Upload file"}).waitFor();
  await english.locator(".driveTable").waitFor();
  if (await english.evaluate(element => element.scrollWidth > element.clientWidth + 1)) throw new Error("Drive overflow");
  await page.screenshot({ path: "output/playwright/files-drive-dark.png" });
  await english.getByRole("button", {name: "Show more"}).click();
  await english.getByText("Резюме.txt", {exact: true}).waitFor();
  if (errors.length) throw new Error(JSON.stringify(errors));
  return "PASS: Drive trash, restore, purge, version history, save old version, folders, search, moves, rename, types, sorting, upload, download, keys, server selection, pagination and themes";
}
