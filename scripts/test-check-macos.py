import plistlib
import tempfile
import unittest
from pathlib import Path

from check_macos import BINARY, VERSION, check


class PackageTests(unittest.TestCase):
    def test_rejects_debug_data_links_and_wrong_bundle(self):
        with tempfile.TemporaryDirectory() as folder:
            app = Path(folder)
            binary = app / BINARY
            binary.parent.mkdir(parents=True)
            plist = app / "Contents/Info.plist"
            info = {"CFBundleIdentifier": "org.prospectingworkbench.desktop",
                    "CFBundleExecutable": binary.name, "CFBundleShortVersionString": VERSION}
            plist.write_bytes(plistlib.dumps(info))
            binary.write_bytes(b"release")
            check(app)
            for marker in [b"/Users/" + b"sample/work/", b"PROSPECTOR_TEST_ROOT", str(Path.home()).encode()]:
                binary.write_bytes(marker)
                with self.assertRaises(ValueError):
                    check(app)
            binary.write_bytes(b"release")
            file = app / "contacts.sqlite3"
            file.touch()
            with self.assertRaises(ValueError):
                check(app)
            file.unlink()
            file.symlink_to(binary)
            with self.assertRaises(ValueError):
                check(app)
            file.unlink()
            info["CFBundleIdentifier"] = "test"
            plist.write_bytes(plistlib.dumps(info))
            with self.assertRaises(ValueError):
                check(app)


if __name__ == "__main__":
    unittest.main()
