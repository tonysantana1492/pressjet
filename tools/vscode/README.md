# PressJet Preview for VS Code

Open a trusted local project with a PressJet candidate binary on PATH. Select a template in the
editor and run **PressJet: Open Local Preview**. A matching `.data.json` file is selected
automatically. The extension opens the local preview in the default browser and keeps the process
alive while the source document is open.

Name a node with a literal `id` to jump back to it with **PressJet: Go to Preview Anchor**.
The picker shows the page where the node first appears. For an expanded template, a repeated
node points to its source declaration when that declaration has a literal ID.

Set `pressjet.binary` to use a candidate binary. Run **PressJet: Stop Local Preview** to
end the session. Close the source tab or exit the editor to release the same process.

Run VS Code's Extension Development Host with `code --extensionDevelopmentPath="$(pwd)/tools/vscode"`
from the repository root.
