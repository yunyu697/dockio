"""Render the icon candidates to PNG at the sizes a Windows app actually uses.

Authored as SVG so the geometry stays a single source; this script only
rasterises it. Headless Edge is used because it is already a build dependency of
the offscreen probes — no extra rasteriser to install.

    python scripts/render_icons.py            # 1024 / 256 / 48 / 32 / 16
    python scripts/render_icons.py 1024 32    # only the sizes you need

Output: assets/icons-src/png/<candidate>-<size>.png
"""

from __future__ import annotations

import asyncio
import base64
import http.server
import json
import os
import subprocess
import sys
import threading
import time
import urllib.request
from functools import partial

import websockets

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "assets", "icons-src")
OUT = os.path.join(SRC, "png")
PORT = 5299
DEBUG_PORT = 9899
EDGE_CANDIDATES = [
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
]
SIZES = [1024, 256, 48, 32, 16]


def find_edge() -> str:
    for path in EDGE_CANDIDATES:
        if os.path.exists(path):
            return path
    raise SystemExit("找不到 Edge，无法栅格化")


def serve() -> http.server.ThreadingHTTPServer:
    handler = partial(http.server.SimpleHTTPRequestHandler, directory=SRC)
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def wait_for_debug() -> str:
    for _ in range(80):
        try:
            tabs = json.load(urllib.request.urlopen("http://127.0.0.1:%d/json" % DEBUG_PORT))
            page = next(t for t in tabs if t["type"] == "page")
            return page["webSocketDebuggerUrl"]
        except Exception:
            time.sleep(0.4)
    raise SystemExit("Edge 调试端口没起来")


async def render(svg_name: str, sizes: list[int]) -> None:
    ws_url = wait_for_debug()
    stem = os.path.splitext(svg_name)[0]
    async with websockets.connect(ws_url, max_size=None) as ws:
        rid = 0

        async def call(method: str, **params):
            nonlocal rid
            rid += 1
            await ws.send(json.dumps({"id": rid, "method": method, "params": params}))
            while True:
                msg = json.loads(await ws.recv())
                if msg.get("id") == rid:
                    return msg

        await call("Page.enable")
        # 圆角以外的区域必须是透明的：不设这个覆盖，截图会把底板白铺进来，
        # 贴到任务栏或浅色侧栏上就是一圈白角。
        await call(
            "Emulation.setDefaultBackgroundColorOverride",
            color={"r": 0, "g": 0, "b": 0, "a": 0},
        )
        url = "http://127.0.0.1:%d/%s" % (PORT, svg_name)
        for size in sizes:
            await call(
                "Emulation.setDeviceMetricsOverride",
                width=size,
                height=size,
                deviceScaleFactor=1,
                mobile=False,
            )
            await call("Page.navigate", url=url)
            await asyncio.sleep(0.35)
            shot = await call(
                "Page.captureScreenshot",
                format="png",
                clip={"x": 0, "y": 0, "width": size, "height": size, "scale": 1},
                captureBeyondViewport=True,
            )
            path = os.path.join(OUT, "%s-%d.png" % (stem, size))
            with open(path, "wb") as fh:
                fh.write(base64.b64decode(shot["result"]["data"]))
            print("%-34s %4dpx  %6d B" % (os.path.basename(path), size, os.path.getsize(path)))


def main() -> None:
    sizes = [int(a) for a in sys.argv[1:]] or SIZES
    os.makedirs(OUT, exist_ok=True)
    svgs = sorted(f for f in os.listdir(SRC) if f.endswith(".svg"))
    if not svgs:
        raise SystemExit("assets/icons-src 里没有 SVG")
    serve()
    profile = os.path.join(os.environ.get("TEMP", "/tmp"), "dockio-icon-profile")
    proc = subprocess.Popen(
        [
            find_edge(),
            "--headless=new",
            "--disable-gpu",
            "--hide-scrollbars",
            "--remote-debugging-port=%d" % DEBUG_PORT,
            "--user-data-dir=" + profile,
            "about:blank",
        ],
        creationflags=0x08000000 if os.name == "nt" else 0,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        for svg in svgs:
            asyncio.run(render(svg, sizes))
    finally:
        proc.terminate()


if __name__ == "__main__":
    main()
