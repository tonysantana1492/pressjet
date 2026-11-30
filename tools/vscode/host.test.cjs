const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const vscode = require("vscode");
const { fragmentRange } = require("./source.cjs");

exports.run = async () => {
  const extension = vscode.extensions.getExtension("pressjet.pressjet-preview");
  assert.ok(extension, "PressJet Preview is available in the extension host");
  await extension.activate();
  const commands = await vscode.commands.getCommands(true);
  for (const name of ["pressjet.preview", "pressjet.anchor", "pressjet.stop"]) {
    assert.ok(commands.includes(name), name);
  }

  const text = '{"children":[\r\n{"title":"😀"},{"type":"text"}\r\n]}';
  const source = { pointerPrefix: "", sha256: createHash("sha256").update(text).digest("hex") };
  const document = await vscode.workspace.openTextDocument({ language: "json", content: text });
  const fragment = fragmentRange(document.getText(), source, "/children/1");
  const start = document.positionAt(fragment.start);
  assert.deepEqual([start.line, start.character], [1, 15]);
  assert.equal(document.getText(new vscode.Range(start, document.positionAt(fragment.end))), '{"type":"text"}');
  console.log("PressJet commands and UTF-16 navigation passed in the VS Code extension host");
};
