// Pass a Puppeteer or Playwright page after the application signals it is ready.
export async function snapshot(page) {
  return page.evaluate(async () => {
    await document.fonts.ready;
    const copy = document.documentElement.cloneNode(true);
    const selector = "input, textarea, option";
    const originals = document.querySelectorAll(selector);
    copy.querySelectorAll(selector).forEach((control, index) => {
      const current = originals[index];
      if (control.localName === "textarea") {
        control.textContent = current.value;
      } else if (control.localName === "option") {
        control.toggleAttribute("selected", current.selected);
      } else if (["file", "password"].includes(current.type)) {
        control.removeAttribute("value");
      } else if (["radio", "checkbox"].includes(current.type)) {
        control.toggleAttribute("checked", current.checked);
      } else {
        control.setAttribute("value", current.value);
      }
    });
    copy.querySelectorAll("script").forEach((node) => node.remove());
    const doctype = document.doctype
      ? new XMLSerializer().serializeToString(document.doctype) + "\n"
      : "";
    return doctype + copy.outerHTML;
  });
}
