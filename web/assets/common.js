// Behaviour shared by every page: the mobile menu, copy buttons, tab groups, filters and selects.
import "./select.js";
// Pages work without it: menus fall back to the footer links and every tab panel stays visible.

const menuButton = document.querySelector(".menu-toggle");
const menu = document.getElementById("mobile-menu");
if (menuButton && menu) {
  const setOpen = (open) => {
    menuButton.setAttribute("aria-expanded", String(open));
    menuButton.setAttribute("aria-label", open ? "Close menu" : "Open menu");
    menu.hidden = !open;
  };
  menuButton.addEventListener("click", () =>
    setOpen(menuButton.getAttribute("aria-expanded") !== "true"),
  );
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !menu.hidden) {
      setOpen(false);
      menuButton.focus();
    }
  });
  matchMedia("(min-width: 1100px)").addEventListener("change", (query) => {
    if (query.matches) setOpen(false);
  });
}

// <button class="copy" data-copy="#id"> copies the text of #id, or data-copy-text.
for (const button of document.querySelectorAll("[data-copy], [data-copy-text]")) {
  button.addEventListener("click", async () => {
    const source = button.dataset.copy && document.querySelector(button.dataset.copy);
    const text = button.dataset.copyText ?? source?.textContent ?? "";
    try {
      await navigator.clipboard.writeText(text.trim());
      button.textContent = "Copied";
    } catch {
      button.textContent = "Select and copy";
    }
    setTimeout(() => (button.textContent = "Copy"), 1600);
  });
}

// A tab group: <div role="tablist" data-tabs="name"> with buttons data-value, and elements
// data-for="name" data-value="x" that are shown only for the selected value.
export function tabGroup(list, onChange) {
  const name = list.dataset.tabs;
  const buttons = [...list.querySelectorAll("[data-value]")];
  const attribute = list.getAttribute("role") === "radiogroup" ? "aria-checked" : "aria-selected";
  const select = (button, focus) => {
    for (const other of buttons) {
      const on = other === button;
      other.setAttribute(attribute, String(on));
      other.tabIndex = on ? 0 : -1;
    }
    for (const panel of document.querySelectorAll(`[data-for="${name}"]`)) {
      panel.hidden = !panel.dataset.value.split(" ").includes(button.dataset.value);
    }
    if (focus) button.focus();
    onChange?.(button.dataset.value);
  };
  for (const button of buttons) {
    button.addEventListener("click", () => select(button, false));
    button.addEventListener("keydown", (event) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
      if (!step) return;
      event.preventDefault();
      const index = buttons.indexOf(button);
      select(buttons[(index + step + buttons.length) % buttons.length], true);
    });
  }
  const initial = buttons.find((b) => b.getAttribute(attribute) === "true") ?? buttons[0];
  if (initial) select(initial, false);
  return {
    get value() {
      return buttons.find((b) => b.getAttribute(attribute) === "true")?.dataset.value;
    },
  };
}
for (const list of document.querySelectorAll("[data-tabs]:not([data-manual])")) tabGroup(list);
