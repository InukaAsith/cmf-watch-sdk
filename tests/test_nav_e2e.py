"""Navigation (sdk/examples/nav) with its stand-in phone (hosts/navhost.py, the cached London route), in the emulator.

  WP2_E2E=1 uv run --locked python -m unittest tests.test_nav_e2e -v

Standing still on the route: the turn view, a tap (the map view), a drag (the map moves under the finger, "you" with
it, the recenter button), the recenter button (back round us), the turn pill (the turn view again). Frames in
runs/nav/.
"""
import asyncio, threading, unittest

from tests.e2e.harness import E2E, installed, open_app
from tests.test_demo_e2e import save_png
from tests.test_throughput_e2e import bind
from wp2apps import paths
from wp2apps.channel import Channel

import sys
sys.path.insert(0, str(paths.ROOT / "hosts"))
import navhost  # noqa: E402

OUT = paths.ROOT / "runs" / "nav"
# view.rs: RECENTER; the next turn's pill
RECENTER, PILL = (398, 250), (233, 390)


def tap(emu, xy, pause=1.5):
    emu.send(f"t 1 {xy[0]} {xy[1]}", f"t 0 {xy[0]} {xy[1]}", pause=pause)


def shot(emu, name):
    OUT.mkdir(parents=True, exist_ok=True)
    save_png(OUT / f"{name}.png", *emu.frame())


@unittest.skipUnless(E2E, "WP2_E2E=1")
class NavTest(unittest.TestCase):
    def test_routing_map_pans_and_recentres(self):
        log: list[str] = []
        route = navhost.Route(navhost.osrm((51.50797, -0.12804), (51.51939, -0.12697)))
        with installed(["loader", "nav"], name="nav") as (emu, port):
            key = asyncio.run(bind(port))
            open_app(emu, 0)
            start = emu.frame()[2]

            def host():
                async def run():
                    ch = Channel(hci_port=port)
                    ch.key = key
                    async with ch:
                        await navhost.send_route(ch, route)
                        # a crawl (as good as standing still): the frames only change when the screen does
                        asyncio.create_task(navhost.drive(ch, route, 0.001, 1.0))
                        while True:
                            m = (await ch.recv()).data
                            log.append(repr(m[:8]))
                            if m == b"R":
                                await navhost.send_route(ch, route)
                            elif m[:1] == b"M" and len(m) == 6:
                                asyncio.create_task(navhost.send_scene(ch, route, m))
                try:
                    asyncio.run(run())
                except Exception as e:  # noqa: BLE001 (the emulator going away ends it)
                    log.append(f"host ended: {e!r}")

            threading.Thread(target=host, daemon=True).start()
            for _ in range(40):
                emu.sleep(0.5)
                if emu.frame()[2] != start:
                    break
            emu.sleep(2)
            shot(emu, "1-turns")
            turns = emu.frame()[2]
            self.assertNotEqual(turns, start, log)

            tap(emu, (233, 233), pause=3)
            shot(emu, "2-map")
            nav_map = emu.frame()[2]
            self.assertNotEqual(nav_map, turns, "a tap shows the map")

            emu.send("t 1 200 200", "t 1 230 240", "t 1 260 290", pause=1)
            shot(emu, "3-dragging")
            self.assertNotEqual(emu.frame()[2], nav_map, "the map follows the finger")
            emu.send("t 0 260 290", pause=1.5)
            dragged = emu.frame()[2]

            tap(emu, RECENTER, pause=2)
            shot(emu, "4-recentred")
            self.assertNotEqual(emu.frame()[2], dragged, "◎ recentred the map")
            self.assertEqual(emu.frame()[2], nav_map, "just as before the drag: no ◎, nothing left behind")

            tap(emu, PILL, pause=2)
            shot(emu, "5-turns-again")
            self.assertNotEqual(emu.frame()[2], nav_map, "the pill: back to the turn view")
            uart = emu.uart()
            for bad in ("MllcFailedHook", "ZEPHYR FATAL ERROR"):
                self.assertNotIn(bad, uart)
