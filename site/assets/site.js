(() => {
  const menu = document.querySelector(".menu");
  const nav = document.getElementById("nav");
  const narrow = matchMedia("(max-width: 940px)");
  function showMenu(open) {
    menu.setAttribute("aria-expanded", String(open));
    nav.classList.toggle("open", open);
  }
  menu.addEventListener("click", () => showMenu(!nav.classList.contains("open")));
  document.addEventListener("click", (event) => {
    if (!menu.contains(event.target) && (!nav.contains(event.target) || event.target.closest("a"))) showMenu(false);
  });
  document.addEventListener("focusin", (event) => {
    if (!nav.contains(event.target) && !menu.contains(event.target)) showMenu(false);
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && nav.classList.contains("open")) {
      showMenu(false);
      menu.focus();
    }
  });
  narrow.addEventListener("change", () => showMenu(false));

  document.querySelectorAll(".doc pre > code").forEach((code) => {
    const pre = code.parentElement;
    // Long shell commands must be scrollable by keyboard, including in WebKit.
    pre.tabIndex = 0;
    const button = document.createElement("button");
    button.type = "button";
    button.className = "copy";
    button.textContent = "Копировать";
    button.setAttribute("aria-live", "polite");
    let timer;
    button.addEventListener("click", async () => {
      const text = code.innerText.replace(/\n+$/, "");
      let copied = false;
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch {
        const range = document.createRange();
        range.selectNodeContents(code);
        const selection = window.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
        try { copied = document.execCommand("copy"); } catch { /* Leave the selection ready for manual copy. */ }
      }
      button.textContent = copied ? "Скопировано" : "Выделено";
      button.classList.toggle("done", copied);
      clearTimeout(timer);
      timer = setTimeout(() => { button.textContent = "Копировать"; button.classList.remove("done"); }, 1650);
    });
    const box = document.createElement("div");
    box.className = "cmdbox";
    if (pre.dataset.os) { box.dataset.os = pre.dataset.os; pre.removeAttribute("data-os"); }
    pre.replaceWith(box);
    box.append(pre, button);
  });

  document.querySelectorAll("figure.shot img").forEach((image) => {
    if (image.closest("a")) return;
    const link = document.createElement("a");
    link.className = "expand";
    link.href = image.getAttribute("src");
    link.title = "Увеличить снимок";
    image.replaceWith(link);
    link.append(image);
  });
  if (!("HTMLDialogElement" in window) || !document.querySelector(".expand")) return;

  // Keep the original URL accessible for saving or inspecting small type.
  const viewer = document.createElement("dialog");
  viewer.className = "viewer";
  viewer.setAttribute("aria-labelledby", "viewer-title");
  viewer.innerHTML = `<header>
    <button class="icon-button" aria-label="Закрыть" autofocus><svg class="icon" aria-hidden="true"><use href="assets/icons.svg#close"/></svg></button>
    <span id="viewer-title"></span>
    <button class="icon-button magnify" title="Увеличить" aria-label="Увеличить" aria-pressed="false"><svg class="icon" aria-hidden="true"><use href="assets/icons.svg#zoom"/></svg></button>
    <a class="icon-button" target="_blank" rel="noopener" title="Открыть оригинал" aria-label="Открыть оригинал в новой вкладке"><svg class="icon" aria-hidden="true"><use href="assets/icons.svg#external"/></svg></a>
  </header><div class="viewport" tabindex="0"><img alt=""></div>`;
  document.body.append(viewer);
  const viewport = viewer.querySelector(".viewport");
  const photo = viewer.querySelector("img");
  const magnify = viewer.querySelector(".magnify");
  function adjustZoom() {
    const fits = photo.naturalWidth <= viewport.clientWidth && photo.naturalHeight <= viewport.clientHeight;
    magnify.hidden = fits;
    viewport.tabIndex = fits ? -1 : 0;
    photo.style.cursor = fits ? "auto" : viewport.classList.contains("enlarged") ? "zoom-out" : "zoom-in";
  }
  function toggleZoom(event) {
    if (magnify.hidden) return;
    const rect = photo.getBoundingClientRect();
    const x = event.target === photo ? (event.clientX - rect.left) / rect.width : .5;
    const y = event.target === photo ? (event.clientY - rect.top) / rect.height : .5;
    const enlarged = viewport.classList.toggle("enlarged");
    magnify.setAttribute("aria-pressed", String(enlarged));
    magnify.title = enlarged ? "Вписать в окно" : "Увеличить";
    if (enlarged) {
      viewport.scrollLeft = photo.clientWidth * x - viewport.clientWidth / 2;
      viewport.scrollTop = photo.clientHeight * y - viewport.clientHeight / 2;
      viewport.focus({ preventScroll: true });
    }
    adjustZoom();
  }
  photo.addEventListener("load", adjustZoom);
  photo.addEventListener("click", toggleZoom);
  magnify.addEventListener("click", toggleZoom);
  window.addEventListener("resize", () => { if (viewer.open) adjustZoom(); });
  viewer.querySelector("[autofocus]").addEventListener("click", () => viewer.close());
  viewer.addEventListener("click", (event) => {
    if (event.target === viewer || event.target === viewport) viewer.close();
  });
  window.addEventListener("hashchange", () => viewer.close());
  document.addEventListener("click", (event) => {
    const link = event.target.closest("a.expand");
    if (!link || event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    viewer.querySelector("#viewer-title").textContent = link.querySelector("img").alt;
    viewport.classList.remove("enlarged");
    magnify.setAttribute("aria-pressed", "false");
    magnify.title = "Увеличить";
    photo.src = link.href;
    viewer.querySelector("a").href = link.href;
    viewer.showModal();
    adjustZoom();
  });
})();
