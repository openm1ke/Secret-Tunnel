async (page) => {
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.setDefaultTimeout(10000);
  await page.addInitScript(() => {
    if (window.top !== window) return;
    localStorage.setItem("secret-tunnel.language", "ru");
    localStorage.setItem("secret-tunnel.appearance", "dark");
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    const config = {
      selected_server_id: "a",
      selected_proxy_id: "p",
      servers: [
        {
          id: "a",
          name: "Ubuntu QA",
          host: "203.0.113.1",
          port: 22,
          user: "demo",
          key_path: "fixture",
        },
        {
          id: "b",
          name: "Other QA",
          host: "198.51.100.1",
          port: 22,
          user: "demo",
          key_path: "fixture",
        },
      ],
      proxies: [{ id: "p", name: "Local", host: "127.0.0.1", port: 1080 }],
      settings: {
        ssh_engine: "embedded",
        redirect_processes: [],
        domain_rules: [],
        check_updates: false,
      },
    };
    const state = (window.__terminal = {
      calls: [],
      id: "",
      output: new TextEncoder().encode(
        '\x1b[31mПривет 🌍\x1b[0m\r\n\x1b]52;c;c2VjcmV0\x07<img src=x onerror="window.__pwned=true">\r\n',
      ),
      offset: 0,
      phase: "closed",
    });
    window.__TAURI_INTERNALS__ = {
      metadata: {
        currentWindow: { label: "main" },
        currentWebview: { label: "main" },
      },
      transformCallback: () => 0,
      unregisterCallback: () => {},
      invoke: async (method, args) => {
        if (method === "get_config") return config;
        if (method === "tunnel_status")
          return {
            state: "stopped",
            server_id: "",
            ip: "",
            country_code: "",
            ssh_route: [],
            app_version: "0.3.54",
          };
        if (method === "redirect_status")
          return {
            running: false,
            component_available: true,
            platform: "macos",
          };
        if (method === "terminal_viewer_url")
          return location.origin + "/terminal/index.html";
        if (method === "terminal_api") {
          const call = JSON.parse(args.request);
          if (call.version !== 1) throw Error("wrong terminal API version");
          const r = call.action.op === "open" ? call.action : call.action.request;
          state.calls.push(r);
          if (r.op === "open") {state.id=r.id;state.phase="ready";}
          if (r.op === "close") state.phase="closed";
          let data="",next=state.offset;
          if (r.op === "poll") {
            state.offset=r.ack;
            const bytes=state.output.subarray(r.ack,r.ack+3);
            data=btoa(Array.from(bytes,b=>String.fromCharCode(b)).join(""));next=r.ack+bytes.length;
          }
          return JSON.stringify({version:1,status:"ok",value:{id:r.id,phase:r.op==="open"?"connecting":state.phase,data,next,pending:next<state.output.length,exit_code:null,reason:null,failure:null}});
        }
        if (method === "desktop_files_available") return true;
        if (method === "application_icons") return {};
        if (
          [
            "get_logs",
            "traffic_history",
            "session_history",
            "speedtest_history",
            "scan_installed_applications",
          ].includes(method)
        )
          return [];
        return null;
      },
    };
  });
  let blockRenderer = true;
  await page.route("**/terminal/terminal.js", async (route) => {
    if (blockRenderer) await route.abort();
    else await route.continue();
  });
  await page.goto(new URL("/", page.url()).href);
  await page.getByRole("button",{name:"Серверы",exact:true}).click();
  await page
    .locator(".workspaceToolsNav")
    .getByRole("button", { name: "SSH-терминал", exact: true })
    .click();
  const panel = page.locator(".terminalPanel");
  if (!(await panel.getByRole("button", { name: "Подключить", exact: true }).isDisabled()))
    throw Error("SSH started before the renderer was ready");
  const retry = panel.getByRole("button", { name: "Перезагрузить экран терминала", exact: true });
  await retry.waitFor({ timeout: 15000 });
  blockRenderer = false;
  await retry.click();
  await panel.getByRole("button", { name: "Подключить", exact: true }).click();
  if (await retry.isVisible()) throw Error("Renderer error survived successful reload");
  await panel
    .getByRole("status")
    .getByText("Подключено", { exact: true })
    .waitFor();
  if (!(await panel.getByRole("combobox").isDisabled()))
    throw Error("Live profile is editable");
  await page.waitForFunction(
    () => window.__terminal.offset === window.__terminal.output.length,
  );
  if (
    await page.evaluate(
      () =>
        window.__pwned !== undefined ||
        document.querySelector(".terminalScreen img") !== null,
    )
  )
    throw Error("Remote HTML executed");
  const screen = panel.frameLocator("iframe").locator(".terminalScreen");
  for (const [width, height] of [[819, 576], [1280, 800]]) {
    await page.setViewportSize({ width, height });
    const bounded = await screen.evaluate(el => {
      const row = document.querySelector(".terminalKeys").getBoundingClientRect();
      return el.getBoundingClientRect().bottom <= row.top + 1 && row.bottom <= innerHeight + 1
        && [...document.querySelectorAll(".terminalKeys button")].every(button => button.getBoundingClientRect().right <= innerWidth);
    });
    if (!bounded) throw Error("Terminal overlaps its keyboard at " + width);
  }
  await panel.frameLocator("iframe").locator("textarea").focus();
  await page.keyboard.type("pwd");
  await page.keyboard.press("Enter");
  await panel
    .frameLocator("iframe")
    .getByRole("button", { name: "Ctrl C", exact: true })
    .click();
  await page.waitForFunction(() =>
    window.__terminal.calls.some(
      (c) => c.op === "input" && atob(c.data) === "\x03",
    ),
  );
  const input = await page.evaluate(() =>
    window.__terminal.calls
      .filter((c) => c.op === "input")
      .map((c) => atob(c.data))
      .join(""),
  );
  if (!input.includes("pwd\r")) throw Error("Keyboard input not transmitted");
  await panel
    .frameLocator("iframe")
    .locator("textarea")
    .evaluate((el) =>
      el.dispatchEvent(
        new ClipboardEvent("paste", {
          bubbles: true,
          clipboardData: (() => {
            const d = new DataTransfer();
            d.setData("text/plain", "echo first\necho second");
            return d;
          })(),
        }),
      ),
    );
  await panel.getByRole("dialog").waitFor();
  if (!(await panel.getByRole("button", { name: "Отмена", exact: true }).evaluate(el => el === document.activeElement)))
    throw Error("Multiline paste should default to cancellation");
  await panel.getByRole("button", { name: "Отмена", exact: true }).click();
  if (
    await page.evaluate(() =>
      window.__terminal.calls
        .filter((c) => c.op === "input")
        .some((c) => atob(c.data).includes("echo first")),
    )
  )
    throw Error("Unconfirmed multiline paste escaped");
  await page.screenshot({ path: "output/playwright/ssh-terminal-desktop.png" });
  await page
    .locator(".workspaceToolsNav")
    .getByRole("button", { name: "Монитор сервера", exact: true })
    .click();
  await page
    .locator(".workspaceToolsNav")
    .getByRole("button", { name: "SSH-терминал", exact: true })
    .click();
  if (
    (await page.evaluate(
      () => window.__terminal.calls.filter((c) => c.op === "open").length,
    )) !== 1
  )
    throw Error("Tab navigation reconnected shell");
  await panel.getByRole("button", { name: "Отключить", exact: true }).click();
  if (await panel.getByRole("combobox").isDisabled())
    throw Error("Profile remained locked");
  if (errors.length) throw Error(errors.join("\n"));
  return (
    "PASS: renderer failure/reload; " +
    JSON.stringify({
      ok: true,
      checks: [
        "real xterm offline renderer",
        "fragmented UTF-8 ACK flow",
        "keyboard and Ctrl+C",
        "multiline paste consent",
        "untrusted HTML and OSC52",
        "session retained across tabs",
        "explicit close",
      ],
    })
  );
}
