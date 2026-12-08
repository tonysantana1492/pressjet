"""Check the distributed Agent Skills and optionally build their release ZIPs."""
import argparse
import json
from pathlib import Path
import re
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]
SKILLS = ROOT / "skills"
PLUGIN = ROOT / "plugins/claude-code/skills"


def files(folder):
    result = {}
    for path in sorted(folder.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"Skill resources must be regular files: {path}")
        if path.is_file():
            result[path.relative_to(folder).as_posix()] = path.read_bytes()
    return result


def check_skill(folder):
    content = files(folder)
    guide = content["SKILL.md"].decode()
    front, _, body = guide.removeprefix("---\n").partition("\n---\n")
    if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", folder.name) or len(folder.name) > 64:
        raise ValueError(f"Invalid skill name: {folder.name}")
    if (not guide.startswith("---\n") or f"name: {folder.name}" not in front.splitlines()
            or not re.search(r"^description: \S", front, re.M) or not body.strip()):
        raise ValueError(f"Check the name, description and instructions in {folder}/SKILL.md")
    for name, data in content.items():
        if name.endswith(".json"):
            json.loads(data)
        if name.endswith(".md"):
            for link in re.findall(r"\]\(([^)#]+)", data.decode()):
                if link.startswith(("https://", "http://")):
                    continue
                target = (folder / name).parent / link
                if not target.resolve().is_relative_to(folder) or not target.is_file():
                    raise ValueError(f"{folder.name}/{name}: missing or external resource {link}")
    if content != files(PLUGIN / folder.name):
        raise ValueError(f"Stale Claude Code skill {folder.name}. Run scripts/sync-skill.sh")
    return content


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="Write one ZIP per skill to this directory")
    parser.add_argument("--installed", type=Path, help="Compare the skills in an installed package")
    args = parser.parse_args()
    version = json.loads((ROOT / "sdks/typescript/package.json").read_text())["version"]
    pdf = SKILLS / "pressjet-pdf"
    for name in ("invoice.template.json", "invoice.data.json"):
        if (pdf / "assets" / name).read_bytes() != (ROOT / "docs/agents/examples" / name).read_bytes():
            raise ValueError(f"Stale {name}. Run scripts/sync-skill.sh")
    guide = (ROOT / "crates/pressjet-server/src/skill.md").read_text()
    if (pdf / "SKILL.md").read_text().split("\n---\n", 1)[1].lstrip() != guide:
        raise ValueError("Stale PDF guide. Run scripts/sync-skill.sh")
    for folder in sorted(SKILLS.iterdir()):
        if not folder.is_dir():
            continue
        content = check_skill(folder)
        if args.installed and content != files(args.installed / folder.name):
            raise ValueError(f"Incomplete installed skill: {folder.name}")
        if args.output:
            args.output.mkdir(parents=True, exist_ok=True)
            archive = args.output / f"{folder.name}-skill-v{version}.zip"
            with ZipFile(archive, "w") as bundle:
                for name, data in content.items():
                    bundle.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
            with ZipFile(archive) as bundle:
                if {name: bundle.read(name) for name in bundle.namelist()} != content:
                    raise ValueError(f"Incomplete archive: {archive}")
        print(f"Checked {folder.name} ({len(content)} files)")


if __name__ == "__main__":
    main()
