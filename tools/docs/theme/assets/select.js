// Replace a native <select> with a styled listbox, the same component the website uses.
// The native element stays in the page, hidden, so change listeners keep working; picking an
// option sets its value and fires "change". Code that sets the value directly dispatches
// "pj-select-sync" on the select to refresh the button.
(() => {
"use strict";
let count = 0;

function enhanceSelect(select) {
  if (select.dataset.enhanced) return;
  select.dataset.enhanced = "true";
  const id = "pj-select-" + ++count;
  const wrap = document.createElement("div");
  wrap.className = "pj-select";
  const button = document.createElement("button");
  button.type = "button";
  button.id = id + "-button";
  button.className = "pj-select-button";
  button.setAttribute("aria-haspopup", "listbox");
  button.setAttribute("aria-expanded", "false");
  button.setAttribute("aria-controls", id);
  const label = select.labels?.[0];
  if (label) {
    label.id ||= id + "-label";
    label.htmlFor = button.id;
    button.setAttribute("aria-labelledby", label.id + " " + id + "-value");
  }
  button.innerHTML = `<span class="pj-select-value" id="${id}-value"></span><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  const list = document.createElement("ul");
  list.className = "pj-select-list";
  list.id = id;
  list.setAttribute("role", "listbox");
  if (label) list.setAttribute("aria-labelledby", label.id);
  list.tabIndex = -1;
  list.hidden = true;
  const options = [...select.options].map((option, index) => {
    const item = document.createElement("li");
    item.setAttribute("role", "option");
    item.id = `${id}-${index}`;
    item.dataset.value = option.value;
    item.innerHTML = `<span></span><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
    item.firstChild.textContent = option.textContent;
    return item;
  });
  list.append(...options);
  select.after(wrap);
  wrap.append(select, button, list);
  select.hidden = true;

  let active = select.selectedIndex;
  const sync = () => {
    button.querySelector(".pj-select-value").textContent = select.options[select.selectedIndex]?.textContent ?? "";
    options.forEach((item, index) => item.setAttribute("aria-selected", String(index === select.selectedIndex)));
  };
  const highlight = (index) => {
    active = (index + options.length) % options.length;
    options.forEach((item, i) => item.classList.toggle("active", i === active));
    list.setAttribute("aria-activedescendant", options[active].id);
    const option = options[active];
    if (option.offsetTop < list.scrollTop) {
      list.scrollTop = option.offsetTop;
    } else if (option.offsetTop + option.offsetHeight > list.scrollTop + list.clientHeight) {
      list.scrollTop = option.offsetTop + option.offsetHeight - list.clientHeight;
    }
  };
  const open = () => {
    if (!list.hidden) return;
    list.hidden = false;
    button.setAttribute("aria-expanded", "true");
    wrap.classList.toggle("up", wrap.getBoundingClientRect().bottom + list.offsetHeight + 12 > innerHeight);
    highlight(select.selectedIndex);
    list.focus({ preventScroll: true });
  };
  const close = (focus = true) => {
    if (list.hidden) return;
    list.hidden = true;
    button.setAttribute("aria-expanded", "false");
    if (focus) button.focus({ preventScroll: true });
  };
  const choose = (index) => {
    if (index !== select.selectedIndex) {
      select.selectedIndex = index;
      select.dispatchEvent(new Event("change", { bubbles: true }));
    }
    sync();
    close();
  };

  button.addEventListener("click", () => (list.hidden ? open() : close()));
  button.addEventListener("keydown", (event) => {
    if (["ArrowDown", "ArrowUp", "Enter", " "].includes(event.key)) {
      event.preventDefault();
      open();
    }
  });
  list.addEventListener("keydown", (event) => {
    const keys = {
      ArrowDown: () => highlight(active + 1),
      ArrowUp: () => highlight(active - 1),
      Home: () => highlight(0),
      End: () => highlight(options.length - 1),
      Enter: () => choose(active),
      " ": () => choose(active),
      Escape: () => close(),
      Tab: () => close(),
    };
    if (keys[event.key]) {
      if (event.key !== "Tab") event.preventDefault();
      keys[event.key]();
      return;
    }
    if (event.key.length === 1) {
      const start = (active + 1) % options.length;
      const order = [...options.slice(start), ...options.slice(0, start)];
      const match = order.find((item) => item.textContent.trim().toLowerCase().startsWith(event.key.toLowerCase()));
      if (match) highlight(options.indexOf(match));
    }
  });
  list.addEventListener("pointermove", (event) => {
    if (event.pointerType !== "mouse") return;
    const item = event.target.closest("[role=option]");
    if (item) highlight(options.indexOf(item));
  });
  list.addEventListener("click", (event) => {
    const item = event.target.closest("[role=option]");
    if (item) choose(options.indexOf(item));
  });
  document.addEventListener("pointerdown", (event) => {
    if (!wrap.contains(event.target)) close(false);
  });
  select.addEventListener("change", sync);
  select.addEventListener("pj-select-sync", sync);
  sync();
}

for (const select of document.querySelectorAll("select:not([multiple])")) enhanceSelect(select);
})();
