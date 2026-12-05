// Upgrade a <textarea> to the Monaco editor (the editor in VS Code), served from
// assets/runtime/monaco. The textarea stays in the page and mirrors the editor, so code that
// reads textarea.value keeps working. If Monaco cannot load, the plain textarea remains.
const base = new URL("./runtime/monaco/", import.meta.url).href;
let loading;

function loadMonaco() {
  loading ??= new Promise((resolve, reject) => {
    self.MonacoEnvironment = {
      getWorkerUrl: () =>
        "data:text/javascript;charset=utf-8," +
        encodeURIComponent(`self.MonacoEnvironment={baseUrl:${JSON.stringify(base)}};importScripts(${JSON.stringify(base + "vs/base/worker/workerMain.js")});`),
    };
    const script = document.createElement("script");
    script.src = base + "vs/loader.js";
    script.onload = () => {
      self.require.config({ paths: { vs: base + "vs" } });
      self.require(["vs/editor/editor.main"], () => {
        defineTheme(self.monaco);
        resolve(self.monaco);
      }, reject);
    };
    script.onerror = () => reject(new Error("Could not load the code editor"));
    document.head.append(script);
  });
  return loading;
}

function defineTheme(monaco) {
  monaco.editor.defineTheme("pressjet", {
    base: "vs-dark",
    inherit: true,
    rules: [
      { token: "", foreground: "d8e0dc" },
      { token: "comment", foreground: "7f948b", fontStyle: "italic" },
      { token: "string", foreground: "ffb199" },
      { token: "string.key.json", foreground: "a0dbed" },
      { token: "string.value.json", foreground: "ffb199" },
      { token: "number", foreground: "c0daa2" },
      { token: "keyword", foreground: "c4b6ff" },
      { token: "tag", foreground: "ff8a63" },
      { token: "delimiter", foreground: "9fb0a9" },
      { token: "delimiter.html", foreground: "6f8179" },
      { token: "attribute.name", foreground: "a0dbed" },
      { token: "attribute.value", foreground: "ffb199" },
      { token: "attribute.value.css", foreground: "ffb199" },
      { token: "attribute.name.css", foreground: "a0dbed" },
      { token: "type", foreground: "e6d694" },
    ],
    colors: {
      "editor.background": "#152722",
      "editor.foreground": "#d8e0dc",
      "editorLineNumber.foreground": "#4b6158",
      "editorLineNumber.activeForeground": "#c8d2cd",
      "editor.lineHighlightBackground": "#1b302a",
      "editor.lineHighlightBorder": "#00000000",
      "editor.selectionBackground": "#ff603844",
      "editor.inactiveSelectionBackground": "#ff603822",
      "editorCursor.foreground": "#ff6038",
      "editorIndentGuide.background1": "#22372f",
      "editorIndentGuide.activeBackground1": "#3a5249",
      "editorBracketMatch.background": "#ff603826",
      "editorBracketMatch.border": "#ff603866",
      "editorWidget.background": "#0f1d18",
      "editorWidget.border": "#2b4a40",
      "editorSuggestWidget.background": "#0f1d18",
      "editorSuggestWidget.border": "#2b4a40",
      "editorSuggestWidget.selectedBackground": "#2b4a40",
      "editorHoverWidget.background": "#0f1d18",
      "editorHoverWidget.border": "#2b4a40",
      "scrollbarSlider.background": "#ffffff1a",
      "scrollbarSlider.hoverBackground": "#ffffff2e",
      "scrollbarSlider.activeBackground": "#ffffff40",
      "minimap.background": "#13241f",
      "editorGutter.background": "#152722",
      "editorOverviewRuler.border": "#00000000",
      "focusBorder": "#00000000",
    },
  });
}

export async function createEditor(textarea, { language = "json", minimap = false } = {}) {
  const monaco = await loadMonaco();
  const host = document.createElement("div");
  host.className = "code-editor " + (textarea.dataset.editorClass ?? "");
  textarea.after(host);
  textarea.hidden = true;
  const model = monaco.editor.createModel(textarea.value, language);
  const editor = monaco.editor.create(host, {
    model,
    theme: "pressjet",
    automaticLayout: true,
    fontFamily: '"Geist Mono", ui-monospace, Menlo, monospace',
    fontSize: 13.5,
    lineHeight: 22,
    fontLigatures: false,
    minimap: { enabled: minimap },
    scrollBeyondLastLine: false,
    smoothScrolling: true,
    cursorBlinking: "smooth",
    cursorSmoothCaretAnimation: "on",
    renderLineHighlight: "line",
    roundedSelection: true,
    folding: true,
    showFoldingControls: "mouseover",
    bracketPairColorization: { enabled: true },
    guides: { indentation: true, bracketPairs: "active" },
    padding: { top: 16, bottom: 16 },
    tabSize: 2,
    wordWrap: "on",
    stickyScroll: { enabled: true },
    scrollbar: { horizontal: "hidden", verticalScrollbarSize: 10, useShadows: false },
    overviewRulerLanes: 0,
    ariaLabel: textarea.getAttribute("aria-label") ?? "Code editor",
  });
  let syncing = false;
  model.onDidChangeContent(() => {
    if (syncing) return;
    textarea.value = model.getValue();
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
  });
  const keys = [];
  return {
    editor,
    get value() {
      return model.getValue();
    },
    set value(text) {
      syncing = true;
      model.setValue(text);
      textarea.value = text;
      syncing = false;
    },
    set language(id) {
      monaco.editor.setModelLanguage(model, id);
    },
    revealLine(line) {
      editor.setPosition({ lineNumber: line, column: 1 });
      editor.revealLineInCenter(line);
      editor.focus();
    },
    onRun(run) {
      keys.push(editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.Enter, run));
    },
    format() {
      return editor.getAction("editor.action.formatDocument")?.run();
    },
  };
}
