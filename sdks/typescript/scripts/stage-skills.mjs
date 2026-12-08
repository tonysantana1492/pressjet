// The build starts with a clean dist and npm includes dist in both pack steps.
import { cp, readdir } from "node:fs/promises";

const skills = new URL("../../../skills/", import.meta.url);
for (const entry of await readdir(skills, { withFileTypes: true })) {
  if (!entry.isDirectory()) continue;
  const source = new URL(`${entry.name}/`, skills);
  const destination = new URL(`../dist/skills/${entry.name}/`, import.meta.url);
  await cp(source, destination, { recursive: true });
}
