# PressJet Agent Skills

[pressjet-pdf](pressjet-pdf/SKILL.md) teaches an agent to select a PressJet tool, check
the result and correct layout problems. It loads workflow guides and sample data on demand.
The skill uses the [CLI or MCP server](../docs/agents/README.md). With a local CLI and
local resources, rendering works offline.

## Install from GitHub

From the project directory, select the agents that should see the skill.

```sh
npx skills add tonysantana1492/pressjet --skill pressjet-pdf --agent codex claude-code cursor
```

Use `--list` to discover skills or append `-g` for a user-wide installation. Run
`npx skills update pressjet-pdf` to update a GitHub install. To match a particular release,
use `tonysantana1492/pressjet@<tag>` as the source. Older tags have a single-file guide.

## First PDF

Ask “Use PressJet to render the bundled invoice and verify both pages and the total.”
The agent needs access to a shell or a configured PressJet MCP server. The shell helper
checks `PRESSJET_BINARY`, `./node_modules/.bin/pressjet` and PATH in that order.
If the CLI is missing, the agent can ask to fetch a specific release with npx on Linux
or macOS (x64 or arm64, Node.js 22+). The download goes into npm's cache. The agent
runs the verified CLI directly on local files. Project dependencies stay under your control.

## Business reports

With Python 3.10+, ask for a [grouped report](pressjet-pdf/references/analytics.md)
from a CSV, TSV or JSONL file. The skill can compare two periods and return the checked
PDF with a summary of totals, filtered records and exclusions.

## Use the skill bundled with npm

In a Node 22+ project with `pressjet` installed, check for
`node_modules/pressjet/dist/skills/pressjet-pdf/SKILL.md`. Packages through Beta 10
use the GitHub route above. For packages with the bundled skill, run from the project root.

```sh
npx skills sync --include 'pressjet#pressjet-pdf' --agent codex claude-code cursor
./node_modules/.bin/pressjet --version
```

The default link follows package updates. Run sync again after a clean checkout or when
using copies. Commit the project lockfiles so the team can restore the same versions.
A previous `skills add` installation takes precedence. To switch an existing project to
npm, review `npx skills list`, remove the project copy with `npx skills remove pressjet-pdf`,
then sync. [CLI reference](https://github.com/vercel-labs/skills/blob/main/docs/commands.md)

## Install offline

Copy the entire `pressjet-pdf` folder or extract the release's `pressjet-pdf-skill-v<VERSION>.zip`
into `.agents/skills/pressjet-pdf/` (Codex and Cursor) or `.claude/skills/pressjet-pdf/`
(Claude Code). Keep `SKILL.md`, `references/` and `assets/` together. Restart the agent
and ask it to render the example invoice. Expect 24 items, two pages and a $600.00 total.

## Maintain and package skills

Edit the PDF instructions in `crates/pressjet-server/src/skill.md`, the front matter in
`skills/pressjet-pdf/SKILL.md` and the workflow guides in `skills/pressjet-pdf/references/`.
The invoice files come from `docs/agents/examples/`. Add a distinct workflow as
`skills/<name>/SKILL.md` with its own resources when it needs independent discovery.

```sh
scripts/sync-skill.sh
python3 scripts/check-skills.py --output target/skills
```

Commit the synchronized files, including the Claude Code plugin. The SDK build copies
skill folders into `dist/skills/`. The release job validates the plugin, resources and
installed package, and attaches one ZIP per skill with `SKILL.md` at its root.
