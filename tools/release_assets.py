"""Build plugin archives from tracked inputs and verify a complete release directory."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
SKILL = "skills/jiudown/"
VERSION = json.loads((ROOT / "package.json").read_text("utf8"))["version"]
TAG = "v" + VERSION
ZIP = f"JiuDown-{TAG}-plugins.zip"
TGZ = f"dsh-plugin-jiudown-{VERSION}.tgz"
MANIFEST = SKILL + "scripts/runtime.json"


def check(condition, message):
    if not condition:
        raise ValueError(message)


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def package(out):
    tracked = set(subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode().split("\0"))
    files = set("LICENSE README.md README.zh-CN.md SKILL.md package.json cordis.patch.yml dsh/index.mjs "
                ".agents/plugins/marketplace.json .claude-plugin/marketplace.json "
                "skills/.codex-plugin/plugin.json skills/.claude-plugin/plugin.json".split())
    files.update(SKILL + name for name in (
        "SKILL.md README.md LICENSES.md tools/codex-shortcut.md tools/resolve-agent.ps1 "
        "tools/install-skill.ps1 tools/install-skill-fast.ps1 tools/install-skill.sh "
        "tools/scrape-worker/article.py tools/scrape-worker/preview.py "
        "tools/scrape-worker/resource_types.py tools/scrape-worker/static_cli.py").split())
    files.update(name for name in tracked if name.startswith((
        SKILL + "references/", SKILL + "scripts/", "extensions/jiudown-cookie-bridge/")))
    check(files <= tracked, f"Missing tracked inputs: {files - tracked}")
    with zipfile.ZipFile(out / ZIP, "w", zipfile.ZIP_DEFLATED) as archive:
        for name in sorted(files):
            archive.write(ROOT / name, name)
    npm = shutil.which("npm.cmd") or shutil.which("npm")
    subprocess.run([npm, "pack", "--ignore-scripts", "--silent", "--pack-destination", str(out)],
                   cwd=ROOT, check=True)


def verify(out):
    raw = (ROOT / MANIFEST).read_bytes()
    config = json.loads(raw)
    check(config["tag"] == TAG, "runtime version mismatch")
    for name in (ZIP, TGZ):
        check((out / name).stat().st_size < 2_000_000, f"Oversized plugin: {name}")
    with zipfile.ZipFile(out / ZIP) as z:
        check(z.read(MANIFEST) == raw, "ZIP runtime differs")
        for path in (".agents/plugins/marketplace.json", ".claude-plugin/marketplace.json",
                     "skills/.codex-plugin/plugin.json", "skills/.claude-plugin/plugin.json",
                     "extensions/jiudown-cookie-bridge/manifest.json"):
            meta = json.loads(z.read(path))
            if path.startswith("skills/"):
                check(meta["version"] == VERSION, path)
    with tarfile.open(out / TGZ) as t:
        check(t.extractfile("package/" + MANIFEST).read() == raw, "DSH runtime differs")
    names = {ZIP, TGZ, f"JiuDown-{TAG}-linux-x86_64.tar.gz",
             *(f"JiuDown-{TAG}-windows-x64-{kind}.exe" for kind in ("Portable", "Setup"))}
    groups = set()
    for asset in config["assets"]:
        if asset["group"] == "media":
            continue
        name = asset["url"].split("/")[-1]
        groups.add(asset["group"])
        names.add(name)
        check(f"/releases/download/{TAG}/" in asset["url"], name + " stale URL")
        path = out / name
        check(path.stat().st_size == asset["size"] and sha(path) == asset["sha256"], name)
        with zipfile.ZipFile(path) as z:
            check({f: hashlib.sha256(z.read(f)).hexdigest() for f in z.namelist()} == asset["files"], name)
    check(groups == {"core", "project", "scrape", "bt"}, "Missing runtime")
    # Keep the original project URL working for existing v0.1.3 installations.
    legacy = "jiudown-project-windows-x64.zip"
    if TAG == "v0.1.3" and legacy not in names and (out / legacy).exists():
        check(sha(out / legacy) == "e75dea3e4fc12539d5b8fb3f46783e3d8f151ee929cd31bf0d8b3a818ef8e7a5",
              "Incompatible legacy project archive")
        names.add(legacy)
    actual = {p.name for p in out.iterdir()} - {"SHA256SUMS.txt"}
    check(actual == names, f"Unexpected or missing assets: {actual ^ names}")
    sums = "".join(f"{sha(out / name)}  {name}\n" for name in sorted(names))
    (out / "SHA256SUMS.txt").write_bytes(sums.encode("ascii"))
    print(f"Verified {len(names)} assets for {TAG}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["package", "verify"])
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    (package if args.action == "package" else verify)(args.out.resolve())
