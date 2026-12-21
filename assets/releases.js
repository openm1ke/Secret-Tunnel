(() => {
  const repository = "openm1ke/Secret-Tunnel";
  const origin = "https://github.com/" + repository + "/releases";
  const list = document.getElementById("release-list");
  const archive = document.getElementById("release-archive");
  const categories = [
    ["mac", "macOS", /macos|darwin|\.dmg$/i],
    ["windows", "Windows", /windows|\.(exe|msi)$/i],
    ["android", "Android", /-android\.apk$/i],
    ["tv", "Android TV", /-android-tv\.apk$/i],
    ["server", "Сервер", /linux|server|agent/i],
    ["check", "Проверка файлов", /sha256sums/i],
    ["folder", "Другие файлы", /.*/],
  ];
  const labels = [
    [/\.dmg$/i, "Образ DMG"], [/macos.*\.zip$/i, "Архив ZIP"], [/setup\.exe$/i, "Установщик EXE"],
    [/portable.*\.zip$/i, "Переносной ZIP"], [/-android-tv\.apk$/i, "APK для ТВ"], [/\.apk$/i, "APK для телефона"],
    [/linux-x86_64\.tar\.gz$/i, "Linux x86_64"], [/^sha256sums\.txt\.sig$/i, "Подпись .sig"],
    [/^sha256sums\.txt$/i, "Суммы SHA-256"],
  ];
  const date = new Intl.DateTimeFormat("ru-RU", { day: "numeric", month: "long", year: "numeric" });
  const units = new Intl.NumberFormat("ru-RU", { maximumFractionDigits: 1 });
  const size = (n) => n >= 1048576 ? units.format(n / 1048576) + " МБ" : Math.max(1, Math.round(n / 1024)) + " КБ";
  function element(tag, value = "", css) {
    const node = document.createElement(tag);
    if (css) node.className = css;
    node.textContent = value;
    return node;
  }
  function files(release) {
    const groups = element("div", "", "packages");
    const assets = release.assets.filter((asset) => asset.state === "uploaded" && asset.size > 0);
    categories.forEach(([icon, platform], index) => {
      const group = assets.filter(({ name }) => categories.findIndex(([, , re]) => re.test(name)) === index);
      if (!group.length) return;
      const panel = element("section");
      panel.dataset.platform = icon;
      const heading = element("h3", platform);
      const symbol = element("span");
      symbol.innerHTML = `<svg class="icon" aria-hidden="true"><use href="assets/icons.svg#${icon}"/></svg>`;
      heading.prepend(symbol);
      panel.append(heading);
      const rank = (name) => labels.findIndex(([re]) => re.test(name));
      group.sort((a, b) => rank(a.name) - rank(b.name));
      for (const asset of group) {
        const label = labels.find(([re]) => re.test(asset.name))?.[1] || asset.name;
        const link = element("a", label);
        link.setAttribute("aria-label", [platform, label, size(asset.size)].join(", "));
        link.href = origin + "/download/" + encodeURIComponent(release.tag_name) + "/" + encodeURIComponent(asset.name);
        link.title = asset.name;
        link.append(element("small", size(asset.size)));
        panel.append(link);
      }
      groups.append(panel);
    });
    if (!groups.children.length) return element("p", "Файлы ещё загружаются.");
    return groups;
  }
  function show(releases) {
    const published = releases.filter((r) => !r.draft && r.published_at && Array.isArray(r.assets));
    published.sort((a, b) => Date.parse(b.published_at) - Date.parse(a.published_at));
    const latest = published.find((r) => !r.prerelease);
    if (!latest) document.getElementById("release-state").textContent = "Стабильных выпусков пока нет.";
    for (const release of published) {
      const current = release === latest;
      const entry = element(current ? "article" : "details", "", current ? "latest" : "past");
      entry.id = release.tag_name;
      const head = element(current ? "header" : "summary");
      const releaseLink = element("a", "Что нового ↗");
      releaseLink.href = origin + "/tag/" + encodeURIComponent(release.tag_name);
      head.append(element(current ? "h2" : "strong", release.tag_name));
      if (current || release.prerelease) head.append(element("span", current ? "Последняя версия" : "Пробная версия", "badge"));
      const time = element("time", date.format(new Date(release.published_at)));
      time.dateTime = release.published_at;
      head.append(time);
      entry.append(head);
      if (current) {
        head.append(releaseLink);
        entry.append(files(release));
        list.replaceChildren(entry);
      } else {
        const render = () => {
          if (entry.open && !entry.contains(releaseLink)) entry.append(files(release), releaseLink);
        };
        entry.addEventListener("toggle", render);
        archive.append(entry);
      }
    }
    function visit() {
      const target = document.getElementById(location.hash.slice(1));
      if (!target || (!target.matches(".past, .latest") && target.id !== "android-tv")) return;
      if (target.matches(".past")) target.open = true;
      const destination = target.id === "android-tv" ? list.querySelector('[data-platform="tv"]') || target : target;
      requestAnimationFrame(() => destination.scrollIntoView());
    }
    window.addEventListener("hashchange", visit);
    visit();
  }
  document.getElementById("release-state").textContent = "Получаем список версий…";
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 9000);
  fetch(`https://api.github.com/repos/${repository}/releases?per_page=30`, { signal: controller.signal })
    .then((response) => {
      if (!response.ok) throw new Error(String(response.status));
      return response.json();
    })
    .then(show)
    .catch(() => {
      const state = document.getElementById("release-state");
      if (state) state.textContent = "Не удалось получить список версий.";
    })
    .finally(() => clearTimeout(timeout));
})();
