"""Runs AI coding agents on PDF tasks, with and without Pressjet, and records what each run cost
and whether its PDF is correct.

    python3 bench/agents/run.py --name 2026-11-28 --agents codex claude --repetitions 3

One run is one agent, one arm and one task in a fresh, empty folder that holds only the task's
files. The agent is started headless with the same prompt in both arms. The arms differ in two
things only: the `pressjet` arm has the Agent Skill in the folder where the agent looks for skills,
and the `pressjet` binary on PATH. Everything else (model, prompt, task files, the machine and the
PDF libraries installed on it) is the same.

For every run the harness keeps, under `results/<name>/runs/<agent>/<arm>/<task>/<n>/`:

- `out.pdf`, the file the agent produced (if any)
- `transcript.jsonl.gz`, the agent's own event stream, unedited
- `work/`, the other files the agent left in its folder (its script or its document)
- `run.json`, the measurements and the result of `verify.py` on the PDF

`report.py` turns those into the tables of the README.
"""

import argparse
import concurrent.futures
import gzip
import json
import os
import pathlib
import random
import re
import shutil
import subprocess
import sys
import time

import verify
import matched_runtime

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
TASKS = HERE / "tasks"
SKILL = ROOT / "skills" / "pressjet-pdf"
BINARY = ROOT / "target" / "static" / "release" / "pressjet"

PROMPT = (
    "Read TASK.md in the current directory and produce the PDF it asks for, saved as out.pdf in "
    "this directory. Work only inside this directory. Meet every requirement, check your result, "
    "and when out.pdf is final reply with one line saying it is done."
)
# Where each agent looks for the skills of a project.
SKILL_FOLDER = {"claude": ".claude/skills", "codex": ".agents/skills"}
# Files a run may leave behind that are worth keeping, by size.
KEPT_BYTES = 2 * 1024 * 1024
HIDDEN = {"checks.json"}
UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
# A skill file outside the run's folder: one the user of this machine has installed.
FOREIGN_SKILL = re.compile(r"/home/user/[^\s'\"]*SKILL\.md")
OMITTED = "[omitted: this command printed a skill installed on the machine, which is not part of this repository]"


PRESET_HINT = (
    " This app already has a reviewed layout for this task. Use "
    "`pressjet-template render dispatch-slips labels.json out.pdf` to apply it."
)


def command(agent: str, model: str | None, effort: str | None, prompt: str = PROMPT) -> list[str]:
    if agent == "claude":
        chosen = ["--model", model] if model else []

        return ["claude", "-p", prompt, *chosen, "--setting-sources", "project", "--strict-mcp-config",
                "--output-format", "stream-json", "--verbose", "--no-session-persistence",
                "--permission-mode", "bypassPermissions"]

    chosen = ["-m", model] if model else []
    reasoning = ["-c", f'model_reasoning_effort="{effort}"'] if effort else []

    return ["codex", "exec", "--json", "--ephemeral", "--skip-git-repo-check", "--ignore-user-config",
            "-s", "workspace-write", *chosen, *reasoning, prompt]


def environment(arm: str, tools: pathlib.Path, libraries: pathlib.Path | None) -> dict[str, str]:
    """A clean environment: the user's home (for the agent's login), a PATH and, when given, the
    Python libraries both arms may import. Nothing else is inherited."""
    path = [str(tools)] if arm == "pressjet" else []

    path.append(os.environ["PATH"])

    variables = {"HOME": os.environ["HOME"], "USER": os.environ.get("USER", ""), "PATH": ":".join(path),
                 "LANG": "C.UTF-8", "TERM": "dumb"}

    if libraries:
        variables["PYTHONPATH"] = str(libraries.resolve())

    return variables


