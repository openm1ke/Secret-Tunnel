import { parseLink } from "./format.js";

let link;
const panel = document.querySelector("section");
const title = document.querySelector("h1");
const message = document.querySelector("#message");
const details = document.querySelector("dl");
const size = document.querySelector("#size");
const expiry = document.querySelector("#expiry");
const button = document.querySelector("button");
const save = document.querySelector("#save");
const progress = document.querySelector("progress");
const errors = {
  invalid: ["Откройте исходную ссылку", "Для скачивания нужен ключ из сообщения отправителя. После обновления страницы откройте ссылку заново."],
  unsafe: ["Нужна защищённая страница", "Откройте исходную HTTPS-ссылку в отдельной вкладке браузера."],
  unavailable: ["Файл недоступен", "Срок ссылки истёк или доступ закрыт. Попросите отправителя создать новую ссылку."],
  network: ["Не удалось скачать файл", "Проверьте соединение и попробуйте ещё раз."],
  damaged: ["Не удалось проверить файл", "Данные повреждены или ключ не подходит. Попросите отправителя создать новую ссылку."],
};
let worker;
let timer;

function formatSize(bytes) {
  const unit = bytes >= 1048576 ? 2 : bytes >= 1024 ? 1 : 0;
  return (bytes / (1024 ** unit)).toLocaleString("ru-RU", { maximumFractionDigits: 1 }) +
    " " + ["Б", "КиБ", "МиБ"][unit];
}

function show(state, heading, body) {
  panel.dataset.state = state;
  title.textContent = heading;
  message.textContent = body;
  button.hidden = state !== "start";
  progress.hidden = !["loading", "checking"].includes(state);
  details.hidden = state === "error";
  save.hidden = state !== "ready";
}

function stopWorker() {
  clearTimeout(timer);
  if (worker) {
    worker.onmessage = null;
    worker.onerror = null;
    worker.terminate();
  }
  worker = null;
}

function fail(reason) {
  stopWorker();
  show("error", ...errors[reason]);
  if (reason === "network") {
    button.hidden = false;
    button.textContent = "Повторить";
  } else {
    link = null;
  }
}

function receive({ data }) {
  if (data.state === "loading") {
    progress.value = data.bytes / link.bytes;
  } else if (data.state === "checking") {
    progress.removeAttribute("value");
    show("checking", "Проверяем файл", "Расшифровываем на этом устройстве.");
  } else if (data.state === "ready") {
    stopWorker();
    link = null;
    save.href = URL.createObjectURL(data.file);
    save.download = data.name;
    document.querySelector("#size-label").textContent = "Размер файла";
    size.textContent = formatSize(data.file.size);
    show("ready", data.name, "Файл расшифрован. Целостность данных подтверждена.");
    save.focus({ preventScroll: true });
  } else {
    fail(data.state);
  }
}

button.addEventListener("click", () => {
  if (!link || worker) return;
  progress.value = 0;
  show("loading", "Скачиваем файл", "Не закрывайте вкладку до окончания проверки.");
  try {
    worker = new Worker("/receive.js");
    worker.onmessage = receive;
    worker.onerror = () => fail("network");
    timer = setTimeout(() => fail("network"), 120_000);
    worker.postMessage(link);
  } catch {
    fail("network");
  }
});

function clearFile() {
  stopWorker();
  link = null;
  if (save.hasAttribute("href")) URL.revokeObjectURL(save.href);
  save.removeAttribute("href");
  save.removeAttribute("download");
  size.textContent = expiry.textContent = "";
}

function openLink() {
  clearFile();
  const trusted = location.protocol === "https:" && window.isSecureContext &&
    !location.search && location.pathname === "/" && window.top === window;
  link = parseLink(location.hash);
  history.replaceState(null, "", "/");
  if (!trusted) return fail("unsafe");
  if (!link) return fail("invalid");
  button.textContent = "Скачать и расшифровать";
  document.querySelector("#size-label").textContent = "К загрузке";
  size.textContent = formatSize(link.bytes);
  expiry.textContent = new Date(link.expiry * 1000).toLocaleString("ru-RU", {
    day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit",
  });
  show("start", "Вам отправили файл", "Имя файла появится после расшифровки в этом браузере.");
}

// Two links opened in a single tab can be a same-document navigation.
window.addEventListener("hashchange", openLink);
window.addEventListener("pagehide", () => {
  clearFile();
  fail("invalid");
});
openLink();
