package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/anacrolix/torrent"
	"github.com/anacrolix/torrent/metainfo"
	"github.com/anacrolix/torrent/storage"
	"golang.org/x/time/rate"
)

const maxTorrentSize = 16 * 1024 * 1024

type request struct {
	Probe      bool
	Magnet     string
	File       string
	Directory  string
	SpeedLimit int
	Hash       string
	Selected   []int
}

type torrentFile struct {
	Index int    `json:"index"`
	Path  string `json:"path"`
	Size  int64  `json:"size"`
}

type update struct {
	Title    string        `json:"title,omitempty"`
	Progress *float64      `json:"progress,omitempty"`
	Speed    string        `json:"speed,omitempty"`
	Size     string        `json:"size,omitempty"`
	Output   string        `json:"output,omitempty"`
	Error    string        `json:"error,omitempty"`
	Hash     string        `json:"hash,omitempty"`
	Files    []torrentFile `json:"files,omitempty"`
}

func main() {
	input := json.NewDecoder(os.Stdin)
	output := json.NewEncoder(os.Stdout)
	var req request
	if err := input.Decode(&req); err != nil {
		os.Exit(1)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		_, _ = io.Copy(io.Discard, os.Stdin)
		cancel()
	}()
	err := run(ctx, req, output.Encode)
	if err != nil {
		_ = output.Encode(update{Error: err.Error()})
		os.Exit(1)
	}
}

func loadSpec(req request) (*torrent.TorrentSpec, error) {
	if req.File == "" {
		uri, err := url.Parse(req.Magnet)
		if err != nil || uri.Scheme != "magnet" || len(req.Magnet) > 16384 {
			return nil, errors.New("磁力链格式无效或过长")
		}
		return torrent.TorrentSpecFromMagnetUri(req.Magnet)
	}
	file, err := os.Open(req.File)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || info.Size() > maxTorrentSize {
		return nil, errors.New("种子文件无效或超过 16 MiB")
	}
	meta, err := metainfo.Load(io.LimitReader(file, maxTorrentSize))
	if err != nil {
		return nil, err
	}
	return torrent.TorrentSpecFromMetaInfoErr(meta)
}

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

func filePath(info *metainfo.Info, file metainfo.FileInfo) string {
	parts := file.BestPath()
	if info.BestName() != metainfo.NoName {
		parts = append([]string{info.BestName()}, parts...)
	}
	return filepath.Join(parts...)
}

func manifest(info metainfo.Info) ([]torrentFile, error) {
	files := make([]torrentFile, 0)
	paths := make(map[string]bool)
	for index, file := range info.UpvertedFiles() {
		if strings.Contains(file.Attr, "p") {
			continue
		}
		parts := append([]string{info.BestName()}, file.BestPath()...)
		for _, part := range parts {
			if !filepath.IsLocal(part) || part == "." || strings.ContainsAny(part, "/\\:") || strings.TrimRight(part, " .") != part {
				return nil, errors.New("种子包含无效的文件路径")
			}
		}
		path := filePath(&info, file)
		key := strings.ToLower(path)
		if paths[key] || strings.Contains(file.Attr, "l") {
			return nil, errors.New("种子包含重复路径或符号链接")
		}
		paths[key] = true
		files = append(files, torrentFile{index, filepath.ToSlash(path), file.Length})
	}
	if len(files) == 0 {
		return nil, errors.New("种子没有可下载的文件")
	}
	return files, nil
}

func emitManifest(info metainfo.Info, hash string, emit func(any) error) error {
	files, err := manifest(info)
	if err != nil {
		return err
	}
	return emit(update{Title: info.BestName(), Hash: hash, Files: files})
}

func selectedPaths(info *metainfo.Info, selected []int) map[string]string {
	paths := make(map[string]string, len(selected))
	files, err := manifest(*info)
	if err != nil {
		return paths
	}
	indices := make(map[int]bool, len(selected))
	for _, index := range selected {
		indices[index] = true
	}
	for _, file := range files {
		if indices[file.Index] {
			path := filepath.FromSlash(file.Path)
			paths[path] = path
		}
	}
	return paths
}

func waitForInfo(ctx context.Context, task *torrent.Torrent, emit func(any) error) error {
	if err := emit(update{Speed: "正在获取种子信息…"}); err != nil {
		return err
	}
	timer := time.NewTimer(120 * time.Second)
	defer timer.Stop()
	select {
	case <-task.GotInfo():
		return nil
	case <-task.Closed():
		return errors.New("种子任务已关闭")
	case <-timer.C:
		return errors.New("暂未找到可提供种子信息的节点，请稍后重试")
	case <-ctx.Done():
		return ctx.Err()
	}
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
