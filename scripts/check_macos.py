"""Check the finished macOS bundle without printing matched paths or private data."""
import json
from pathlib import Path
import plistlib
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
VERSION = json.loads((ROOT / "package.json").read_text())["version"]
BINARY = "Contents/MacOS/prospecting-workbench"
ALLOWED = {BINARY, "Contents/Info.plist", "Contents/Resources/icon.icns",
           "Contents/_CodeSignature/CodeResources", "Contents/CodeResources"}
MARKERS = (b"PROSPECTOR_NATIVE_", b"PROSPECTOR_TEST_ROOT", b"Native fixture runner",
           b"org.prospectingworkbench.nativetest", b"SQLite format 3\x00\x10\x00\x01\x01",
           b"-----BEGIN PRIVATE KEY-----")
LOCAL_PATH = re.compile(rb"/(?:Users/[^/\x00]+/|home/[^/\x00]+/|private/var/folders/)")


def check(app):
    if not app.is_dir() or app.is_symlink():
        raise ValueError("Missing or linked app")
    seen = set()
    for path in app.rglob("*"):
        name = path.relative_to(app).as_posix()
        if path.is_symlink():
            raise ValueError("Link in release bundle")
        if path.is_dir() and any(item.startswith(name + "/") for item in ALLOWED):
            continue
        if name not in ALLOWED or not path.is_file():
            raise ValueError("Unexpected file in release bundle")
        seen.add(name)
        data = path.read_bytes()
        if LOCAL_PATH.search(data) or any(str(value).encode() in data for value in (ROOT, Path.home())):
            raise ValueError("Developer path in release bundle")
        if any(marker in data for marker in MARKERS):
            raise ValueError("Private data or native test marker in release bundle")
    if not {BINARY, "Contents/Info.plist"} <= seen:
        raise ValueError("Missing release files")
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    for field, expected in {"CFBundleIdentifier": "org.prospectingworkbench.desktop",
                            "CFBundleExecutable": Path(BINARY).name,
                            "CFBundleShortVersionString": VERSION}.items():
        if info.get(field) != expected:
            raise ValueError("Unexpected application identity or version")


if __name__ == "__main__":
    check(Path(sys.argv[1]))
    print("Verified package contents, paths, app identity and version.")
