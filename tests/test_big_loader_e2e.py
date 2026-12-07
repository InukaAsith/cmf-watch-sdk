"""Stub 11: a loader over the old 64 KiB budget installs, loads and starts an app (docs/abi-1.4.md, "Stub version")."""
import unittest
from unittest import skipUnless

from tests.e2e import harness
from tests.test_demo_e2e import save_png
from wp2apps import paths

SIZE = 0x1C000  # 112 KiB: over stub 10's 64 KiB, under stub 11's 128 KiB
LOADER_SIZE_OFF = 0x4EC  # StubRam.loader_size (wp2-core layout.rs)


@skipUnless(harness.E2E, "set WP2_E2E=1 (needs the emulator, netsimd and gdb)")
class BigLoaderTest(unittest.TestCase):
    def test_big_loader_runs_an_app(self):
        (paths.ROOT / "target" / "loader-big.wp2app").write_bytes(harness.padded("loader", SIZE, "loader"))
        with harness.installed(["loader-big", "hello"], name="big-loader") as (emu, _):
            harness.open_app(emu, row=0)
            save_png(emu.run / "app.png", *emu.frame())
            self.assertEqual(harness.u32(emu, harness.STUB_RAM + LOADER_SIZE_OFF), SIZE)
            self.assertEqual(emu.peek(harness.STUB_RAM + 6, 1), b"\x00", "hello (slot 0) is not running")
