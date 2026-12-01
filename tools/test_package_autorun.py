"""Contract test for the generated autorun staging script.

The script cannot touch a real MPC from a host test, so this test runs the
generated shell in a throw-away directory with its absolute paths remapped and
a stub systemctl.  It covers the repeated-invocation bug directly: the first
run stages the library and writes the drop-in; the second must stop at the
per-boot marker without touching either file.
"""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "tools/package_autorun.py"
FIRMWARE = "test-firmware"


class AutorunStagingTest(unittest.TestCase):
    def setUp(self):
        self.directory = Path(tempfile.mkdtemp(prefix="autorun-test-"))
        self.run = self.directory / "run"
        self.bin = self.directory / "bin"
        self.run.mkdir()
        self.bin.mkdir()
        (self.directory / "stock").write_bytes(b"stock firmware")
        (self.directory / "minimod.so").write_bytes(b"preload bytes")
        (self.bin / "systemctl").write_text("#!/bin/sh\nexit 0\n")
        (self.bin / "sleep").write_text("#!/bin/sh\nexit 0\n")
        (self.bin / "grep").write_text("#!/bin/sh\nexit 1\n")
        for command in ("systemctl", "sleep", "grep"):
            (self.bin / command).chmod(0o755)
        self.script = self.directory / "autorun.sh"
        subprocess.run(
            [
                sys.executable,
                str(PACKAGE),
                str(self.directory),
                "minimod",
                "MiniMod",
                FIRMWARE,
                "CUSTOM=1",
            ],
            check=True,
        )
        text = self.script.read_text()
        # Keep the staging logic intact but avoid the real firmware checksum
        # and system paths in this host test.
        text = text.replace("/usr/bin/MPC Sample", str(self.directory / "stock"))
        text = text.replace("sha256sum", "true")
        text = text.replace("/run/", str(self.run) + "/")
        text = text.replace(
            'FW="' + FIRMWARE + '"',
            'FW=""',
        )
        self.script.write_text(text)
        self.env = dict(os.environ, PATH=str(self.bin) + os.pathsep + os.environ["PATH"])

    def tearDown(self):
        shutil.rmtree(self.directory, ignore_errors=True)

    def _run(self):
        subprocess.run(["sh", str(self.script)], env=self.env, check=True)

    def test_second_run_does_not_touch_the_staged_library_or_drop_in(self):
        self._run()
        drop_in = self.run / "systemd/system/ac50.service.d/minimod.conf"
        staged = self.run / "minimod.so"
        marker = self.run / "minimod-sd-started"
        self.assertTrue(marker.is_dir())
        self.assertTrue(staged.is_file())
        self.assertIn("Environment=CUSTOM=1\n", drop_in.read_text())
        self.assertFalse(list(self.run.glob("minimod.so.tmp.*")))

        sentinel = "DROPPED=CUSTOM\n"
        drop_in.write_text(sentinel)
        before = staged.read_bytes()
        self._run()
        self.assertEqual(staged.read_bytes(), before, "second run rewrote the mapped library")
        self.assertEqual(drop_in.read_text(), sentinel, "second run rewrote the drop-in")

    def test_generated_script_stages_atomically_and_checks_the_marker_first(self):
        text = self.script.read_text()
        marker = text.index('if ! mkdir "$MARK"')
        stage = text.index('cp "$DIR/minimod.so" "$STAGED"')
        drop_in = text.index('printf \'[Service]')
        self.assertLess(marker, stage, "marker must be acquired before staging")
        self.assertLess(stage, drop_in, "staging must precede the drop-in write")
        self.assertIn(f'mv -f "$STAGED" {self.run}/minimod.so', text)


if __name__ == "__main__":
    unittest.main()
