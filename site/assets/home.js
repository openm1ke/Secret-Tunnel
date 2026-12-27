(() => {
  const screens = {
    desktop: [
      ["home", "Обзор", "Выберите сервер и нажмите «Старт». Следите за маршрутом, скоростью и временем соединения.", "connection-screen", "desktop-connect.png", "desktop-overview-dark.webp"],
      ["apps", "Приложения", "Отметьте нужные программы и включите перехват. Список обновляется автоматически.", "applications", "desktop-apps.png", "desktop-applications-dark.webp"],
      ["folder", "Файлы", "Отправляйте папки и файлы на свой сервер. В Drive можно поставить очередь на паузу и продолжить позже.", "desktop-files", "desktop-files-light.webp", "desktop-files-dark.webp"],
      ["activity", "Диагностика", "Проверьте связь через прокси. Состояние SSH, перехвата приложений и DNS видно по отдельности.", "diagnostics", "desktop-privacy.webp", "desktop-privacy-dark.webp"],
    ],
    android: [
      ["home", "Обзор", "Видно, какой профиль подключён, сколько длится сеанс и сколько данных прошло через туннель.", "android-start", "android-home.png"],
      ["apps", "Приложения", "Найдите приложение по названию или имени пакета и выберите, как оно подключается к сети.", "android-apps", "android-apps.png"],
      ["server", "Серверы", "Добавьте сервер через мастер или импортируйте профиль с компьютера.", "profile-transfer", "android-servers.png"],
      ["sun", "Настройки", "Переключите тему и выберите акцентный цвет. Для оформления не нужно останавливать туннель.", "android-profile", "android-settings.png"],
    ],
    tv: [
      ["tv", "Обзор", "Перемещайтесь по меню стрелками пульта. Для приставок и телевизоров есть отдельный APK.", "android-tv", "android-tv-home.webp"],
      ["server", "Серверы", "Запустите мастер или добавьте профиль вручную. Рамка показывает выбранный пультом раздел.", "android-tv", "android-tv-servers.webp"],
      ["download", "Импорт профиля", "Сохраните файл профиля на флешку. Выберите «Импортировать» и нажмите OK на пульте.", "profile-transfer", "android-tv-import.webp"],
    ],
    ios: [
      ["home", "Первый запуск", "Версия для iPhone в разработке. Это снимок из симулятора, публичной сборки пока нет.", "ios", "ios-home.webp"],
      ["sun", "Оформление", "Выбор темы и акцентного цвета на iPhone. Интерфейс ещё может измениться.", "ios", "ios-settings.webp"],
    ],
  };
  const chooser = document.querySelector(".device-choice");
  const devices = [...chooser.querySelectorAll("button")];
  const topics = document.querySelector(".tour-topics");
  const product = document.getElementById("product");
  const frame = product.closest("figure");
  const body = document.querySelector(".tour-body");
  const description = document.createElement("p");
  description.className = "tour-description";
  body.append(description);
  const captions = { desktop: "Компьютер", android: "Android", ios: "iOS · В разработке", tv: "Android TV · Эмулятор" };
  const selected = { desktop: 0, android: 0, tv: 0, ios: 0 };
  let device = "desktop";

  function picture() {
    const [, title, , , day, night] = screens[device][selected[device]];
    const file = (night && document.documentElement.dataset.theme === "dark") ? night : day;
    const url = "assets/screens/" + file;
    if (product.getAttribute("src") === url) return;
    product.classList.remove("changed");
    product.onload = () => product.classList.add("changed");
    const [width, height] = { desktop: [1280, 800], android: [1080, 2400], tv: [1920, 1080], ios: [1179, 2556] }[device];
    product.width = width;
    product.height = height;
    product.src = url;
    product.closest("a").href = url;
    product.alt = captions[device] + " · " + title;
  }

  function show(index) {
    selected[device] = index;
    const [, title, copy, article] = screens[device][index];
    [...topics.children].forEach((item, i) => {
      if (item.matches("button")) item.setAttribute("aria-pressed", String(i === index));
    });
    description.textContent = copy;
    frame.querySelector("figcaption").textContent = [captions[device], title, "Демонстрационные данные"].join(" · ");
    document.getElementById("tour-help").href = "knowledge.html#" + article;
    picture();
  }

  function choose(platform) {
    device = platform;
    body.dataset.platform = platform;
    devices.forEach((tab) => tab.setAttribute("aria-pressed", String(tab.dataset.device === platform)));
    topics.replaceChildren(...screens[device].map(([icon, title, copy], i) => {
      const row = document.createElement("button");
      row.className = "tour-feature";
      row.innerHTML = `<span><svg class="icon" aria-hidden="true"><use href="assets/icons.svg#${icon}"/></svg>${title}</span><small>${copy}</small>`;
      row.type = "button";
      row.setAttribute("aria-controls", "product");
      row.addEventListener("click", () => show(i));
      return row;
    }));
    show(selected[device]);
  }
  devices.forEach((tab) => tab.addEventListener("click", () => choose(tab.dataset.device)));
  new MutationObserver(picture).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  chooser.hidden = false;
  choose(/Android/i.test(navigator.userAgent) ? "android" : "desktop");
})();

// A local illustration of per-app rules. No network, storage or real profile.
(() => {
  const demo = document.querySelector("#demo");
  const apps = [...demo.querySelectorAll("fieldset input")];
  const guard = demo.querySelector(".demo-guard input");
  const connection = demo.querySelector(".demo-connection");
  const toggle = connection.querySelector("button");
  const note = demo.querySelector('[role="status"]');
  let online = true;
  function show() {
    const picked = apps.filter(app => app.checked);
    const route = online ? "Через сервер" : guard.checked ? "Заблокировано" : "Возможен прямой выход";
    for (const app of apps) {
      const row = app.closest("label");
      row.querySelector("span").textContent = app.checked ? route : "Напрямую";
      row.classList.toggle("interrupted", !online && app.checked);
    }
    connection.querySelector("span").textContent = online ? "Сервер подключён" : "Связь прервана";
    toggle.textContent = online ? "Имитировать обрыв" : "Восстановить связь";
    note.textContent = !picked.length ? "Все приложения идут напрямую. Выберите хотя бы одно для примера."
      : picked.map(app => app.value).join(", ") + " — " + route.toLowerCase() + ". " +
        (online ? "В примере перехват работает." : guard.checked
          ? "В примере блокировка действует до восстановления связи."
          : "Без блокировки приложение может выйти в сеть мимо сервера.");
  }
  demo.addEventListener("change", show);
  toggle.addEventListener("click", () => { online = !online; show(); });
  demo.querySelector(".demo-reset").addEventListener("click", () => {
    for (const input of [...apps, guard]) input.checked = input.defaultChecked;
    online = true;
    show();
  });
  show();
  demo.hidden = false;
})();
