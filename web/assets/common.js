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
  let reset;
  button.addEventListener("click", async () => {
    const source = button.dataset.copy && document.querySelector(button.dataset.copy);
    const text = button.dataset.copyText ?? source?.textContent ?? "";
    const label = button.querySelector("[data-label]") ?? button;
    const status = document.getElementById(button.dataset.copyStatus);
    const idle = button.dataset.copyLabel ??= label.textContent;
    const feedback = status ?? label;
    clearTimeout(reset);
    try {
      await navigator.clipboard.writeText(text.trim());
      feedback.textContent = button.dataset.copied ?? "Copied";
      if (status && source) source.hidden = true;
    } catch {
      feedback.textContent = "Select and copy";
      if (source) {
        if (status) source.hidden = false;
        const range = document.createRange();
        range.selectNodeContents(source);
        const selection = window.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
      }
    }
    if (!status) reset = setTimeout(() => (label.textContent = idle), 1600);
  });
}

// Arrow keys, Home and End share the same selection rules as a click.
export function singleSelection(group, onChange, { initialize = true } = {}) {
  const buttons = [...group.querySelectorAll('button[role="radio"], button[role="tab"]')];
  const attribute = group.getAttribute("role") === "radiogroup" ? "aria-checked" : "aria-selected";
  let current;
  function select(button, { focus = false, notify = true } = {}) {
    if (!button || button.disabled) return;
    const changed = current !== button;
    current = button;
    for (const other of buttons) {
      other.setAttribute(attribute, String(other === button));
      other.tabIndex = other === button ? 0 : -1;
    }
    if (focus) {
      button.focus({ preventScroll: true });
      button.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
    if (changed && notify) onChange(button);
  }
  group.addEventListener("click", (event) => {
    const button = event.target.closest("button");
    if (buttons.includes(button)) select(button);
  });
  group.addEventListener("keydown", (event) => {
    const available = buttons.filter((button) => !button.disabled);
    const index = available.indexOf(event.target);
    if (index === -1) return;
    const last = available.length - 1;
    let next;
    switch (event.key) {
      case "ArrowRight":
      case "ArrowDown": next = index === last ? 0 : index + 1; break;
      case "ArrowLeft":
      case "ArrowUp": next = index === 0 ? last : index - 1; break;
      case "Home": next = 0; break;
      case "End": next = last; break;
      default: return;
    }
    event.preventDefault();
    select(available[next], { focus: true });
  });
  const first = buttons.find((button) => !button.disabled && button.getAttribute(attribute) === "true");
  select(first ?? buttons.find((button) => !button.disabled), { notify: initialize });
  return { select, get current() { return current; } };
}

// Tab panels share the group name via data-for. Each button owns one named panel.
export function tabGroup(list, onChange) {
  const name = list.dataset.tabs;
  const panels = [...document.querySelectorAll(`[data-for="${name}"]`)];
  for (const button of list.querySelectorAll('[role="tab"]')) {
    button.id ||= `tab-${name}-${button.dataset.value}`;
    const panel = panels.find((element) => element.dataset.value === button.dataset.value);
    if (panel) {
      panel.id ||= `panel-${name}-${button.dataset.value}`;
      panel.setAttribute("role", "tabpanel");
      panel.setAttribute("aria-labelledby", button.id);
      button.setAttribute("aria-controls", panel.id);
    }
  }
  const group = singleSelection(list, (button) => {
    for (const panel of panels) panel.hidden = panel.dataset.value !== button.dataset.value;
    onChange?.(button.dataset.value);
  });
  return { get value() { return group.current?.dataset.value; } };
}
for (const list of document.querySelectorAll("[data-tabs]:not([data-manual])")) tabGroup(list);
