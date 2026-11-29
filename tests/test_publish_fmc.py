import importlib.machinery
import importlib.util
from pathlib import Path
import unittest

_path = str(Path(__file__).resolve().parents[1] / "scripts/publish-fmc")
_loader = importlib.machinery.SourceFileLoader("publish_fmc", _path)
fmc = importlib.util.module_from_spec(importlib.util.spec_from_loader("publish_fmc", _loader))
_loader.exec_module(fmc)


class ReleaseNotes(unittest.TestCase):
    def test_note_from_subject(self):
        self.assertEqual(fmc.note("feat(loader,sdk): GPS for apps (#21)"), "- GPS for apps.")
        self.assertEqual(fmc.note("Widget templates: columns cards (#23)"), "- Widget templates: columns cards.")
        self.assertEqual(fmc.note("fix: done."), "- Done.")

    def test_changelog_prepends_and_replaces_same_version(self):
        live = {"kind": "patched", "changelog": [{"version": "v2", "stub": 9, "notes": "old"},
                                                 {"version": "v1", "stub": 8, "notes": "x"}]}
        self.assertEqual(fmc.changelog(live, "v2", 10, "new"),
                         [{"version": "v2", "notes": "new", "stub": 10}, {"version": "v1", "stub": 8, "notes": "x"}])
        self.assertEqual(fmc.changelog({"kind": "loader"}, "d", 0, "n"), [{"version": "d", "notes": "n"}])


if __name__ == "__main__":
    unittest.main()