def clean_codex_home(work: pathlib.Path) -> tuple[pathlib.Path, dict[str, str]]:
    """A home for one Codex run that holds only the login, outside the run's folder: skills,
    plugins and settings the user installed for themselves stay out of the measurement."""
    home = work.parent / f"{work.name}.home"
    shutil.rmtree(home, ignore_errors=True)
    (home / ".codex").mkdir(parents=True, mode=0o700)
    login = pathlib.Path(os.environ["HOME"]) / ".codex" / "auth.json"

    if login.exists():
        shutil.copy(login, home / ".codex" / "auth.json")

    return home, {"HOME": str(home), "CODEX_HOME": str(home / ".codex")}


def measure_claude(events: list[dict]) -> dict:
    result = next((event for event in reversed(events) if event.get("type") == "result"), {})
    start = next((event for event in events if event.get("subtype") == "init"), {})
    usage = result.get("usage", {})
    calls = [block for event in events if event.get("type") == "assistant"
             for block in event.get("message", {}).get("content", []) if block.get("type") == "tool_use"]
    commands = [call.get("input", {}).get("command", "") for call in calls if call.get("name") == "Bash"]
    fresh = usage.get("input_tokens", 0) + usage.get("cache_creation_input_tokens", 0)

    return {
        "model": start.get("model"),
        "agentVersion": start.get("claude_code_version"),
        "skills": [skill for skill in start.get("skills", []) if "pdf" in skill],
        "failed": bool(result.get("is_error", True)),
        "inputTokens": fresh + usage.get("cache_read_input_tokens", 0),
        "cachedInputTokens": usage.get("cache_read_input_tokens", 0),
        "outputTokens": usage.get("output_tokens", 0),
        "costUsd": result.get("total_cost_usd"),
        "turns": result.get("num_turns"),
        "toolCalls": len(calls),
        "usedPressjet": any("pressjet" in text for text in commands),
        "usedSkill": any(call.get("name") == "Skill" for call in calls),
    }


def measure_codex(events: list[dict]) -> dict:
    usage = [event.get("usage", {}) for event in events if event.get("type") == "turn.completed"]
    items = [event.get("item", {}) for event in events if event.get("type") == "item.completed"]
    commands = [item.get("command", "") for item in items if item.get("type") == "command_execution"]
    total = lambda name: sum(entry.get(name, 0) for entry in usage)

    return {
        "model": None,
        "agentVersion": None,
        "skills": [],
        "failed": not usage or any(event.get("type") in ("error", "turn.failed") for event in events),
        "inputTokens": total("input_tokens"),
        "cachedInputTokens": total("cached_input_tokens"),
        "outputTokens": total("output_tokens"),
        "costUsd": None,
        "turns": None,
        "toolCalls": sum(item.get("type") != "agent_message" and item.get("type") != "reasoning" for item in items),
        "usedPressjet": any("pressjet" in text for text in commands),
        "usedSkill": any("SKILL.md" in text for text in commands),
    }


def publishable(stream: str, work: pathlib.Path) -> str:
    """The transcript as it is published. Three things are changed and nothing else: the paths of
    this machine, identifiers (session, account and installation ids, all UUIDs), and the output
    of any command that printed a skill installed on the machine outside the run's folder, whose
    text is not ours to publish."""
    stream = stream.replace(str(work), "/work").replace(os.environ["HOME"], "/home/user")
    stream = UUID.sub("00000000-0000-0000-0000-000000000000", stream)
    lines = []

    for line in stream.splitlines():
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            lines.append(line)
            continue

        item = event.get("item") if isinstance(event, dict) else None

        if isinstance(item, dict) and FOREIGN_SKILL.search(item.get("command", "")) and "aggregated_output" in item:
            item["aggregated_output"] = OMITTED
            line = json.dumps(event, ensure_ascii=False)

        lines.append(line)

    return "\n".join(lines) + "\n"


