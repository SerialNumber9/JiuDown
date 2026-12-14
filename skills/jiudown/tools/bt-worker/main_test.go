package main

import (
	"bytes"
	"context"
	"crypto/sha1"
	"crypto/sha256"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/anacrolix/torrent"
	"github.com/anacrolix/torrent/bencode"
	"github.com/anacrolix/torrent/metainfo"
)

func localConfig(cfg *torrent.ClientConfig) {
	cfg.NoDHT = true
	cfg.DisableTrackers = false
	cfg.NoDefaultPortForwarding = true
	cfg.DisableWebtorrent = true
	cfg.DisableUTP = true
	cfg.DisableIPv6 = true
	cfg.SetListenAddr("127.0.0.1:0")
}

func TestPureV2MagnetAndTorrentFile(t *testing.T) {
	testSelection(t, true)
}

func TestV1SharedPieceDoesNotLeaveUnselectedFile(t *testing.T) {
	testSelection(t, false)
}

func testSelection(t *testing.T, v2 bool) {
	const name = "sample.txt"
	const unwantedName = "unwanted.txt"
	const torrentName = "v2-test"
	payload := bytes.Repeat([]byte("Local BitTorrent v2 test. "), 240)
	unwanted := []byte("Not selected")
	payloadHash := sha256.Sum256(payload)
	unwantedHash := sha256.Sum256(unwanted)
	info := metainfo.Info{
		Name: torrentName, MetaVersion: 2, PieceLength: 16384,
		FileTree: metainfo.FileTree{Dir: map[string]metainfo.FileTree{
			name:         {File: metainfo.FileTreeFile{Length: int64(len(payload)), PiecesRoot: string(payloadHash[:])}},
			unwantedName: {File: metainfo.FileTreeFile{Length: int64(len(unwanted)), PiecesRoot: string(unwantedHash[:])}},
		}},
	}
	if !v2 {
		pieceHash := sha1.Sum(append(bytes.Clone(payload), unwanted...))
		info = metainfo.Info{
			Name: torrentName, PieceLength: 16384, Pieces: pieceHash[:],
			Files: []metainfo.FileInfo{
				{Length: int64(len(payload)), Path: []string{name}},
				{Length: int64(len(unwanted)), Path: []string{unwantedName}},
			},
		}
	}
	infoBytes, err := bencode.Marshal(&info)
	if err != nil {
		t.Fatal(err)
	}
	infoHash := sha256.Sum256(infoBytes)
	xt := fmt.Sprintf("urn:btmh:1220%x", infoHash)
	hash := fmt.Sprintf("%x", infoHash)
	if !v2 {
		v1Hash := sha1.Sum(infoBytes)
		hash = fmt.Sprintf("%x", v1Hash)
		xt = "urn:btih:" + hash
	}
	source := t.TempDir()
	if err := os.Mkdir(filepath.Join(source, torrentName), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(source, torrentName, name), payload, 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(source, torrentName, unwantedName), unwanted, 0600); err != nil {
		t.Fatal(err)
	}
	cfg := torrent.NewDefaultClientConfig()
	localConfig(cfg)
	cfg.DataDir = source
	cfg.Seed = true
	cfg.DisableTrackers = true
	seeder, err := torrent.NewClient(cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { seeder.Close() })
	port := seeder.ListenAddrs()[0].(*net.TCPAddr).Port
	tracker := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = io.WriteString(w, "d8:intervali60e5:peers6:")
		_, _ = w.Write([]byte{127, 0, 0, 1, byte(port >> 8), byte(port), 'e'})
	}))
	t.Cleanup(tracker.Close)
	meta := metainfo.MetaInfo{InfoBytes: infoBytes, Announce: tracker.URL}
	seed, err := seeder.AddTorrent(&meta)
	if err != nil {
		t.Fatal(err)
	}
	select {
	case <-seed.Complete().On():
	case <-time.After(5 * time.Second):
		t.Fatal("seed content did not verify")
	}

	var encoded bytes.Buffer
	if err := meta.Write(&encoded); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "中文种子.torrent")
	if err := os.WriteFile(path, encoded.Bytes(), 0600); err != nil {
		t.Fatal(err)
	}
	magnet := fmt.Sprintf("magnet:?xt=%s&tr=%s", xt, url.QueryEscape(tracker.URL))
	for label, req := range map[string]request{"magnet": {Magnet: magnet}, "file": {File: path}} {
		t.Run(label, func(t *testing.T) {
			req.Directory = t.TempDir()
			var output string
			ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
			defer cancel()
			probe := req
			probe.Probe = true
			var metadata update
			if err := runWithConfig(ctx, probe, func(message any) error {
				if msg := message.(update); len(msg.Files) != 0 {
					metadata = msg
				}
				return nil
			}, localConfig); err != nil {
				t.Fatal(err)
			}
			if metadata.Title != torrentName || metadata.Hash != hash || len(metadata.Files) != 2 ||
				metadata.Files[0].Size != int64(len(payload)) || metadata.Files[1].Size != int64(len(unwanted)) {
				t.Fatalf("unexpected metadata: %+v", metadata)
			}
			if entries, err := os.ReadDir(req.Directory); err != nil || len(entries) != 0 {
				t.Fatalf("probe wrote to the downloads directory: %v %v", entries, err)
			}
			req.Hash = metadata.Hash
			req.Selected = []int{metadata.Files[0].Index}
			err := runWithConfig(ctx, req, func(message any) error {
				if dest := message.(update).Output; dest != "" {
					output = dest
				}
				return nil
			}, localConfig)
			if err != nil {
				t.Fatal(err)
			}
			if filepath.Base(output) != "BT-"+hash {
				t.Fatalf("wrong output directory: %q", output)
			}
			got, err := os.ReadFile(filepath.Join(output, torrentName, name))
			if err != nil || !bytes.Equal(got, payload) {
				t.Fatalf("downloaded file differs: %v", err)
			}
			if _, err := os.Stat(filepath.Join(output, torrentName, unwantedName)); !os.IsNotExist(err) {
				t.Fatalf("unselected file was saved: %v", err)
			}
			entries, err := os.ReadDir(output)
			if err != nil {
				t.Fatal(err)
			}
			for _, entry := range entries {
				if strings.HasPrefix(entry.Name(), ".jiudown-bt-skipped-") {
					t.Fatalf("skipped data was not cleaned up: %s", entry.Name())
				}
			}
		})
	}
}
