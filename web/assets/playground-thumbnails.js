import { openPagePreview } from "./playground-preview.js";

const visiblePages = 5;
const cacheLimit = 12;

export function mountThumbnails(details, list, goToPage) {
  let preview;
  let url;
  let count;
  let selected;
  let job = 0;
  let firstPage;
  const cache = new Map();
  const staging = document.createElement("div");

  function clear() {
    job++;
    preview?.close();
    preview = undefined;
    cache.clear();
    list.replaceChildren();
    firstPage = undefined;
  }

  async function fill() {
    if (!details.open || !url || !count || !selected) return;
    const start = Math.max(1, Math.min(selected - 2, count - visiblePages + 1));
    if (start === firstPage) {
      markCurrent();
      return;
    }
    firstPage = start;
    const current = ++job;
    const focused = list.contains(document.activeElement);
    const buttons = [];
    for (let number = start; number <= Math.min(count, start + visiblePages - 1); number++) {
      const button = document.createElement("button");
      button.type = "button";
      button.dataset.page = number;
      button.setAttribute("aria-label", `Page ${number}`);
      button.addEventListener("click", () => goToPage(number));
      const thumb = document.createElement("span");
      thumb.className = "pg-thumb";
      thumb.setAttribute("aria-hidden", "true");
      const label = document.createElement("span");
      label.textContent = number;
      button.append(thumb, label);
      buttons.push(button);
    }
    list.replaceChildren(...buttons);
    markCurrent();
    if (focused) list.querySelector('[aria-current="page"]')?.focus({preventScroll: true});

    preview ??= openPagePreview(staging, url, undefined, {width: 108, height: 140});
    const viewer = preview;
    try {
      for (const button of buttons) {
        const number = Number(button.dataset.page);
        let canvas = cache.get(number);
        if (!canvas) {
          if (!await viewer.show(number) || current !== job) return;
          canvas = staging.firstElementChild;
          cache.set(number, canvas);
          if (cache.size > cacheLimit) cache.delete(cache.keys().next().value);
        }
        button.firstElementChild.append(canvas);
      }
    } catch {
      // Page buttons remain available when a thumbnail cannot render.
    }
  }

  function markCurrent() {
    for (const button of list.children) {
      if (Number(button.dataset.page) === selected) button.setAttribute("aria-current", "page");
      else button.removeAttribute("aria-current");
    }
  }

  details.addEventListener("toggle", () => {
    if (details.open) void fill();
    else clear();
  });

  return {
    update(sourceUrl, pages, page) {
      if (url !== sourceUrl || count !== pages) clear();
      url = sourceUrl;
      count = pages;
      selected = page;
      details.hidden = !(count > 1);
      void fill();
    },
  };
}
