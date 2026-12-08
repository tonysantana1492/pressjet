"""Regression checks for the published version and the next source build."""
import json
from pathlib import Path
from shutil import copyfile
import subprocess
from tempfile import TemporaryDirectory
import unittest

from published_release import CATALOG, INSTALL_FILES, MANIFEST, PACKAGE_READMES, release_outputs, stale_references

ROOT = Path(__file__).resolve().parents[1]


class PublishedReleaseTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name)
        for name in (*INSTALL_FILES, *PACKAGE_READMES, CATALOG, MANIFEST, "CHANGELOG.md", "Cargo.toml"):
            (self.repo / name).parent.mkdir(parents=True, exist_ok=True)
            copyfile(ROOT / name, self.repo / name)

    def set_version(self, public="8.7.6-beta.3", source="8.7.6-beta.4"):
        (self.repo / "Cargo.toml").write_text(f'[workspace.package]\nversion = "{source}"\n')
        manifest = json.loads((self.repo / MANIFEST).read_text())
        manifest.update(version=public, image_digest="sha256:" + "1" * 64, helm_chart_version="8.7.6")
        (self.repo / MANIFEST).write_text(json.dumps(manifest))
        old = (self.repo / "CHANGELOG.md").read_text()
        (self.repo / "CHANGELOG.md").write_text(old.replace("## Unreleased", f"## Unreleased\n\n## {public}", 1))

    def test_new_build_keeps_older_published_installers(self):
        release = json.loads((self.repo / MANIFEST).read_text())["version"]
        self.set_version(public=release)
        generated = release_outputs(self.repo)
        self.assertIn(f"PRESSJET_VERSION:-v{release}", generated[self.repo / "web/install.sh"])
        self.assertIn("pressjet@8.7.6-beta.4", generated[self.repo / "sdks/typescript/README.md"])

    def test_one_update_propagates_and_keeps_history(self):
        self.set_version()
        generated = release_outputs(self.repo)
        self.assertIn("Install-Beta_3-", generated[self.repo / "README.md"])
        self.assertIn("Real PDFs from PressJet Beta 9.", generated[self.repo / "README.md"])
        self.assertIn("pressjet==8.7.6b3", generated[self.repo / "docs/beta.md"])
        self.assertIn("## Earlier release · Beta 9", generated[self.repo / "docs/release-notes.md"])
        self.assertIn('appVersion: "8.7.6-beta.3"', generated[self.repo / "deploy/helm/pressjet/Chart.yaml"])
        dockerfile = generated[self.repo / "deploy/vercel-signing-demo/Dockerfile"]
        self.assertIn("pressjet:8.7.6-beta.3@sha256:" + "1" * 64, dockerfile)
        self.assertIn('pressjet@8.7.6-beta.3', generated[self.repo / "plugins/claude-code/.claude-plugin/plugin.json"])
        catalog = json.loads(generated[self.repo / CATALOG])
        self.assertEqual(catalog["sourceVersion"], "8.7.6-beta.4")
        self.assertEqual(catalog["githubTag"], "v8.7.6-beta.3")
        self.assertIn("Beta 9", catalog["features"][0]["published"])
        self.assertIn("Beta 3", catalog["features"][0]["published"])
        for path, text in generated.items():
            path.write_text(text)
        self.assertTrue(all(path.read_text() == text for path, text in release_outputs(self.repo).items()))

    def test_detects_a_stale_reference_on_a_new_web_page(self):
        self.set_version()
        path = self.repo / "web/extra.html"
        path.write_text("<a>Install Beta 9</a>\n")
        subprocess.run(["git", "init", "-q"], cwd=self.repo, check=True)
        subprocess.run(["git", "add", "web/extra.html"], cwd=self.repo, check=True)
        self.assertEqual(list(stale_references(self.repo)), ["web/extra.html:1: Beta 9 should be Beta 3"])


if __name__ == "__main__":
    unittest.main()
