// Every page of a PDF in one scrolling column. A new PDF is laid out and its visible pages
// painted off screen, then swapped in with one replaceChildren, so the preview never blanks.
import { pdfViewer } from "../playground-preview.js";

const MAX_SCALE = 2;
// pdf.js frees a document through the task that loaded it.
const release = (doc) => { void (doc.loadingTask ?? doc).destroy?.().catch?.(() => {}); };

export function createViewer(scroller) {
  let latest = 0;
  let current; // { doc, stack, pages: [{ box, canvas, painted, drawing }] }
  let observer;
  let resizeTimer;
  let lastWidth = 0;

  const pageWidth = () => Math.max(240, scroller.clientWidth - 48);

  async function paint(state, index) {
    const page = state.pages[index];
    if (!page || page.painted === pageWidth() || page.drawing) return;
    const width = pageWidth();
    page.drawing = true;
    try {
      const pdfPage = await state.doc.getPage(index + 1);
      const original = pdfPage.getViewport({ scale: 1 });
      const ratio = Math.min(MAX_SCALE, globalThis.devicePixelRatio || 1);
      const viewport = pdfPage.getViewport({ scale: (width / original.width) * ratio });
      const canvas = document.createElement("canvas");
      canvas.width = Math.ceil(viewport.width);
      canvas.height = Math.ceil(viewport.height);
      canvas.setAttribute("role", "img");
      canvas.setAttribute("aria-label", `Page ${index + 1} of ${state.pages.length}`);
      await pdfPage.render({ canvas, viewport }).promise;
      if (state !== current && state.retired) return;
      page.box.querySelector("canvas")?.remove();
      page.box.prepend(canvas);
      page.painted = width;
    } finally {
      page.drawing = false;
    }
  }

  function firstVisibleIndex() {
    if (!current) return 0;
    const top = scroller.scrollTop;
    const index = current.pages.findIndex(({ box }) => box.offsetTop + box.offsetHeight > top);
    return Math.max(0, index);
  }

  function watch(state) {
    observer?.disconnect();
    observer = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) void paint(state, Number(entry.target.dataset.index)).catch(() => {});
      }
    }, { root: scroller, rootMargin: "600px 0px" });
    for (const { box } of state.pages) observer.observe(box);
  }

  async function show(bytes, token) {
    latest = Math.max(latest, token);
    const load = await pdfViewer();
    const task = load(bytes);
    let doc;
    try {
      doc = await task.promise;
    } catch (error) {
      task.destroy();
      throw error;
    }
    if (token !== latest) {
      release(doc);
      return null;
    }
    const stack = document.createElement("div");
    stack.className = "pv-stack";
    const pages = [];
    for (let number = 1; number <= doc.numPages; number++) {
      const pdfPage = await doc.getPage(number);
      const { width, height } = pdfPage.getViewport({ scale: 1 });
      const box = document.createElement("div");
      box.className = "pv-page";
      box.dataset.index = String(number - 1);
      box.style.aspectRatio = `${width} / ${height}`;
      const label = document.createElement("span");
      label.className = "pv-number";
      label.textContent = `${number} / ${doc.numPages}`;
      box.append(label);
      stack.append(box);
      pages.push({ box, painted: 0, drawing: false, width, height });
    }
    // Pages keep their relative sizes: the widest page fills the column.
    const widest = Math.max(...pages.map(({ width }) => width));
    for (const page of pages) page.box.style.width = `${(100 * page.width) / widest}%`;
    const state = { doc, stack, pages };
    // Paint what the reader is looking at before the swap, so it never shows an empty page.
    const from = Math.min(firstVisibleIndex(), pages.length - 1);
    await Promise.all([from, from + 1, from + 2].filter((i) => i < pages.length).map((i) => paint(state, i)));
    if (token !== latest) {
      state.retired = true;
      release(doc);
      return null;
    }
    const scrollTop = scroller.scrollTop;
    scroller.replaceChildren(stack);
    scroller.scrollTop = scrollTop;
    if (current) {
      current.retired = true;
      release(current.doc);
    }
    current = state;
    lastWidth = pageWidth();
    watch(state);
    return { pages: pages.length };
  }

  function scrollToPage(number, highlight) {
    const page = current?.pages[number - 1];
    if (!page) return;
    page.box.querySelector(".pv-highlight")?.remove();
    if (highlight) {
      const marker = document.createElement("span");
      marker.className = "pv-highlight";
      marker.style.left = `${(100 * highlight.x) / page.width}%`;
      marker.style.top = `${(100 * highlight.y) / page.height}%`;
      marker.style.width = `${(100 * highlight.width) / page.width}%`;
      marker.style.height = `${(100 * highlight.height) / page.height}%`;
      page.box.append(marker);
    }
    scroller.scrollTo({ top: page.box.offsetTop - 16, behavior: "smooth" });
  }

  new ResizeObserver(() => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
      if (!current || Math.abs(pageWidth() - lastWidth) < 24) return;
      lastWidth = pageWidth();
      const from = firstVisibleIndex();
      for (const i of [from, from + 1, from + 2]) void paint(current, i).catch(() => {});
      watch(current);
    }, 200);
  }).observe(scroller);

  return {
    show,
    scrollToPage,
    get pageCount() {
      return current?.pages.length ?? 0;
    },
    clear() {
      latest++;
      observer?.disconnect();
      if (current) release(current.doc);
      current = undefined;
      scroller.replaceChildren();
    },
  };
}
