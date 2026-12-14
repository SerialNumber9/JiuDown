package main

import (
	"context"
	"errors"
	"io"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/anacrolix/torrent"
	"github.com/anacrolix/torrent/metainfo"
)

const maxTorrentSize = 16 * 1024 * 1024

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