def run_one(agent: str, arm: str, task: str, number: int, options: argparse.Namespace, out: pathlib.Path) -> dict:
    folder = out / "runs" / agent / arm / task / str(number)
    work = options.work / f"{out.name}-{agent}-{arm}-{task}-{number}"

    if options.resume and (folder / "run.json").exists():
        return json.loads((folder / "run.json").read_text())

    if options.matched and folder.exists():
        raise FileExistsError(f"Matched study cell already exists: {folder}. Use a fresh study name or --resume.")
    shutil.rmtree(work, ignore_errors=True)
    shutil.rmtree(folder, ignore_errors=True)
    work.mkdir(parents=True)
    folder.mkdir(parents=True)

    for source in (TASKS / task).iterdir():
        if source.name not in HIDDEN:
            shutil.copy(source, work / source.name)

    given = {path.name for path in work.iterdir()}

    if arm == "pressjet":
        shutil.copytree(SKILL, work / SKILL_FOLDER[agent] / SKILL.name)

    model = options.claude_model if agent == "claude" else options.codex_model
    started = time.monotonic()
    timed_out = False

    prompt = PROMPT + PRESET_HINT if options.preset_hint else PROMPT
    args = command(agent, model, options.codex_effort, prompt)
    env = environment(arm, options.tools, options.libraries)
    home = None
    if agent == "codex" and options.clean_home:
        home, variables = clean_codex_home(work)
        env.update(variables)
    if options.matched:
        env["PRESSJET_BENCH_OPERATIONS"] = str(work / ".renderer-operations")
        if agent == "codex":
            # Codex already creates a workspace-write sandbox. Nesting it inside bwrap
            # prevents shell tools from starting on hosts with restricted user namespaces.
            scratch = work / ".tmp"
            scratch.mkdir()
            env["TMPDIR"] = str(scratch)
        else:
            args = matched_runtime.isolate(args, work, agent, options.tools, arm, options.libraries)
    try:
        process = subprocess.run(args, cwd=work, env=env, stdin=subprocess.DEVNULL,
                                 capture_output=True, text=True, timeout=options.timeout)
        stream, stderr, exit_code = process.stdout, process.stderr, process.returncode
    except subprocess.TimeoutExpired as expired:
        timed_out = True
        stream = expired.stdout.decode() if isinstance(expired.stdout, bytes) else (expired.stdout or "")
        stderr, exit_code = "timeout", None

    seconds = time.monotonic() - started
    if home:
        shutil.rmtree(home, ignore_errors=True)
    events = []

    for line in stream.splitlines():
        try:
            events.append(json.loads(line))
        except json.JSONDecodeError:
            pass

    if options.matched:
        private = options.work / "private" / folder.relative_to(out)
        matched_runtime.save_evidence(folder, private, stream, stderr, events)
    else:
        with gzip.open(folder / "transcript.jsonl.gz", "wt") as transcript:
            transcript.write(publishable(stream, work))

    produced = work / "out.pdf"

    if produced.exists():
        shutil.copy(produced, folder / "out.pdf")

    kept = folder / "work"

    for path in ([] if options.matched else sorted(work.rglob("*"))):
        relative = path.relative_to(work)
        skipped = relative.parts[0].startswith(".") or relative.name in given or relative.name == "out.pdf" or "__pycache__" in relative.parts

        if path.is_file() and not skipped and path.stat().st_size <= KEPT_BYTES and path.suffix not in (".png", ".pdf"):
            (kept / relative).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(path, kept / relative)

    measured = (measure_claude if agent == "claude" else measure_codex)(events)

    if agent == "codex":
        measured["model"] = model

    checks = json.loads((TASKS / task / "checks.json").read_text())
    record = {
        "agent": agent, "arm": arm, "task": task, "repetition": number, "seconds": round(seconds, 1),
        "timedOut": timed_out, **measured, "verify": verify.verify(checks, str(folder / "out.pdf")),
    }

    if options.matched:
        record["exitCode"] = exit_code
        if options.preset_hint:
            record["presetHint"] = True
        if options.clean_home:
            record["cleanHome"] = True
        record["rendererOperations"] = matched_runtime.operation_counts(work)
        record["usedPressjet"] = any(op in ("pressjet render (0)", "pressjet-template render (0)")
                                      for op in record["rendererOperations"])
        record["usageReported"] = any(event.get("type") in ("turn.completed", "result")
                                       and "output_tokens" in (event.get("usage") or {}) for event in events)

    (folder / "run.json").write_text(json.dumps(record, indent=1, ensure_ascii=False) + "\n")
    shutil.rmtree(work, ignore_errors=True)

    verdict = "ok" if record["verify"]["ok"] else f"{record['verify']['passed']}/{record['verify']['total']}"
    print(f"{agent:6} {arm:8} {task:9} #{number}  {seconds:6.0f}s  out {record['outputTokens']:>6}  in {record['inputTokens']:>8}  {verdict}", flush=True)

    return record


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)

    parser.add_argument("--name", required=True, help="the results folder, usually a date")
    parser.add_argument("--agents", nargs="+", default=["codex", "claude"], choices=["codex", "claude"])
    parser.add_argument("--arms", nargs="+", default=["baseline", "pressjet"], choices=["baseline", "pressjet"])
    parser.add_argument("--tasks", nargs="+", default=sorted(p.parent.name for p in TASKS.glob("*/TASK.md")))
    parser.add_argument("--repetitions", type=int, default=3)
    parser.add_argument("--first", type=int, default=1, help="the number of the first repetition, to add runs")
    parser.add_argument("--resume", action="store_true", help="keep the runs already recorded and do only the missing ones")
    parser.add_argument("--jobs", type=int, default=3, help="runs in parallel")
    parser.add_argument("--timeout", type=int, default=1200, help="seconds before a run is stopped")
    parser.add_argument("--claude-model", default="sonnet")
    parser.add_argument("--codex-model", default=None)
    parser.add_argument("--codex-effort", default=None)
    parser.add_argument("--libraries", type=pathlib.Path, default=None, help="a folder of Python packages both arms get on PYTHONPATH")
    parser.add_argument("--work", type=pathlib.Path, default=pathlib.Path(os.environ.get("TMPDIR", "/tmp")) / "pressjet-agent-bench")
    parser.add_argument("--matched", action="store_true", help="isolated replication with SDK templates, counterbalanced arms and public usage-only traces")
    parser.add_argument("--clean-home", action="store_true", help="run Codex with a home that holds only its login, without the user's skills")
    parser.add_argument("--preset-hint", action="store_true", help="separate guided-dispatch study: tell the agent the reviewed template command")
    options = parser.parse_args()
    if options.preset_hint and (not options.matched or options.arms != ["pressjet"]
                                or not set(options.tasks) <= {"dispatch-1", "dispatch-200"}):
        parser.error("--preset-hint requires --matched --arms pressjet and only dispatch tasks")

    if "pressjet" in options.arms and not BINARY.exists():
        print(f"No binary at {BINARY}; build it with scripts/build-binary.sh", file=sys.stderr)

        return 1

    out = HERE / "results" / options.name
    out.mkdir(parents=True, exist_ok=True)
    # Multiple batches and resumed runs can contribute to the same study.
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    provenance = {"commit": revision, "command": ["python3", "bench/agents/run.py", *sys.argv[1:]],
                  "python": sys.version.split()[0]}
    with (out / "invocations.jsonl").open("a") as history:
        history.write(json.dumps(provenance) + "\n")
    options.tools = options.work / "tools"
    options.tools.mkdir(parents=True, exist_ok=True)
    if options.matched:
        matched_runtime.prepare(options.tools, BINARY)
    else:
        shutil.copy(BINARY, options.tools / "pressjet")

    runs = [(agent, arm, task, number)
            for number in range(options.first, options.first + options.repetitions)
            for task in options.tasks for agent in options.agents for arm in options.arms]

    if options.matched:
        runs = []
        for number in range(options.first, options.first + options.repetitions):
            tasks = list(options.tasks)
            random.Random(7641 + number).shuffle(tasks)
            for index, task in enumerate(tasks):
                for agent in options.agents:
                    arms = options.arms if (number + index) % 2 else reversed(options.arms)
                    runs.extend((agent, arm, task, number) for arm in arms)

    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        list(pool.map(lambda run: run_one(*run, options, out), runs))

    return 0


if __name__ == "__main__":
    sys.exit(main())
