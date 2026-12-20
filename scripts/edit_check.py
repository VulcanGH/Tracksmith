"""Verify Tracksmith Edit against the Editor using disposable MKV files."""

import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener


def run(*args, env=None):
    """Run a fixture tool or a complete native edit."""
    return subprocess.run(
        args, env=env, check=True, capture_output=True, text=True,
        encoding="utf-8", timeout=180,
    ).stdout


def tags(mkvmerge, path):
    """Read the container and track metadata relevant to Editor defaults."""
    doc = json.loads(run(mkvmerge, "-J", path))
    return (
        doc["container"]["properties"].get("title"),
        [tuple(t["properties"].get(key) for key in (
            "track_name", "language", "language_ietf", "default_track",
        )) for t in doc["tracks"]],
    )


def verify(exe, ffmpeg, mkvmerge, root):
    """Compare native cold and forwarded edits with a verified Editor save."""
    paths = {}
    for name in ("manual", "cold", "warm", "disabled"):
        folder = root / name
        folder.mkdir()
        paths[name] = folder / "Example movie.mkv"
    source = paths["manual"]
    run(
        ffmpeg, "-v", "error", "-f", "lavfi", "-i", "color=s=32x32:r=10",
        "-f", "lavfi", "-i", "sine=frequency=440", "-t", "1",
        "-c:v", "mpeg4", "-c:a", "aac", "-ac", "2", source,
    )
    initial = source.read_bytes()
    for name in ("cold", "warm", "disabled"):
        shutil.copyfile(source, paths[name])

    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    config = root / "running"
    cold_config = root / "standalone"
    editor_roots = [str(source.parent)]
    for directory, roots in ((config, editor_roots), (cold_config, [])):
        directory.mkdir()
        (directory / "config.json").write_text(json.dumps({
            "version": 1,
            "port": port,
            "media_roots": roots,
            "tools": {
                "mkvmerge": str(mkvmerge),
                "mkvextract": str(mkvmerge.with_name("mkvextract.exe")),
                "mkvpropedit": str(mkvmerge.with_name("mkvpropedit.exe")),
            },
        }), encoding="utf-8")
    env = {**os.environ, "TRACKSMITH_CONFIG_DIR": str(config)}
    run(
        exe, "--background", "--edit", "--", paths["cold"],
        env={**env, "TRACKSMITH_CONFIG_DIR": str(cold_config)},
    )
    assert not (cold_config / "session.json").exists()

    with subprocess.Popen(
        [exe, "--background", "--no-tray", "--port", str(port)],
        env=env, stdout=subprocess.DEVNULL,
    ) as service:
        try:
            verify_running(exe, mkvmerge, paths, initial, config, env, service)
        finally:
            service.terminate()
            service.wait(timeout=10)


def verify_running(exe, mkvmerge, paths, initial, config, env, service):
    """Exercise auth, rule parity, verification, and repeat calls."""
    opener = build_opener(ProxyHandler({}))
    deadline = time.monotonic() + 20
    while True:
        try:
            session = json.loads(
                (config / "session.json").read_text(encoding="utf-8")
            )
            break
        except FileNotFoundError:
            if service.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("Tracksmith did not start") from None
            time.sleep(0.05)
    origin = f'http://127.0.0.1:{session["port"]}'

    def api(action, body=None, expected=200):
        data = None if body is None else json.dumps(body).encode()
        request = Request(origin + "/api/" + action, data=data, headers={
            "Authorization": f'Bearer {session["token"]}',
            "Content-Type": "application/json",
        })
        try:
            with opener.open(request, timeout=120) as response:
                assert response.status == expected
                return json.load(response)
        except HTTPError as error:
            assert error.code == expected, error.read().decode()
            return None

    api("desktop/edit", {"path": str(paths["warm"])}, expected=403)
    assert paths["warm"].read_bytes() == initial
    inspected = api("inspect", {"path": str(paths["manual"])})
    deadline = time.monotonic() + 90
    while inspected["analysis"]["status"] == "pending" or inspected.get(
        "sections_pending"
    ):
        if time.monotonic() >= deadline:
            raise RuntimeError("Editor enrichment did not finish")
        inspected = api("enrichment", {"id": inspected["id"]})
        time.sleep(0.1)
    library = api("rules")
    profile = library["active_profile_id"]
    preview = api("rules/preview", {
        "inspection_id": inspected["id"], "profile_id": profile,
        "manual_edits": [],
    })
    assert preview["proposals"]
    plan = api("plans", {
        "inspection_id": inspected["id"],
        "edits": [proposal["edit"] for proposal in preview["proposals"]],
    })
    result = api("save", {"plan_id": plan["id"]})
    assert result["success"], result["discrepancies"]
    expected = tags(mkvmerge, paths["manual"])
    assert tags(mkvmerge, paths["cold"]) == expected

    run(exe, "--background", "--edit", "--", paths["warm"], env=env)
    assert tags(mkvmerge, paths["warm"]) == expected
    operations = list((config / "operations").glob("*.json"))
    assert len(operations) == 2
    assert all(
        json.loads(path.read_text(encoding="utf-8"))["report"]["success"]
        for path in operations
    )
    saved = paths["warm"].read_bytes()
    run(exe, "--background", "--edit", "--", paths["warm"], env=env)
    assert paths["warm"].read_bytes() == saved
    active_profile = next(
        p for p in library["profiles"] if p["id"] == profile
    )
    active_profile["auto_apply"] = False
    api("rules", library)
    run(exe, "--background", "--edit", "--", paths["disabled"], env=env)
    assert paths["disabled"].read_bytes() == initial
    assert len(list((config / "operations").glob("*.json"))) == 2


def main():
    """Run the focused Windows integration check."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--mkvmerge", type=Path, default=Path(
        r"C:\Program Files\MKVToolNix\mkvmerge.exe"
    ))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="tracksmith-edit-") as directory:
        verify(
            args.executable.resolve(), args.ffmpeg,
            args.mkvmerge.resolve(), Path(directory),
        )
    print("PASS: Explorer edit matches Editor and skips no-op saves")


if __name__ == "__main__":
    main()
