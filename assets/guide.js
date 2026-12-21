(() => {
  const body = document.body;
  const store = {
    get(key) { try { return localStorage.getItem(key); } catch { return null; } },
    set(key, value) { try { localStorage.setItem(key, value); } catch {} },
  };

  // Which computer: remembered, otherwise guessed from the browser.
  const guess = () => {
    const ua = navigator.userAgent;
    if (/Windows/i.test(ua)) return "win";
    if (/Linux|X11/i.test(ua) && !/Android/i.test(ua)) return "linux";
    return "mac";
  };
  const keyPath = { mac: "/Users/user/.ssh/secret-tunnel", linux: "/home/user/.ssh/secret-tunnel", win: "C:\\Users\\user\\.ssh\\secret-tunnel" };
  const setOs = (os) => {
    body.dataset.os = os;
    document.querySelectorAll("[data-set-os]").forEach((button) => button.setAttribute("aria-pressed", String(button.dataset.setOs === os)));
    document.querySelectorAll(".keypath").forEach((el) => { el.textContent = keyPath[os]; });
    store.set("guide.os", os);
  };
  document.querySelectorAll("[data-set-os]").forEach((button) => button.addEventListener("click", () => setOs(button.dataset.setOs)));
  setOs(["mac", "win", "linux"].includes(store.get("guide.os")) ? store.get("guide.os") : guess());

  // The server address and login go into every command. They stay in this tab.
  const ipInput = document.getElementById("v-ip");
  const loginInput = document.getElementById("v-login");
  const invalidMessage = document.getElementById("command-error");
  const options = document.getElementById("command-options");
  function validHost(value) {
    if (!value) return true;
    if (/^[0-9.]+$/.test(value)) {
      const parts = value.split(".");
      return parts.length === 4 && parts.every((part) => /^(0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255);
    }
    if (value.includes(":")) {
      if (!/^[a-f0-9:.]+$/i.test(value)) return false;
      try { return Boolean(new URL("http://[" + value + "]/").hostname); } catch { return false; }
    }
    return value.length <= 253 && value.split(".").every((part) => /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/i.test(part));
  }
  function apply() {
    const host = ipInput.value.trim().replace(/^\[([a-f0-9:.]+)\]$/i, "$1");
    const user = loginInput.value.trim();
    const hostValid = validHost(host);
    const userValid = !user || /^[a-z_][a-z0-9_.-]*$/i.test(user);
    const ip = host && hostValid ? host : "203.0.113.10";
    const login = user && userValid ? user : "root";
    document.querySelectorAll(".v-ip").forEach((el) => {
      const scp = el.closest(".cmd")?.textContent.startsWith("scp ");
      el.textContent = scp && ip.includes(":") ? "[" + ip + "]" : ip;
    });
    document.querySelectorAll(".v-login").forEach((el) => { el.textContent = login; });
    document.querySelectorAll(".v-akeys").forEach((el) => {
      el.textContent = login === "root" ? "/root/.ssh/authorized_keys" : "/home/" + login + "/.ssh/authorized_keys";
    });
    body.dataset.login = login === "root" ? "root" : "other";
    ipInput.setAttribute("aria-invalid", String(!hostValid));
    loginInput.setAttribute("aria-invalid", String(!userValid));
    invalidMessage.hidden = hostValid && userValid;
    invalidMessage.textContent = !hostValid ? "Введите IP-адрес или имя сервера без протокола и порта."
      : !userValid ? "Проверьте имя пользователя. Пробелы и символ @ здесь не нужны." : "";
    document.querySelectorAll(".cmdbox").forEach((box) => {
      const depends = box.querySelector(".v-ip, .v-login, .v-akeys");
      const button = box.querySelector(".copy");
      button.disabled = !!depends && !invalidMessage.hidden;
      button.title = button.disabled ? "Исправьте данные для команд" : "";
    });
  }
  ipInput.addEventListener("input", apply);
  loginInput.addEventListener("input", apply);

  apply();

  // Numbered marks on screenshots, matched to the list under each one.
  document.querySelectorAll("figure.shot[data-pins]").forEach((figure) => {
    // A macOS screenshot and its Windows variant share the same instructions.
    let next = figure.nextElementSibling;
    while (next?.matches("figure.shot")) next = next.nextElementSibling;
    const legend = next?.matches("ol.legend") ? next : null;
    const items = legend ? [...legend.children] : [];
    figure.dataset.pins.split(";").forEach((pair, index) => {
      const [x, y] = pair.split(",").map(Number);
      const pin = document.createElement("span");
      pin.className = "pin";
      pin.textContent = String(index + 1);
      pin.style.left = `${x}%`;
      pin.style.top = `${y}%`;
      pin.setAttribute("aria-hidden", "true");
      figure.append(pin);
      const item = items[index];
      if (item) {
        const on = () => { pin.classList.add("hot"); item.classList.add("hot"); };
        const off = () => { pin.classList.remove("hot"); item.classList.remove("hot"); };
        item.addEventListener("mouseenter", on);
        item.addEventListener("mouseleave", off);
      }
    });
  });

  const compact = matchMedia("(max-width: 840px)");
  const contents = document.querySelector(".guide .contents");
  const toc = contents.querySelector(".toc");
  const links = new Map([...toc.querySelectorAll("a")].map((a) => [a.hash.slice(1), a]));
  const steps = [...document.querySelectorAll("article.doc[id]")];
  const resize = () => { contents.open = !compact.matches; };
  compact.addEventListener("change", resize);
  resize();
  toc.addEventListener("click", (event) => {
    if (compact.matches && event.target.closest("a")) contents.open = false;
  });
  function revealOptions() {
    if (location.hash !== "#command-options") return;
    options.open = true;
    ipInput.focus();
  }
  window.addEventListener("hashchange", revealOptions);
  document.querySelector('a[href="#command-options"]').addEventListener("click", () => { options.open = true; });
  revealOptions();

  let previous;
  let queued = false;
  const update = () => {
    queued = false;
    const cursor = document.querySelector(".top").offsetHeight + 68;
    const section = steps.findLast((step) => step.getBoundingClientRect().top <= cursor) || steps[0];
    const current = links.get(section.id);
    if (!current || previous === current) return;
    previous?.removeAttribute("aria-current");
    current.setAttribute("aria-current", "location");
    previous = current;
    if (contents.open && !compact.matches) {
      const aside = contents.parentElement;
      const rect = current.getBoundingClientRect();
      const bounds = aside.getBoundingClientRect();
      if (rect.top < bounds.top || rect.bottom > bounds.bottom) {
        aside.scrollTop += rect.top - bounds.top - bounds.height * .4;
      }
    }
  };
  function schedule() {
    if (queued) return;
    queued = true;
    requestAnimationFrame(update);
  }
  window.addEventListener("scroll", schedule, { passive: true });
  window.addEventListener("resize", schedule);
  window.addEventListener("load", schedule);
  schedule();
})();
