"""Package locally built Windows workers and pin their complete contents."""
import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

ROOT = Path(__file__).resolve().parents[1]
SKILL = ROOT / "skills/jiudown"
UPSTREAM = [
    ("yt", "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp.exe",
     "4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6"),
    ("ffmpeg", "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip",
     "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd"),
]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("tag")
    parser.add_argument("repo", help="GitHub owner/repository")
    parser.add_argument("inputs", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    base = f"https://github.com/{args.repo}/releases/download/{args.tag}"
    manifest = {"tag": args.tag, "assets": []}
    groups = {
        "core": [SKILL / "target/release/jiudown-skill.exe", ROOT / "LICENSE"],
        "project": [ROOT / "target/release/jiudown-cli.exe"],
        "bt": [args.inputs / "bt" / name for name in
               ("jiudown-bt.exe", "anacrolix-torrent-LICENSE.txt", "anacrolix-torrent-SOURCE.txt")],
        "scrape": [args.inputs / "scrape" / name for name in
                   ("jiudown-scrape.exe", "Scrapling-LICENSE.txt", "Scrapling-DEPENDENCIES.txt")],
    }
    for group, files in groups.items():
        path = args.output / f"jiudown-{group}-windows-x64.zip"
        with ZipFile(path, "w", ZIP_DEFLATED, compresslevel=1) as archive:
            for file in files:
                archive.write(file, file.name)
        manifest["assets"].append(dict(id=group, group=group, url=f"{base}/{path.name}",
                                       size=path.stat().st_size, sha256=digest(path.read_bytes()),
                                       files={f.name: digest(f.read_bytes()) for f in files}))
    for name, url, sha in UPSTREAM:
        path = args.inputs / url.split("/")[-1]
        if digest(path.read_bytes()) != sha:
            raise ValueError(f"Invalid upstream package {path}")
        files = {"yt-dlp.exe": sha}
        if name == "ffmpeg":
            with ZipFile(path) as archive:
                files = {Path(f).name: digest(archive.read(f)) for f in archive.namelist()
                         if f.endswith(("/bin/ffmpeg.exe", "/bin/ffprobe.exe"))}
                if len(files) != 2:
                    raise ValueError("Missing FFmpeg tools")
        manifest["assets"].append(dict(id=name, group="media", url=url, size=path.stat().st_size,
                                       sha256=sha, files=files))
    (SKILL / "scripts/runtime.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="ascii")


if __name__ == "__main__":
    main()
