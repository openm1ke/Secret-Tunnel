async page => {
  const base = page.url();
  const errors = [];
  page.setDefaultTimeout(5000);
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("response", (response) => {
    if (response.url().startsWith(base) && response.status() >= 400) errors.push(response.url());
  });
  const check = (status, context) => {
    if (!status) throw new Error(context + " at " + page.url());
  };
  const goto = async (path) => { await page.goto(base + path); };
  const resize = (width) => page.setViewportSize({ width, height: 850 });
  const fit = async (context) => {
    const overflow = await page.evaluate(async () => {
      await document.fonts.ready;
      return document.documentElement.scrollWidth - window.innerWidth;
    });
    check(overflow <= 1, context + " overflows by " + overflow);
  };
  const api = "https://api.github.com/repos/openm1ke/Secret-Tunnel/releases?*";
  const release = (tag_name, day, prerelease = false) => ({
    tag_name, prerelease, published_at: "2026-02-0" + day + "T12:00:00Z",
    assets: ["client-android.apk", "client-android-tv.apk", "client-windows-x64-setup.exe",
      "client-macos-universal.dmg", "agent-linux-x86_64.tar.gz", "SHA256SUMS.txt.sig", "SHA256SUMS.txt"]
      .map((name) => ({ name, state: "uploaded", size: 54000 })),
  });
  await page.route(api, (route) => route.fulfill({
    json: [release("v3-preview", 3, true), release("v1", 1), release("v2", 2)],
  }));
  const paths = ["", "guide.html", "knowledge.html", "releases.html"];
  const anchors = {};
  const links = new Set();
  for (const path of paths) {
    await goto(path);
    await page.evaluate(() => Promise.all([...document.querySelectorAll("img[src]")].map((image) => {
      image.loading = "eager";
      return image.decode();
    })));
    const info = await page.evaluate(() => ({
      ids: [...document.querySelectorAll("[id]")].map((node) => node.id),
      links: [...document.links].filter((link) => link.origin === location.origin).map((link) => link.href),
      images: [...document.querySelectorAll("main img")].map((img) => img.getAttribute("alt")),
    }));
    check(info.ids.length === new Set(info.ids).size, "Duplicate IDs");
    check(info.images.every((alt) => alt !== null), "Image needs alt");
    anchors[base + path] = info.ids;
    info.links.forEach((url) => links.add(url));
    for (const width of [320, 390, 768, 1024, 1440]) {
      await resize(width);
      await fit(path + " / " + width);
    }
  }
  for (const link of links) {
    const url = new URL(link);
    const file = url.origin + url.pathname;
    check(file in anchors || file === base + "setup-for-ai.md" || file.startsWith(base + "assets/"), "Missing page " + file);
    if (url.hash) check(anchors[file]?.includes(url.hash.slice(1)), "Missing anchor " + link);
  }
  check((await page.request.get(base + "setup-for-ai.md")).ok(), "Published setup guide");
  await goto("");
  await page.locator("#appearance").selectOption("dark");
  check(await page.locator("html").getAttribute("data-theme") === "dark", "Theme");
  const demo = page.locator("#demo");
  const demoToggle = demo.locator(".demo-connection button");
  const guard = demo.locator(".demo-guard input");
  const routes = () => demo.locator("fieldset span").allTextContents();
  await demo.waitFor();
  check((await routes()).join("/") === "Через сервер/Напрямую/Через сервер", "Initial routes");
  await demoToggle.click();
  check((await routes()).join("/") === "Заблокировано/Напрямую/Заблокировано", "Blocked demo traffic");
  await guard.uncheck();
  await resize(320);
  await fit("Demo connection loss");
  check((await routes())[0] === "Возможен прямой выход", "Missing direct traffic warning");
  await demo.locator("fieldset input").nth(1).check();
  await guard.check();
  check((await routes()).every(value => value === "Заблокировано"), "Demo selection ignored");
  await demoToggle.click();
  check((await routes()).every(value => value === "Через сервер"), "Demo recovery");
  await demo.locator(".demo-reset").click();
  check((await routes())[1] === "Напрямую" && await guard.isChecked(), "Demo reset");
  await resize(1280);
  await page.locator("#trust").waitFor();
  await demo.screenshot({path:"output/playwright/route-demo.png"});
  let screens = 0;
  for (const device of await page.locator("[data-device]").all()) {
    await device.click();
    for (const tab of await page.locator("button.tour-feature").all()) {
      await tab.click();
      const image = page.locator("#product");
      await image.evaluate((img) => img.decode());
      check(await image.evaluate((img) => img.parentElement.href === img.src && !!img.alt), "Preview link");
      screens++;
    }
  }
  await resize(390);
  await page.locator('[data-device="desktop"]').click();
  await page.locator(".expand").click();
  check(await page.locator("dialog").isVisible(), "Preview");
  const photo = page.locator("dialog img");
  await photo.evaluate((img) => img.decode());
  check(await photo.evaluate((img) => img.width < window.innerWidth), "Photo fits the mobile viewport");
  await page.locator(".magnify").press("Enter");
  check(await photo.evaluate((img) => img.width === img.naturalWidth), "Full-size preview");
  check(await page.locator(".viewport").evaluate((el) => el === document.activeElement), "Keyboard panning");
  await photo.click();
  check(await photo.evaluate((img) => img.width < window.innerWidth), "Fit preview again");
  await page.keyboard.press("Escape");
  check(!await page.locator("dialog").isVisible(), "Escape closes viewer");
  await resize(390);
  await page.locator(".menu").click();
  await page.locator('#nav a[href="knowledge.html"]').click();
  check(await page.locator("html").getAttribute("data-theme") === "dark", "Theme persistence");
  const entries = await page.locator("article.doc").count();
  check(entries > 0 && await page.locator(".categories a").count() === entries, "Every article has an index entry");
  await page.keyboard.press("/");
  const search = page.locator("#kb-search");
  check(await search.evaluate((e) => e === document.activeElement), "Search shortcut");
  await search.fill("AGENT_MISSING");
  await page.locator(".matches mark").first().waitFor();
  await page.locator('.matches a[href="#agent"]').click();
  await page.locator("#agent").waitFor();
  await page.reload();
  await page.locator("#agent").waitFor();
  await page.locator(".back-link").click();
  await page.locator(".matches").waitFor();
  check(await search.inputValue() === "AGENT_MISSING", "Return to search results");
  await search.fill("  (  [a-z]  <img>  ");
  check(await page.locator(".empty-search").isVisible(), "No results");
  await search.press("Escape");
  check(await page.locator(".categories a").count() === entries, "Reset search");
  await goto("knowledge.html#keys");
  const code = page.locator("#keys pre").first();
  await code.waitFor();
  check(await code.getAttribute("tabindex") === "0", "Keyboard scroll in code block");
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", {
    value: { writeText: async (value) => { window.copied = value; } },
  }));
  await page.locator("#keys .copy").first().click();
  check(await page.evaluate(() => window.copied) === await code.innerText(), "Copy exact command");
  await page.locator("#appearance").selectOption("light");
  await goto("guide.html#add-server");
  for (const os of ["win", "mac", "linux"]) {
    await page.locator('[data-set-os="' + os + '"]').click();
    check(await page.locator("#add-server .shot:visible").count() === 1, "Platform screenshot " + os);
    await fit("Guide / " + os);
  }
  const pins = await page.evaluate(() => [...document.querySelectorAll(".shot[data-pins]")].every((shot) => {
    let list = shot.nextElementSibling;
    while (list?.matches(".shot")) list = list.nextElementSibling;
    return list?.matches(".legend") && list.children.length === shot.querySelectorAll(".pin").length;
  }));
  check(pins, "Check screenshot annotations");
  await page.locator("#command-options summary").click();
  await page.fill("#v-ip", "198.51.100.15");
  await page.fill("#v-login", "demo");
  check(await page.locator("#login .cmd").innerText() === "ssh demo@198.51.100.15", "Server substitution");
  check(await page.locator(".nonroot").isVisible(), "Non-root commands");
  await page.fill("#v-ip", "2001:db8::5");
  check(await page.locator("#login .cmd").innerText() === "ssh demo@2001:db8::5", "IPv6 for SSH");
  check(await page.locator("#agent details pre").first().textContent().then((text) => text.includes("tunnel@[2001:db8::5]:")), "IPv6 for scp");
  await page.fill("#v-ip", "https://example.test");
  check(await page.locator("#login .copy").isDisabled(), "Invalid input");
  await page.reload();
  check(await page.inputValue("#v-ip") === "" && !await page.locator(".nonroot").isVisible(), "Local inputs only");
  await goto("releases.html#v1");
  await page.locator(".latest").waitFor();
  check(await page.locator(".latest").getAttribute("id") === "v2", "Stable release before preview");
  check(await page.locator(".latest .packages a").count() === 7, "Release assets");
  await page.locator("#v1 .packages").waitFor();
  await goto("releases.html#android-tv");
  await page.locator('.latest [data-platform="tv"] a').waitFor();
  check(await page.locator('.latest [data-platform="tv"] a').getAttribute("href").then((url) => url.endsWith("/v2/client-android-tv.apk")), "TV package");
  await page.unroute(api);
  await page.route(api, (route) => route.fulfill({ status: 429 }));
  await page.reload();
  await page.getByText("Не удалось получить список версий.").waitFor();
  check(await page.locator('#release-list a[href$="/releases/latest"]').isVisible(), "GitHub fallback");
  check(!errors.length, errors.join("\n"));
  return { pages: paths.length, entries, screens, links: links.size };
}
