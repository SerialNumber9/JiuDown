"""Validate the repository's manually authored FRAS index and source baseline."""

import argparse
import hashlib
import json
import re
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
INDEX = ROOT / "spec/file-index.md"
BASELINE = ROOT / "spec/file-baseline.json"
INDEX_ROLE = (
    "Cargo.toml", "build.rs", "README.md", "FUNCTIONS.md", "spec/*.md",
    "src/**/*.rs", "tools/*.ps1", "tools/*.cs", "tools/*.py",
    "tools/bt-worker/go.mod", "tools/bt-worker/*.go", "tools/scrape-worker/*.py",
)
OBSERVE_ROLE = (
    "Cargo.lock", "resources/*", "tools/bt-worker/go.sum", "tools/bt-worker/UPSTREAM.txt",
    "tools/scrape-worker/requirements*.txt",
)
REFERENCE = re.compile(r"`([^`]+)`")


def paths(patterns):
    return {
        path.relative_to(ROOT).as_posix()
        for pattern in patterns
        for path in ROOT.glob(pattern)
        if path.is_file()
    }


def records():
    entries = {}
    for number, line in enumerate(INDEX.read_text(encoding="utf-8").splitlines(), start=1):
        if not line.startswith("| `"):
            continue
        fields = line.strip("|").split(" | ")
        fields = [field.strip() for field in fields]
        if len(fields) != 5 or not all(fields):
            raise ValueError(f"file-index.md:{number}: expected path, F, R, A, S")
        path, _, related, _, _ = fields
        match = REFERENCE.fullmatch(path)
        if not match:
            raise ValueError(f"file-index.md:{number}: expected a repository-relative path")
        path = match.group(1)
        if path in entries:
            raise ValueError(f"duplicate FRAS entry: {path}")
        entries[path] = REFERENCE.findall(related)
    return entries


def fingerprint(path):
    payload = (ROOT / path).read_bytes()
    if Path(path).suffix.lower() != ".ico":
        payload = payload.replace(b"\r\n", b"\n")
    return hashlib.sha256(payload).hexdigest()


def current():
    entries = records()
    index = paths(INDEX_ROLE)
    observe = paths(OBSERVE_ROLE) - index
    missing = index - entries.keys()
    unexpected = entries.keys() - index
    dangling = [
        f"{path} -> {reference}"
        for path, references in entries.items()
        for reference in references
        if reference not in index | observe
    ]
    findings = [f"missing FRAS: {path}" for path in sorted(missing)]
    findings.extend(f"out-of-scope FRAS entry: {path}" for path in sorted(unexpected))
    findings.extend(f"unknown relation: {entry}" for entry in dangling)
    if findings:
        raise ValueError("\n".join(findings))
    return {
        "schema": 1,
        "index": {path: fingerprint(path) for path in sorted(index)},
        "observe": {path: fingerprint(path) for path in sorted(observe)},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("check", "baseline"), default="check", nargs="?")
    args = parser.parse_args()
    try:
        present = current()
        if args.action == "baseline":
            BASELINE.write_text(json.dumps(present, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        else:
            recorded = json.loads(BASELINE.read_text(encoding="utf-8"))
            if recorded["schema"] != present["schema"]:
                raise ValueError("unsupported baseline schema")
            for role in ("index", "observe"):
                for path in sorted(present[role].keys() | recorded[role].keys()):
                    if present[role].get(path) != recorded[role].get(path):
                        print(f"source changed [{role}]: {path}")
            if recorded != present:
                return 1
        print(f"FRAS OK: {len(present['index'])} indexed, {len(present['observe'])} observed")
        return 0
    except (OSError, ValueError, KeyError) as error:
        print(error)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
