const vscode = require("vscode");
const { execFile, spawn } = require("node:child_process");
const { dirname, join } = require("node:path");
const { promisify } = require("node:util");
const { fragmentRange } = require("./source.cjs");

const run = promisify(execFile);
const sessions = new Map();

function stop(source) {
  const session = sessions.get(source);
  if (session) session.child.kill("SIGTERM");
  sessions.delete(source);
}

function waitForUrl(child, output) {
  return new Promise((resolve, reject) => {
    let line = "";
    child.stderr.on("data", (chunk) => output.append(chunk.toString()));
    const deadline = setTimeout(() => {
      child.kill("SIGTERM");
      reject(new Error("PressJet did not provide a local preview URL"));
    }, 8000);
    const finish = (error, url) => {
      clearTimeout(deadline);
      if (error) reject(error);
      else resolve(url);
    };
    child.once("error", (error) => finish(error));
    child.once("exit", () => finish(new Error("PressJet preview stopped")));
    child.stdout.on("data", (chunk) => {
      line = (line + chunk).slice(-1024);
      const url = line.match(/^http:\/\/127\.0\.0\.1:[0-9]+\/[a-f0-9]{48}\/\r?\n/m)?.[0];
      if (url) finish(null, url.trim());
    });
  });
}

function sourceLocation(text, anchor) {
  const escaped = anchor.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp('(?:"id"\\s*:\\s*"|id=["\'])' + escaped + '["\']').exec(text);
  if (!match) return;
  return match.index;
}

function activate(context) {
  const output = vscode.window.createOutputChannel("PressJet");
  const safe = (callback) => async () => {
    try { await callback(); }
    catch (error) { void vscode.window.showErrorMessage(error.message); }
  };
  const preview = safe(async () => {
    const editor = vscode.window.activeTextEditor;
    if (!editor || editor.document.uri.scheme !== "file" || !vscode.workspace.isTrusted) return;
    const uri = editor.document.uri;
    const source = uri.fsPath;
    const existing = sessions.get(source);
    if (existing) return vscode.env.openExternal(vscode.Uri.parse(existing.url));
    const root = vscode.workspace.getWorkspaceFolder(uri)?.uri.fsPath ?? dirname(source);
    const binary = vscode.workspace.getConfiguration("pressjet", uri).get("binary", "pressjet");
    const arguments_ = ["dev", source, "--root", root];
    if (source.endsWith(".template.json")) {
      const guessed = vscode.Uri.file(join(dirname(source), uri.path.split("/").pop().replace(".template.json", ".data.json")));
      let data = guessed;
      try { await vscode.workspace.fs.stat(data); }
      catch {
        [data] = (await vscode.window.showOpenDialog({ defaultUri: guessed, filters: { JSON: ["json"] } })) ?? [];
        if (!data) return;
      }
      arguments_.push("--data", data.fsPath);
    } else {
      arguments_.push(/\.html?$/i.test(source) ? "--html" : "--json");
    }
    const check = await run(binary, ["--help"], { cwd: root, timeout: 5000 });
    if (!check.stdout.includes("pressjet dev")) throw new Error("This PressJet binary lacks live preview");
    const child = spawn(binary, arguments_, { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
    const url = await waitForUrl(child, output);
    child.once("exit", () => {
      if (sessions.get(source)?.child === child) sessions.delete(source);
    });
    sessions.set(source, { child, url, uri });
    await vscode.env.openExternal(vscode.Uri.parse(url));
  });

  const jump = safe(async () => {
    const active = vscode.window.activeTextEditor?.document.uri.fsPath;
    const session = sessions.get(active) ?? sessions.values().next().value;
    if (!session) throw new Error("Open a PressJet preview first");
    const response = await fetch(session.url + "status?source=1", { signal: AbortSignal.timeout(3000) });
    if (!response.ok) throw new Error("The preview session has closed");
    const status = await response.json();
    if (status.revision !== status.pdfRevision) throw new Error("Save a valid revision before navigating its preview");
    const fragments = status.source?.fragments ?? [];
    const choices = fragments.length
      ? fragments.map((item) => ({
        label: item.kind,
        description: `Page ${item.page} · ${item.x}, ${item.y} pt`,
        detail: item.pointer,
        pointer: item.pointer,
      }))
      : (status.report?.anchors ?? []).map((item) => ({ label: item.id, description: "Page " + item.page }));
    if (!choices.length) throw new Error("The preview has no source fragments or named anchors");
    const choice = await vscode.window.showQuickPick(choices, { title: "PressJet preview source" });
    if (!choice) return;
    const document = await vscode.workspace.openTextDocument(session.uri);
    const text = document.getText();
    const offset = choice.pointer === undefined ? sourceLocation(text, choice.label) : undefined;
    const range = choice.pointer === undefined
      ? (offset === undefined ? undefined : { start: offset, end: offset })
      : fragmentRange(text, status.source, choice.pointer);
    if (!range) throw new Error("The selected fragment has no matching declaration in this source");
    const editor = await vscode.window.showTextDocument(document);
    const selection = new vscode.Selection(document.positionAt(range.start), document.positionAt(range.end));
    editor.revealRange(selection);
    editor.selection = selection;
  });

  context.subscriptions.push(output,
    vscode.commands.registerCommand("pressjet.preview", preview),
    vscode.commands.registerCommand("pressjet.anchor", jump),
    vscode.commands.registerCommand("pressjet.stop", () => {
      const uri = vscode.window.activeTextEditor?.document.uri;
      if (uri) stop(uri.fsPath);
    }),
    vscode.workspace.onDidCloseTextDocument((document) => stop(document.uri.fsPath)),
  );
}

function deactivate() {
  for (const source of sessions.keys()) stop(source);
}

module.exports = { activate, deactivate };
