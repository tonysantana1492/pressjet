# PressJet Preview for VS Code

Requires VS Code 1.95 or later and a local PressJet binary with the `pressjet dev` command. Install
the binary and add it to PATH, or set `pressjet.binary` to its path. Prebuilt binaries are available
for Linux and macOS (x64 and ARM64). [PressJet releases](https://github.com/tonysantana1492/pressjet/releases)

Open a trusted local project, select a template in the editor, and run
**PressJet: Open Local Preview**. A matching `.data.json` file is selected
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

## Publish to the Marketplace

The **VS Code Marketplace** workflow attaches a tested VSIX to pull requests that change the
extension or its packaging. Pushing a tag that matches the version in `tools/vscode/package.json`
publishes the tested VSIX through Trusted Publishing.

In the Marketplace, create or select the publisher `pressjet` and add a Trusted Publishing policy
with these values. [Manage publishers](https://marketplace.visualstudio.com/manage) ·
[Microsoft's Trusted Publishing guide](https://code.visualstudio.com/api/working-with-extensions/publishing-extension#publish-with-github-actions-and-trusted-publishing)

| Field | Value |
| --- | --- |
| Repository owner | `tonysantana1492` |
| Repository | `pressjet` |
| Workflow | `vscode-marketplace.yml` |
| Environment | `vscode-marketplace` |

Once the workflow is merged and the policy is configured, tag the commit you want to publish.
For version `0.1.0`, use the following commands. For subsequent releases, update the version in
`tools/vscode/package.json` and `tools/vscode/package-lock.json` before tagging the merged commit.

```sh
git tag pressjet-preview-v0.1.0
git push origin refs/tags/pressjet-preview-v0.1.0
```
