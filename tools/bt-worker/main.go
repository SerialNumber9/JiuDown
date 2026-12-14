package main

import (
	"context"
	"encoding/json"
	"io"
	"os"
)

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
