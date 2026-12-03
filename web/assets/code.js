import highlight from "./runtime/highlight/core.min.js";
import bash from "./runtime/highlight/languages/bash.min.js";
import go from "./runtime/highlight/languages/go.min.js";
import javascript from "./runtime/highlight/languages/javascript.min.js";
import json from "./runtime/highlight/languages/json.min.js";
import php from "./runtime/highlight/languages/php.min.js";
import python from "./runtime/highlight/languages/python.min.js";
import typescript from "./runtime/highlight/languages/typescript.min.js";
import xml from "./runtime/highlight/languages/xml.min.js";

const grammars = { bash, go, javascript, json, php, python, typescript, xml };
for (const [language, grammar] of Object.entries(grammars)) {
  highlight.registerLanguage(language, grammar);
}
const labels = {
  bash: "Shell",
  go: "Go",
  javascript: "JavaScript",
  json: "JSON",
  php: "PHP",
  python: "Python",
  typescript: "TypeScript",
  xml: "HTML",
};

export function updateCode(pre, source, language) {
  let frame = pre.closest(".code-frame");
  if (!frame) {
    frame = document.createElement("div");
    frame.className = "code-frame";
    const toolbar = document.createElement("div");
    toolbar.className = "code-toolbar";
    const label = document.createElement("span");
    label.className = "code-language";
    const copy = document.createElement("button");
    copy.type = "button";
    copy.textContent = "Copy code";
    const status = document.createElement("span");
    status.setAttribute("role", "status");
    let timer;
    copy.onclick = async () => {
      clearTimeout(timer);
      try {
        await navigator.clipboard.writeText(pre.textContent);
        status.textContent = "Copied";
      } catch {
        const range = document.createRange();
        range.selectNodeContents(pre);
        const selection = window.getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
        status.textContent = "Code selected";
      }
      timer = setTimeout(() => (status.textContent = ""), 2500);
    };
    toolbar.append(label, status, copy);
    const scroll = document.createElement("div");
    scroll.className = "code-scroll";
    pre.before(frame);
    frame.append(toolbar, scroll);
    scroll.append(pre);
    pre.tabIndex = 0;
  }
  frame.querySelector(".code-language").textContent = labels[language];
  pre.setAttribute("aria-label", labels[language] + " code");
  const code = document.createElement("code");
  code.innerHTML = highlight.highlight(source, { language }).value;
  pre.replaceChildren(code);
  pre.scrollTo(0, 0);
  pre.parentElement.scrollTop = 0;
}

for (const pre of document.querySelectorAll("pre[data-language]")) {
  updateCode(pre, pre.textContent.trim(), pre.dataset.language);
}

const example = document.querySelector("[data-code-example]");
if (example) {
  const selector = document.querySelector("#example-language");
  const pre = example.querySelector("pre");
  const choices = new Map([
    [pre.dataset.language, pre.textContent],
    ...Array.from(example.querySelectorAll("template"), (template) => [
      template.dataset.language,
      template.content.querySelector("code").textContent,
    ]),
  ]);
  selector.closest(".example-language").hidden = false;
  selector.onchange = () =>
    updateCode(pre, choices.get(selector.value), selector.value);
}
