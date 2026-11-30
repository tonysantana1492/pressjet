# PressJet Preview for VS Code

Open a trusted local project with a PressJet candidate binary on PATH. Select a template in the
editor and run **PressJet: Open Local Preview**. A matching `.data.json` file is selected
automatically. The extension opens the local preview in the default browser and keeps the process
alive while the source document is open.

Run **PressJet: Go to Preview Anchor** to jump to a source declaration. For JSON layouts, the
picker lists fragments by page and position, including repeated and unnamed nodes. Navigation
uses the saved version that produced the visible PDF. In HTML and templates, give a node a
literal `id` to navigate to its declaration.

Set `pressjet.binary` to use a candidate binary. Run **PressJet: Stop Local Preview** to
end the session. Close the source tab or exit the editor to release the same process.

Run VS Code's Extension Development Host with `code --extensionDevelopmentPath="$(pwd)/tools/vscode"`
from the repository root after running `npm ci --prefix tools/vscode`.

To test activation and source navigation in the extension host, start VS Code with isolated
user and extension directories.

```sh
code --user-data-dir "$(mktemp -d)" --extensions-dir "$(mktemp -d)" \
  --extensionDevelopmentPath="$(pwd)/tools/vscode" \
  --extensionTestsPath="$(pwd)/tools/vscode/host.test.cjs"
```
