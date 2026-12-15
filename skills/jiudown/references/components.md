# Bundled components and licenses

Optional Windows native mode expects the following local files in `bin/`. Git excludes these binaries. Static mode needs none of them.

| File | Purpose | Upstream |
|---|---|---|
| `yt-dlp.exe` | Media metadata and downloads | yt-dlp |
| `ffmpeg.exe`, `ffprobe.exe`, `av*.dll`, `sw*.dll` | Media probing, merging, transcoding | FFmpeg full Windows shared build (GPL) |
| `jiudown-scrape.exe` | Static and dynamic page resource scraping | Scrapling 0.5.1 |
| `jiudown-bt.exe` | BitTorrent metadata and file download | anacrolix/torrent 1.62.0 |

License and notice files:

- `bin/Scrapling-LICENSE.txt`
- `bin/Scrapling-DEPENDENCIES.txt`
- `bin/anacrolix-torrent-LICENSE.txt`
- `bin/anacrolix-torrent-SOURCE.txt`

FFmpeg and yt-dlp are installed as bundled binaries. Keep their respective upstream license/source notices when redistributing this skill. Only download content you are authorized to save.

## Optional rebuild from source

Sources are in `tools/`:

- `tools/scrape-worker/`: Python 3.12, requirements lockfile, PyInstaller script `tools/build_scrape.ps1`.
- `tools/bt-worker/`: Go 1.26+, module with tests.

Run tests when changing worker sources:

```bash
go test ./...             # from tools/bt-worker
python test_worker.py     # from tools/scrape-worker, with SCRAPE_WORKER optionally pointing to a built exe
```

`tools/build_scrape.ps1` writes the scrape executable and license notices into its `-Out` directory.
