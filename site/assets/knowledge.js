(() => {
  const directory = document.querySelector(".directory");
  const topics = document.getElementById("kb-topics");
  const reader = document.querySelector(".reader");
  const chapter = document.querySelector(".chapter");
  const contents = chapter.querySelector(".contents");
  const back = chapter.querySelector(".back-link");
  const search = document.getElementById("kb-search");
  const count = document.getElementById("kb-count");
  const empty = document.querySelector(".empty-search");
  const compact = matchMedia("(max-width: 840px)");
  const defaultTitle = document.title;
  const normalize = (s) => s.toLowerCase().replaceAll("ё", "е");
  const groups = [];
  const articles = new Map();

  // Article headings are shared with the offline manual. Keep the index in sync.
  for (const node of reader.children) {
    if (node.matches(".part")) {
      groups.push({ title: node.textContent, icon: node.dataset.icon, entries: [] });
      node.hidden = true;
    } else if (node.matches("article.doc")) {
      const group = groups.at(-1);
      const title = node.querySelector("h2").textContent;
      const keywords = normalize(node.dataset.keywords || "");
      const body = [...node.querySelectorAll("p, li, tr, summary, h3, pre")].map((p) => {
        const text = p.matches("tr") ? [...p.cells].map((cell) => cell.textContent).join(" — ") : p.textContent;
        return text.trim().replace(/\s+/g, " ");
      });
      const entry = { group, node, id: node.id, title, keywords, body, text: normalize([title, keywords, ...body].join(" ")) };
      group.entries.push(entry);
      articles.set(node.id, entry);
      node.hidden = true;
      node.tabIndex = -1;
    }
  }

  function linkTo(entry) {
    const link = document.createElement("a");
    link.href = "#" + entry.id;
    link.textContent = entry.title;
    return link;
  }

  function category(group) {
    const section = document.createElement("section");
    const title = document.createElement("h2");
    title.innerHTML = `<svg class="icon" aria-hidden="true"><use href="assets/icons.svg#${group.icon}"/></svg>`;
    title.append(group.title);
    section.append(title, ...group.entries.map(linkTo));
    return section;
  }

  // Only snippets change while typing. The original DOM keeps its links and controls.
  function highlight(node, text, words) {
    const normalized = normalize(text);
    let at = 0;
    while (at < text.length) {
      let start = text.length;
      let end = start;
      for (const word of words) {
        const pos = normalized.indexOf(word, at);
        if (pos >= 0 && pos < start) {
          start = pos;
          end = pos + word.length;
        }
      }
      node.append(text.slice(at, start));
      if (start === text.length) break;
      const mark = document.createElement("mark");
      mark.textContent = text.slice(start, end);
      node.append(mark);
      at = end;
    }
  }

  function result(entry, words) {
    const link = linkTo(entry);
    link.replaceChildren();
    const label = document.createElement("small");
    label.textContent = entry.group.title;
    const title = document.createElement("strong");
    highlight(title, entry.title, words);
    const description = document.createElement("span");
    const paragraph = entry.body.find((p) => words.every((word) => normalize(p).includes(word)))
      || entry.body.find((p) => words.some((word) => normalize(p).includes(word))) || entry.body[0] || "";
    const word = words.find((w) => normalize(paragraph).includes(w));
    const from = word ? Math.max(0, normalize(paragraph).indexOf(word) - 66) : 0;
    const snippet = (from ? "…" : "") + paragraph.slice(from, from + 210) + (paragraph.length > from + 210 ? "…" : "");
    highlight(description, snippet, words);
    link.append(label, title, description);
    return link;
  }

  function filter() {
    const query = normalize(search.value.trim());
    const words = [...new Set(query.split(/\s+/).filter(Boolean))].sort((a, b) => b.length - a.length);
    topics.className = words.length ? "matches" : "categories";
    empty.hidden = true;
    if (!words.length) {
      count.textContent = "";
      topics.replaceChildren(...groups.map(category));
      return;
    }
    const score = (entry) => words.reduce((sum, word) => sum + (normalize(entry.title).includes(word) ? 5 : entry.keywords.includes(word) ? 2 : 0), 0);
    const found = [...articles.values()].filter((entry) => words.every((word) => entry.text.includes(word)));
    found.sort((a, b) => score(b) - score(a));
    count.textContent = "Найдено статей — " + found.length;
    empty.hidden = found.length > 0;
    topics.replaceChildren(...found.map((entry) => result(entry, words)));
  }

  let current;
  function route(focus = false) {
    const url = new URL(location.href);
    const entry = articles.get(url.hash.slice(1));
    search.value = (url.searchParams.get("q") || "").slice(0, search.maxLength);
    if (current) current.node.hidden = true;
    current = entry;
    document.title = entry ? entry.title + " · " + defaultTitle : defaultTitle;
    document.body.classList.toggle("reading", !!entry);
    directory.hidden = !!entry;
    reader.hidden = chapter.hidden = !entry;
    if (!entry) {
      filter();
      if (focus && !url.hash) search.focus({ preventScroll: true });
      return;
    }
    entry.node.hidden = false;
    contents.open = !compact.matches;
    back.href = url.pathname + url.search;
    back.querySelector("span").textContent = search.value ? "К результатам" : "Все разделы";
    chapter.querySelector("summary").lastChild.textContent = " " + entry.group.title;
    chapter.querySelector(".toc").replaceChildren(...entry.group.entries.map((sibling) => {
      const link = linkTo(sibling);
      if (sibling === entry) link.setAttribute("aria-current", "location");
      return link;
    }));
    if (focus) entry.node.focus({ preventScroll: true });
    window.scrollTo(0, 0);
  }

  function update() {
    const url = new URL(location.href);
    if (search.value) url.searchParams.set("q", search.value);
    else url.searchParams.delete("q");
    url.hash = "";
    history.replaceState(null, "", url);
    if (current) {
      route();
      window.scrollTo(0, 0);
    } else filter();
  }
  function reset() {
    search.value = "";
    update();
    search.focus();
  }
  document.querySelector(".kb-controls").hidden = false;
  search.addEventListener("input", update);
  document.querySelector(".reset").addEventListener("click", reset);
  compact.addEventListener("change", () => { contents.open = !compact.matches; });
  document.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing || document.querySelector("dialog[open]")) return;
    if (event.key === "/" && !event.target.closest("input, textarea, select, [contenteditable]")) {
      event.preventDefault();
      search.focus();
      search.select();
    } else if (event.target === search && event.key === "Escape") {
      event.preventDefault();
      reset();
    } else if (event.target === search && event.key === "Enter" && !current && search.value.trim()) {
      topics.querySelector("a")?.click();
    }
  });
  document.querySelector(".skip").addEventListener("click", (event) => {
    if (!current) return;
    event.preventDefault();
    current.node.focus();
    current.node.scrollIntoView();
  });
  window.addEventListener("hashchange", () => route(true));
  window.addEventListener("pageshow", (event) => { if (event.persisted) route(); });
  route();
})();
