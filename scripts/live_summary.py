"""Public evaluation boundary. Never forward evaluator output, even on failure."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

FIELDS = ("found", "withWebsite", "researched", "withPageEvidence", "strong", "near", "wallSeconds")
COMMAND = ["cargo", "test", "--locked", "--manifest-path", "src-tauri/Cargo.toml",
           "live_search_yield_eval", "--", "--ignored"]


def counts(report):
    rows = report["requests"]
    if type(rows) is not list or not 1 <= len(rows) <= 100:
        raise ValueError
    result = []
    for row in rows:
        if row.get("error") is not None:
            raise ValueError
        data = {key: row[key] for key in FIELDS}
        if any(type(v) is not int or not 0 <= v <= 99_999_999 for v in data.values()):
            raise ValueError
        result.append(data)
    return {"requests": result}


def main(output=Path("artifacts/live-eval-summary.json")):
    try:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.unlink(missing_ok=True)
        with tempfile.TemporaryDirectory() as tmp:
            raw = Path(tmp) / "result.json"
            env = dict(os.environ, LIVE_EVAL_REPORT=str(raw), PROSPECTOR_COUNTS_ONLY="1")
            subprocess.run(COMMAND, env=env, check=True, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)
            public = json.dumps(counts(json.loads(raw.read_text())), indent=2)
        with output.open("x") as stream:
            stream.write(public + "\n")
        print(public)
        return 0
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, AttributeError):
        print("Evaluation failed. No report will be published.", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
