// A button that opens a list of examples, each with its name and what it tests.
// Keyboard: arrows move, Enter or Space picks, Escape closes, typing a letter jumps.
let counter = 0;

export function createPicker(button, list, onPick) {
  list.id ||= `picker-${++counter}`;
  const id = list.id;
  list.setAttribute("role", "listbox");
  list.tabIndex = -1;
  list.hidden = true;
  button.setAttribute("aria-haspopup", "listbox");
  button.setAttribute("aria-controls", id);
  button.setAttribute("aria-expanded", "false");
  let items = [];
  let selected;
  let active = 0;

  const options = () => [...list.querySelectorAll("[role=option]")];
  function highlight(index) {
    const all = options();
    active = (index + all.length) % all.length;
    all.forEach((option, i) => option.classList.toggle("active", i === active));
    list.setAttribute("aria-activedescendant", all[active].id);
    all[active].scrollIntoView({ block: "nearest" });
  }
  function open() {
    list.hidden = false;
    button.setAttribute("aria-expanded", "true");
    highlight(Math.max(0, items.findIndex((item) => item.id === selected)));
    list.focus();
  }
  function close(focusButton = true) {
    if (list.hidden) return;
    list.hidden = true;
    button.setAttribute("aria-expanded", "false");
    if (focusButton) button.focus();
  }
  function pick(index) {
    const item = items[index];
    close();
    if (item && item.id !== selected) onPick(item.id);
  }

  button.addEventListener("click", () => (list.hidden ? open() : close()));
  button.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      open();
    }
  });
  list.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown") highlight(active + 1);
    else if (event.key === "ArrowUp") highlight(active - 1);
    else if (event.key === "Home") highlight(0);
    else if (event.key === "End") highlight(items.length - 1);
    else if (event.key === "Enter" || event.key === " ") pick(active);
    else if (event.key === "Escape") close();
    else if (event.key === "Tab") {
      // Hand focus back to the button so Tab moves on from there.
      close();
      return;
    }
    else if (event.key.length === 1) {
      const letter = event.key.toLowerCase();
      const start = active + 1;
      const order = [...items.slice(start), ...items.slice(0, start)];
      const found = order.find((item) => item.title.toLowerCase().startsWith(letter));
      if (found) highlight(items.indexOf(found));
      return;
    } else return;
    event.preventDefault();
  });
  list.addEventListener("click", (event) => {
    const option = event.target.closest("[role=option]");
    if (option) pick(options().indexOf(option));
  });
  document.addEventListener("pointerdown", (event) => {
    if (!list.hidden && !list.contains(event.target) && !button.contains(event.target)) close(false);
  });

  return {
    setItems(next, selectedId) {
      items = next;
      list.replaceChildren(...items.map((item, index) => {
        const option = document.createElement("li");
        option.id = `${id}-${index}`;
        option.setAttribute("role", "option");
        const title = document.createElement("b");
        title.textContent = item.title;
        const tests = document.createElement("span");
        tests.textContent = item.tests;
        if (item.edited) {
          const mark = document.createElement("em");
          mark.textContent = "edited";
          title.append(" ", mark);
        }
        option.append(title, tests);
        return option;
      }));
      this.select(selectedId);
    },
    select(selectedId) {
      selected = selectedId;
      const item = items.find((entry) => entry.id === selectedId);
      button.querySelector("[data-title]").textContent = item?.title ?? "";
      button.querySelector("[data-tests]").textContent = item?.tests ?? "";
      options().forEach((option, i) => option.setAttribute("aria-selected", String(items[i].id === selectedId)));
    },
  };
}
