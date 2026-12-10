#!/usr/bin/env python3
"""Exercise the native installer, packaged CLI, MCP App server, and embedded GUI."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib

root = Path(__file__).resolve().parents[1]
dist = Path(sys.argv[1]).resolve()
(archive,) = dist.glob("*.tar.gz")
version = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
assert archive.name.startswith(f"assay-{version}-"), archive.name
checksums = archive.with_name(archive.name + ".sha256")
with archive.open("rb") as file:
    digest = hashlib.file_digest(file, "sha256").hexdigest()
assert checksums.read_text(encoding="utf-8") == f"{digest}  {archive.name}\n"

with tarfile.open(archive) as tar:
    assert set(tar.getnames()) == {"assay", "LICENSE", "INSTALL.md"}
    binary = tar.getmember("assay")
    assert binary.isfile() and binary.mode & 0o111

with tempfile.TemporaryDirectory() as tmp:
    temp = Path(tmp)
    home = temp / "home"
    home.mkdir()
    config = home / ".config/assay/config.toml"
    config.parent.mkdir(parents=True)
    config.write_text("# existing config\n", encoding="utf-8")
    before_config = config.read_bytes()

    sample_request = temp / "sample.json"
    sample_request.write_text(
        json.dumps(
            {
                "model": "gpt-4o-mini",
                "instructions": "You are a helpful assistant.",
                "input": [{"role": "user", "content": "Hello"}],
            }
        ),
        encoding="utf-8",
    )

    # Serve only this candidate and its checksum from a disposable fixture
    # so the release can be tested offline before GitHub publishes it.
    fixtures = temp / "bin"
    fixtures.mkdir()
    curl = fixtures / "curl"
    curl.write_text(
        f"#!{sys.executable}\n"
        "import shutil, sys\n"
        f"base = 'https://github.com/yiminspace/assay/releases/download/v{version}/'\n"
        f"assets = {{{archive.name!r}: {str(archive)!r}, 'SHA256SUMS': {str(checksums)!r}}}\n"
        "url, = [arg for arg in sys.argv[1:] if arg.startswith('https://')]\n"
        "assert url.startswith(base), url\n"
        "shutil.copyfile(assets[url[len(base):]], sys.argv[sys.argv.index('-o') + 1])\n",
        encoding="utf-8",
    )
    curl.chmod(0o755)
    env = {
        "HOME": str(home),
        "PATH": str(fixtures) + os.pathsep + os.defpath,
        "ASSAY_UPDATE_CHECK": "0",
        "ASSAY_AUTO_UPDATE": "0",
    }
    install_dir = home / ".local/bin"
    subprocess.run(
        ["/bin/sh", root / "install.sh", "--version", version, "--dir", install_dir],
        env=env,
        check=True,
        timeout=30,
    )
    assay = install_dir / "assay"
    assert assay.is_symlink()
    assert os.readlink(assay) == ".assay/current"

    runtime_env = dict(env, PATH="/nonexistent")
    installed = subprocess.check_output([assay, "--version"], env=runtime_env, text=True, timeout=10).strip()
    assert installed == f"assay {version}" or installed.startswith(f"assay {version} "), installed

    data_dir = temp / "data"
    imported = json.loads(
        subprocess.check_output(
            [assay, "--data-dir", data_dir, "import", sample_request, "--title", "Release smoke"],
            env=runtime_env,
            text=True,
            timeout=10,
        )
    )
    assert imported["id"].startswith("exp_"), imported

    listed = json.loads(
        subprocess.check_output(
            [assay, "--data-dir", data_dir, "list"],
            env=runtime_env,
            text=True,
            timeout=10,
        )
    )
    assert any(item["id"] == imported["id"] for item in listed), listed

    mcp_out = subprocess.check_output(
        [assay, "--data-dir", data_dir, "mcp"],
        env=runtime_env,
        timeout=10,
        input=b'{"jsonrpc":"2.0","id":1,"method":"tools/list"}\n',
    )
    tools = {tool["name"] for tool in json.loads(mcp_out)["result"]["tools"]}
    assert "open_assay" in tools, tools

    subprocess.run(
        [sys.executable, root / "scripts/verify_gui_install.py", assay],
        env=runtime_env,
        check=True,
        timeout=45,
    )
    assert config.read_bytes() == before_config, "existing config.toml was modified"

print("Native install, standalone CLI, MCP App server, and packaged GUI passed")
