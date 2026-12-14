package main

import (
	"context"
	"crypto/sha256"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/anacrolix/torrent"
	"github.com/anacrolix/torrent/metainfo"
	"github.com/anacrolix/torrent/storage"
	"golang.org/x/time/rate"
)

func run(ctx context.Context, req request, emit func(any) error) error {
	return runWithConfig(ctx, req, emit, func(*torrent.ClientConfig) {})
}

func runWithConfig(ctx context.Context, req request, emit func(any) error, configure func(*torrent.ClientConfig)) error {
	spec, err := loadSpec(req)
	if err != nil {
		return fmt.Errorf("无法读取种子：%w", err)
	}
	hash := spec.InfoHash.HexString()
	if spec.InfoHash.IsZero() && spec.InfoHashV2.Ok {
		hash = fmt.Sprintf("%x", spec.InfoHashV2.Value[:])
	}
	if req.Probe && req.File != "" {
		meta := metainfo.MetaInfo{InfoBytes: spec.InfoBytes}
		info, err := meta.UnmarshalInfo()
		if err != nil {
			return err
		}
		return emitManifest(info, hash, emit)
	}
	if !req.Probe && (req.Hash != hash || len(req.Selected) == 0) {
		return errors.New("种子已更改或没有勾选文件，请重新获取清单")
	}

	destination := filepath.Join(req.Directory, "BT-"+hash)
	if req.Probe {
		destination, err = os.MkdirTemp("", "jiudown-bt-probe-")
	} else {
		err = os.MkdirAll(destination, 0755)
	}
	if err != nil {
		return err
	}
	if req.Probe {
		defer os.RemoveAll(destination)
	}

	config := torrent.NewDefaultClientConfig()
	config.DataDir = destination
	config.NoDefaultPortForwarding = true
	config.NoUpload = true
	config.ListenPort = 0
	config.DisableWebtorrent = true
	spec.DisallowDataDownload = req.Probe
	if !req.Probe {
		scratch, err := os.MkdirTemp(destination, ".jiudown-bt-skipped-")
		if err != nil {
			return err
		}
		defer os.RemoveAll(scratch)
		var paths map[string]string
		config.DefaultStorage = storage.NewFileOpts(storage.NewFileClientOpts{
			ClientBaseDir: destination,
			DisableMmap:   true,
			FilePathMaker: func(opts storage.FilePathMakerOpts) string {
				if paths == nil {
					paths = selectedPaths(opts.Info, req.Selected)
				}
				key := filePath(opts.Info, *opts.File)
				if selected, ok := paths[key]; ok {
					return selected
				}
				id := sha256.Sum256([]byte(fmt.Sprintf("%d:%s", opts.File.TorrentOffset, key)))
				return filepath.Join(filepath.Base(scratch), fmt.Sprintf("%x", id))
			},
		})
	}
	if req.SpeedLimit > 0 {
		config.DownloadRateLimiter = rate.NewLimiter(rate.Limit(req.SpeedLimit*1024), 64*1024)
	}
	configure(config)
	client, err := torrent.NewClient(config)
	if err != nil {
		return err
	}
	defer client.Close()
	task, _, err := client.AddTorrentSpec(spec)
	if err != nil {
		return err
	}
	defer task.Drop()
	if err := waitForInfo(ctx, task, emit); err != nil {
		return err
	}
	if req.Probe {
		return emitManifest(*task.Info(), hash, emit)
	}
	files := task.Files()
	available, err := manifest(*task.Info())
	if err != nil {
		return err
	}
	allowed := make(map[int]bool, len(available))
	for _, file := range available {
		allowed[file.Index] = true
	}
	selected := make([]*torrent.File, 0, len(req.Selected))
	for _, index := range req.Selected {
		if index < 0 || index >= len(files) || !allowed[index] {
			return errors.New("文件清单已经变化，请重新获取")
		}
		delete(allowed, index)
		selected = append(selected, files[index])
	}
	for _, file := range selected {
		file.Download()
	}
	return report(ctx, task, selected, destination, emit)
}

func report(ctx context.Context, task *torrent.Torrent, selected []*torrent.File, destination string, emit func(any) error) error {
	if err := emit(update{Title: task.Name()}); err != nil {
		return err
	}
	ticker := time.NewTicker(500 * time.Millisecond)
	defer ticker.Stop()
	stats := task.Stats()
	lastReceived := stats.BytesReadUsefulData.Int64()
	lastCheck, lastProgress := time.Now(), time.Now()
	var total int64
	for _, file := range selected {
		total += file.Length()
	}
	for {
		var completed int64
		for _, file := range selected {
			completed += file.BytesCompleted()
		}
		stats := task.Stats()
		received := stats.BytesReadUsefulData.Int64()
		now := time.Now()
		bps := float64(received-lastReceived) / now.Sub(lastCheck).Seconds()
		if received > lastReceived {
			lastProgress = now
		}
		lastReceived, lastCheck = received, now
		fraction := 0.0
		if total > 0 {
			fraction = min(1.0, max(0.0, float64(completed)/float64(total)))
		}
		if err := emit(update{
			Progress: &fraction,
			Speed:    fmt.Sprintf("%.1f KiB/s", max(0.0, bps/1024)),
			Size:     fmt.Sprintf("%.2f / %.2f MiB", float64(completed)/1048576, float64(total)/1048576),
		}); err != nil {
			return err
		}
		if now.Sub(lastProgress) >= 300*time.Second {
			return errors.New("种子长时间没有收到数据，已保留已下载内容，可稍后重试")
		}
		if completed >= total && verified(selected) {
			return emit(update{Output: destination})
		}
		select {
		case <-task.Closed():
			return errors.New("种子任务已关闭")
		case <-ctx.Done():
			return ctx.Err()
		case <-ticker.C:
		}
	}
}

func verified(files []*torrent.File) bool {
	for _, file := range files {
		for piece := file.BeginPieceIndex(); piece < file.EndPieceIndex() && file.Length() != 0; piece++ {
			state := file.Torrent().PieceState(piece)
			if !state.Ok || !state.Complete || state.Marking || state.Checking {
				return false
			}
		}
	}
	return true
}
