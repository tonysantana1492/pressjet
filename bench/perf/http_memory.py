"""Run a throughput command and record the server container's cgroup v2 memory peaks."""

import json
import subprocess
import sys
import time
from pathlib import Path

name, *command = sys.argv[1:]
pid = subprocess.check_output(["docker", "inspect", "-f", "{{.State.Pid}}", name], text=True).strip()
group = Path("/sys/fs/cgroup") / Path(f"/proc/{pid}/cgroup").read_text().strip().split("0::")[1].lstrip("/")
anon = current = 0
with subprocess.Popen(command, stdout=subprocess.PIPE, text=True) as child:
    while child.poll() is None:
        stats = dict(line.split() for line in (group / "memory.stat").read_text().splitlines())
        anon = max(anon, int(stats["anon"]))
        current = max(current, int((group / "memory.current").read_text()))
        time.sleep(0.01)
    if child.returncode:
        sys.exit(child.returncode)
    result = json.loads(child.stdout.read())
    print(json.dumps(dict(result, anon_bytes=anon, current_bytes=current)))
