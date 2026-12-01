// PressJet documentation behavior: navigation, code samples, table of contents and search.
(() => {
  "use strict";

  const body = document.body;
  const base = new URL(body.dataset.base || ".", location.href);
  const store = {
    get(key) { try { return localStorage.getItem(key); } catch { return null; } },
    set(key, value) { try { localStorage.setItem(key, value); } catch { /* storage unavailable */ } },
  };

  /* Sidebar groups: remember which groups the reader closed. The current group stays open. */
  let closed = {};
  try { closed = JSON.parse(store.get("pj-nav-closed") || "{}") || {}; } catch { closed = {}; }
  for (const group of document.querySelectorAll(".pj-group")) {
    const toggle = group.querySelector(".pj-group__toggle");
    const items = group.querySelector(".pj-group__items");
    const name = group.dataset.group;
    const setOpen = (open) => {
      toggle.setAttribute("aria-expanded", String(open));
      items.hidden = !open;
    };
    setOpen(toggle.hasAttribute("data-active") || !closed[name]);
    toggle.addEventListener("click", () => {
      const open = toggle.getAttribute("aria-expanded") !== "true";
      setOpen(open);
      if (open) delete closed[name]; else closed[name] = true;
      store.set("pj-nav-closed", JSON.stringify(closed));
    });
  }
  const sidebar = document.querySelector(".pj-sidebar");
  const currentLink = sidebar?.querySelector(".pj-nav [aria-current]");
  if (currentLink) {
    const top = currentLink.getBoundingClientRect().top - sidebar.getBoundingClientRect().top + sidebar.scrollTop;
    if (top > sidebar.clientHeight * 0.6) sidebar.scrollTop = top - sidebar.clientHeight / 2;
  }

  /* Mobile drawer */
  const menu = document.querySelector(".pj-menu");
  const scrim = document.querySelector(".pj-scrim");
  const setDrawer = (open) => {
    body.toggleAttribute("data-nav-open", open);
    menu?.setAttribute("aria-expanded", String(open));
    menu?.setAttribute("aria-label", open ? "Close navigation" : "Open navigation");
  };
  menu?.addEventListener("click", () => setDrawer(!body.hasAttribute("data-nav-open")));
  scrim?.addEventListener("click", () => setDrawer(false));
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && body.hasAttribute("data-nav-open")) { setDrawer(false); menu?.focus(); }
  });

  /* Tables scroll inside their own rounded container. */
  for (const table of document.querySelectorAll(".pj-content table")) {
    const wrap = document.createElement("div");
    wrap.className = "pj-table";
    table.replaceWith(wrap);
    wrap.append(table);
  }

  /* Code blocks: language label and copy button. */
  const copyButton = (source) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "pj-copy";
    button.textContent = "Copy";
    button.addEventListener("click", async () => {
      const code = source()?.querySelector("pre code, pre");
      if (!code) return;
      try {
        await navigator.clipboard.writeText(code.innerText.replace(/\n$/, ""));
        button.textContent = "Copied";
        button.setAttribute("data-copied", "");
      } catch {
        button.textContent = "Press Ctrl+C";
        const range = document.createRange();
        range.selectNodeContents(code);
        getSelection().removeAllRanges();
        getSelection().addRange(range);
      }
      setTimeout(() => { button.textContent = "Copy"; button.removeAttribute("data-copied"); }, 1600);
    });
    return button;
  };
  const LANGUAGE_NAMES = { bash: "terminal", sh: "terminal", shell: "terminal", console: "terminal", js: "javascript", ts: "typescript", py: "python", rs: "rust" };
  const languageOf = (block) => {
    const cls = [...block.classList].find((name) => name.startsWith("language-"));
    const name = cls ? cls.slice(9) : "";
    return LANGUAGE_NAMES[name] || name || "code";
  };

  const LANGUAGES = (body.dataset.languages || "").split("|").filter(Boolean);
  const tabSets = [...document.querySelectorAll(".tabbed-set")];
  for (const set of tabSets) {
    const blocks = [...set.querySelectorAll(":scope > .tabbed-content > .tabbed-block")];
    const codeOnly = blocks.length > 0 && blocks.every((block) => block.children.length === 1 && block.firstElementChild.classList.contains("highlight"));
    if (!codeOnly) continue;
    set.classList.add("pj-code-tabs");
    const inputs = [...set.querySelectorAll(":scope > input")];
    set.querySelector(":scope > .tabbed-labels").append(copyButton(() => blocks[inputs.findIndex((input) => input.checked)]));
  }
  for (const block of document.querySelectorAll(".pj-content .highlight")) {
    if (block.closest(".pj-code-tabs")) continue;
    const frame = document.createElement("div");
    frame.className = "pj-code";
    const bar = document.createElement("div");
    bar.className = "pj-code__bar";
    const label = document.createElement("span");
    label.textContent = languageOf(block);
    bar.append(label, copyButton(() => block));
    block.replaceWith(frame);
    frame.append(bar, block);
  }

  /* Language selector: keeps every tab set showing the same language. */
  const select = document.getElementById("pj-lang-select");
  const applyLanguage = (language) => {
    for (const set of tabSets) {
      const labels = [...set.querySelectorAll(":scope > .tabbed-labels > label")];
      const label = labels.find((item) => item.textContent.trim() === language);
      if (label) document.getElementById(label.htmlFor).checked = true;
    }
    if (select && [...select.options].some((option) => option.value === language)) {
      select.value = language;
      select.dispatchEvent(new Event("pj-select-sync"));
    }
  };
  // The selector only does something on pages with code tabs.
  if (select && !document.querySelector(".pj-code-tabs")) select.closest(".pj-lang").hidden = true;
  const saved = store.get("pj-lang");
  if (saved) applyLanguage(saved);
  select?.addEventListener("change", () => { store.set("pj-lang", select.value); applyLanguage(select.value); });
  for (const set of tabSets) {
    set.addEventListener("change", (event) => {
      const label = set.querySelector(`label[for="${CSS.escape(event.target.id)}"]`);
      const language = label?.textContent.trim();
      if (language && LANGUAGES.includes(language)) { store.set("pj-lang", language); applyLanguage(language); }
    });
  }

  /* On this page: highlight the section being read. */
  const tocLinks = [...document.querySelectorAll(".pj-toc ul a")];
  const targets = tocLinks
    .map((link) => [link, document.getElementById(decodeURIComponent(link.hash.slice(1)))])
    .filter(([, target]) => target);
  if (targets.length) {
    let ticking = false;
    const update = () => {
      ticking = false;
      const offset = 120;
      let current = targets[0][0];
      for (const [link, target] of targets) {
        if (target.getBoundingClientRect().top - offset <= 0) current = link;
      }
      if (innerHeight + scrollY >= document.documentElement.scrollHeight - 4) current = targets[targets.length - 1][0];
      for (const link of tocLinks) link.toggleAttribute("aria-current", link === current);
    };
    addEventListener("scroll", () => { if (!ticking) { ticking = true; requestAnimationFrame(update); } }, { passive: true });
    update();
  }

  /* Search over the MkDocs search index. */
  const dialog = document.getElementById("pj-search");
  const input = document.getElementById("pj-search-input");
  const results = document.getElementById("pj-search-results");
  const status = dialog?.querySelector(".pj-search__status");
  const opener = document.querySelector(".pj-search-open");
  const key = opener?.querySelector(".pj-search-open__key");
  if (key && /Mac|iPhone|iPad/.test(navigator.platform)) key.textContent = "⌘K";
  let index = null;
  let selected = -1;

  const loadIndex = async () => {
    if (index) return index;
    const response = await fetch(new URL("search/search_index.json", base));
    const data = await response.json();
    const pages = new Map();
    for (const doc of data.docs) {
      const page = doc.location.split("#")[0];
      if (!doc.location.includes("#")) pages.set(page, doc.title);
    }
    index = data.docs.map((doc) => {
      const page = doc.location.split("#")[0];
      const text = doc.text.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
      return { ...doc, text, page: pages.get(page) || "", lowerTitle: doc.title.toLowerCase(), lowerText: text.toLowerCase() };
    });
    return index;
  };
  const escapeHtml = (value) => value.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const highlight = (value, terms) => {
    let html = escapeHtml(value);
    for (const term of terms) {
      const pattern = new RegExp(`(${term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi");
      html = html.replace(pattern, "<mark>$1</mark>");
    }
    return html;
  };
  const snippet = (text, term) => {
    const at = text.toLowerCase().indexOf(term);
    if (at < 0) return text.slice(0, 160);
    const start = Math.max(0, at - 60);
    return (start ? "…" : "") + text.slice(start, start + 180);
  };
  const select_ = (next) => {
    const items = [...results.children];
    if (!items.length) return;
    selected = (next + items.length) % items.length;
    items.forEach((item, i) => item.setAttribute("aria-selected", String(i === selected)));
    items[selected].scrollIntoView({ block: "nearest" });
  };
  const search = async () => {
    const query = input.value.trim().toLowerCase();
    results.replaceChildren();
    selected = -1;
    if (query.length < 2) { status.textContent = ""; return; }
    let docs;
    try { docs = await loadIndex(); } catch { status.textContent = "Search is unavailable. Check your connection and try again."; return; }
    if (input.value.trim().toLowerCase() !== query) return;
    const terms = query.split(/\s+/).filter(Boolean);
    const scored = [];
    for (const doc of docs) {
      if (!terms.every((term) => doc.lowerTitle.includes(term) || doc.lowerText.includes(term))) continue;
      let score = 0;
      for (const term of terms) {
        if (doc.lowerTitle === term) score += 20;
        if (doc.lowerTitle.includes(term)) score += 10;
        if (doc.lowerText.includes(term)) score += 1 + Math.min(4, doc.lowerText.split(term).length - 1) * 0.5;
      }
      if (!doc.location.includes("#")) score += 2;
      scored.push([score, doc]);
    }
    scored.sort((a, b) => b[0] - a[0]);
    for (const [, doc] of scored.slice(0, 12)) {
      const item = document.createElement("li");
      item.setAttribute("role", "option");
      const link = document.createElement("a");
      link.href = new URL(doc.location, base).href;
      const parent = doc.location.includes("#") && doc.page ? `<small>${escapeHtml(doc.page)}</small>` : "";
      link.innerHTML = `${parent}<b>${highlight(doc.title, terms)}</b><span>${highlight(snippet(doc.text, terms[0]), terms)}</span>`;
      link.addEventListener("click", () => dialog.close());
      item.append(link);
      results.append(item);
    }
    status.textContent = scored.length ? (scored.length > 12 ? `Showing 12 of ${scored.length} results` : "") : `No results for “${input.value.trim()}”.`;
    if (scored.length) select_(0);
  };

  const openSearch = () => {
    if (!dialog || dialog.open) return;
    setDrawer(false);
    dialog.showModal();
    input.select();
    loadIndex().catch(() => {});
  };
  opener?.addEventListener("click", openSearch);
  dialog?.querySelector(".pj-search__close")?.addEventListener("click", () => dialog.close());
  dialog?.addEventListener("click", (event) => { if (event.target === dialog) dialog.close(); });
  input?.addEventListener("input", search);
  input?.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown") { event.preventDefault(); select_(selected + 1); }
    else if (event.key === "ArrowUp") { event.preventDefault(); select_(selected - 1); }
    else if (event.key === "Enter" && selected >= 0) {
      event.preventDefault();
      results.children[selected].querySelector("a").click();
    }
  });
  document.addEventListener("keydown", (event) => {
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName) || document.activeElement?.isContentEditable;
    if ((event.key === "k" || event.key === "K") && (event.metaKey || event.ctrlKey)) { event.preventDefault(); openSearch(); }
    else if (event.key === "/" && !typing) { event.preventDefault(); openSearch(); }
  });
})();
