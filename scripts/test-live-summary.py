import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import live_summary as summary


class Privacy(unittest.TestCase):
    def test_both_channels_private_even_on_failure(self):
        marker = "fictional-contact@example.invalid"
        row = {key: 3 for key in summary.FIELDS}
        for case in ("ok", "failed", "missing", "text", "bool", "source-error", "long-number"):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as tmp:
                target = Path(tmp) / "summary.json"
                target.write_text(marker)
                raw = []
                log = io.StringIO()

                def fake(cmd, *, env, stdout, stderr, check):
                    self.assertEqual((stdout, stderr, check),
                                     (subprocess.DEVNULL, subprocess.DEVNULL, True))
                    self.assertEqual(env["PROSPECTOR_COUNTS_ONLY"], "1")
                    data = dict(row, query=marker, matches=[{"quote": marker}], warnings=[marker])
                    if case == "failed":
                        raise subprocess.CalledProcessError(1, cmd, stderr=marker)
                    if case == "missing":
                        del data["near"]
                    if case == "source-error":
                        data["error"] = marker
                    if case in ("text", "bool", "long-number"):
                        data["found"] = {"text": marker, "bool": True, "long-number": 1234567890}[case]
                    path = Path(env["LIVE_EVAL_REPORT"])
                    raw.append(path)
                    path.write_text(json.dumps({"requests": [data], "extra": marker}))

                with patch.object(subprocess, "run", fake), contextlib.redirect_stdout(log), \
                        contextlib.redirect_stderr(log):
                    result = summary.main(target)
                self.assertNotIn(marker, log.getvalue())
                self.assertFalse(any(file.exists() for file in raw))
                if case == "ok":
                    self.assertEqual(result, 0)
                    self.assertEqual(json.loads(target.read_text()), {"requests": [row]})
                    self.assertEqual(json.loads(log.getvalue()), {"requests": [row]})
                else:
                    self.assertEqual(result, 1)
                    self.assertFalse(target.exists())


if __name__ == "__main__":
    unittest.main()
