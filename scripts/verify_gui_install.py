#!/usr/bin/env python3
"""Verify embedded SPA assets and HTTP API behavior in the installed native GUI."""
import json
from pathlib import Path
import re
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

assay = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as tmp:
    workspace = Path(tmp)
    data_dir = workspace / "data"
    config = workspace / "config.toml"
    config.write_text("", encoding="utf-8")

    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]

    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    base = f"http://127.0.0.1:{port}"
    with (workspace / "gui.log").open("w+b") as log:
        proc = subprocess.Popen(
            [
                assay,
                "--config",
                config,
                "--data-dir",
                data_dir,
                "gui",
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
            ],
            cwd=workspace,
            stdout=log,
            stderr=log,
        )
        try:
            health = None
            for _ in range(100):
                assert proc.poll() is None, "GUI exited during startup"
                try:
                    with opener.open(base + "/api/health", timeout=1) as response:
                        health = json.load(response)
                    break
                except OSError:
                    time.sleep(0.1)
            else:
                raise AssertionError("GUI never became ready")

            with opener.open(base + "/", timeout=5) as response:
                html = response.read().decode("utf-8")
            assets = set(re.findall(r'(?:src|href)="(/assets/[^"]+)"', html))
            assert any(asset.endswith(".js") for asset in assets), html[:400]
            assert any(asset.endswith(".css") for asset in assets), html[:400]
            for asset in sorted(assets):
                with opener.open(base + asset, timeout=5) as response:
                    assert response.read(), f"Embedded asset is empty: {asset}"

            with opener.open(base + "/api/experiments", timeout=5) as response:
                payload = json.load(response)
            assert isinstance(payload, dict) and isinstance(payload.get("experiments"), list), payload
        except Exception:
            log.seek(0)
            print(log.read().decode(errors="replace"), file=sys.stderr)
            raise
        finally:
            if proc.poll() is None:
                proc.send_signal(signal.SIGINT)
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
                raise

print("Packaged GUI assets and HTTP API passed:", health)
