package main

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
)

// Card 是一张已识别的 linkSlot SD 卡。
type Card struct {
	Root    string
	Version string // 卡上 linkSlot/version.json 记录的版本；空表示未知
}

// looksLikeCard 用几个特征文件判断目录是不是 linkSlot 卡根，
// 避免用户把整个 U 盘/移动硬盘误当成卡。
func looksLikeCard(root string) bool {
	candidates := []string{
		filepath.Join(root, "linkSlot", "version.json"),
		filepath.Join(root, "System", "linkSlot", "shell", "launch.sh"),
		filepath.Join(root, "System", "linkSlot", "bin"),
	}
	for _, path := range candidates {
		if _, err := os.Stat(path); err == nil {
			return true
		}
	}
	return false
}

func (c *Card) loadVersion() {
	path := filepath.Join(c.Root, "linkSlot", "version.json")
	data, err := os.ReadFile(path)
	if err != nil {
		c.Version = ""
		return
	}
	var manifest struct {
		Version string `json:"version"`
	}
	if err := json.Unmarshal(data, &manifest); err != nil {
		c.Version = ""
		return
	}
	c.Version = manifest.Version
}

// openCard 校验并打开用户指定的卡根。
func openCard(root string) (*Card, error) {
	abs, err := filepath.Abs(root)
	if err != nil {
		return nil, fmt.Errorf("卡路径无效：%w", err)
	}
	fi, err := os.Stat(abs)
	if err != nil {
		return nil, fmt.Errorf("找不到 SD 卡：%s", abs)
	}
	if !fi.IsDir() {
		return nil, fmt.Errorf("卡路径必须是目录：%s", abs)
	}
	if !looksLikeCard(abs) {
		return nil, fmt.Errorf("%s 不像是 linkSlot 卡根（没找到 linkSlot/ 或 System/）", abs)
	}
	card := &Card{Root: filepath.Clean(abs)}
	card.loadVersion()
	return card, nil
}

// findCards 扫描本机可移动盘/挂载点里像 linkSlot 卡的目录。
func findCards() []Card {
	var roots []string
	switch runtime.GOOS {
	case "windows":
		for c := 'A'; c <= 'Z'; c++ {
			roots = append(roots, fmt.Sprintf("%c:\\", c))
		}
	case "darwin":
		roots = append(roots, globPaths("/Volumes/*")...)
	default:
		roots = append(roots,
			globPaths("/media/*")...,
		)
		roots = append(roots,
			globPaths("/media/*/*")...,
		)
		roots = append(roots,
			globPaths("/run/media/*/*")...,
		)
		roots = append(roots,
			globPaths("/mnt/*")...,
		)
	}

	seen := map[string]bool{}
	var cards []Card
	for _, root := range roots {
		fi, err := os.Stat(root)
		if err != nil || !fi.IsDir() {
			continue
		}
		clean := filepath.Clean(root)
		if seen[clean] {
			continue
		}
		seen[clean] = true
		if looksLikeCard(clean) {
			card := Card{Root: clean}
			card.loadVersion()
			cards = append(cards, card)
		}
	}
	return cards
}

func globPaths(pattern string) []string {
	matches, err := filepath.Glob(pattern)
	if err != nil {
		return nil
	}
	return matches
}
