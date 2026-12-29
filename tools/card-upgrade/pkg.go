package main

import (
	"archive/zip"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
)

// requiredFiles 是任何 linkSlot 版本包都必须带的文件（与 build/verify.sh 对齐）。
var requiredFiles = []string{
	"System/linkSlot/bin/linkslot",
	"System/linkSlot/shell/launch.sh",
	"System/linkSlot/shell/linkslot.sh",
}

// Package 是一个已打开的升级包。
type Package struct {
	Path    string
	Version string
	Files   map[string]string // 相对路径 -> sha256（小写 hex）
	Size    int64
}

// normalizeZipName 清洗 zip 内路径：拒绝反斜杠、绝对路径、. / .. 段。
func normalizeZipName(name string) (string, error) {
	if strings.Contains(name, "\\") {
		return "", fmt.Errorf("升级包内路径非法（反斜杠）：%s", name)
	}
	name = strings.TrimSuffix(name, "/")
	if name == "" {
		return "", nil
	}
	if strings.HasPrefix(name, "/") || strings.HasPrefix(name, "./") {
		return "", fmt.Errorf("升级包内路径非法（绝对路径）：%s", name)
	}
	for _, seg := range strings.Split(name, "/") {
		switch seg {
		case "", ".", "..":
			return "", fmt.Errorf("升级包内路径非法：%s", name)
		}
		if strings.Contains(seg, ":") {
			return "", fmt.Errorf("升级包内路径非法（盘符）：%s", name)
		}
	}
	return name, nil
}

// openPackage 读取 zip 和 linkSlot/version.json 清单。
func openPackage(path string) (*Package, error) {
	fi, err := os.Stat(path)
	if err != nil {
		return nil, fmt.Errorf("找不到升级包：%s", path)
	}
	if fi.IsDir() {
		return nil, fmt.Errorf("升级包必须是 .zip 文件：%s", path)
	}
	zr, err := zip.OpenReader(path)
	if err != nil {
		return nil, fmt.Errorf("无法打开升级包（可能不是 zip）：%w", err)
	}
	defer zr.Close()

	pkg := &Package{Path: path, Files: map[string]string{}}
	for _, f := range zr.File {
		if f.FileInfo().IsDir() {
			continue
		}
		pkg.Size += int64(f.UncompressedSize64)
	}
	for _, f := range zr.File {
		name, err := normalizeZipName(f.Name)
		if err != nil {
			return nil, err
		}
		if name != "linkSlot/version.json" {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			return nil, fmt.Errorf("读取 version.json 失败：%w", err)
		}
		data, err := io.ReadAll(io.LimitReader(rc, 8<<20))
		rc.Close()
		if err != nil {
			return nil, fmt.Errorf("读取 version.json 失败：%w", err)
		}
		var manifest struct {
			Version string            `json:"version"`
			Files   map[string]string `json:"files"`
		}
		if err := json.Unmarshal(data, &manifest); err != nil {
			return nil, fmt.Errorf("version.json 解析失败：%w", err)
		}
		if manifest.Version == "" {
			return nil, fmt.Errorf("version.json 缺少 version 字段")
		}
		pkg.Version = manifest.Version
		for rel, value := range manifest.Files {
			norm, err := normalizeZipName(rel)
			if err != nil {
				return nil, err
			}
			sum := strings.ToLower(strings.TrimPrefix(value, "sha256:"))
			if len(sum) != 64 {
				return nil, fmt.Errorf("version.json 里 %s 的哈希格式无效", rel)
			}
			if _, err := hex.DecodeString(sum); err != nil {
				return nil, fmt.Errorf("version.json 里 %s 的哈希格式无效", rel)
			}
			pkg.Files[norm] = sum
		}
	}
	if pkg.Version == "" {
		return nil, fmt.Errorf("不是 linkSlot 升级包：缺少 linkSlot/version.json")
	}
	return pkg, nil
}

// Validate 逐文件校验 sha256，并检查必需文件。
func (p *Package) Validate() error {
	zr, err := zip.OpenReader(p.Path)
	if err != nil {
		return fmt.Errorf("无法打开升级包：%w", err)
	}
	defer zr.Close()

	entries := map[string]*zip.File{}
	for _, f := range zr.File {
		if f.FileInfo().IsDir() {
			continue
		}
		name, err := normalizeZipName(f.Name)
		if err != nil {
			return err
		}
		entries[name] = f
	}
	if _, ok := entries["linkSlot/version.json"]; !ok {
		return fmt.Errorf("升级包缺少 linkSlot/version.json")
	}
	if len(p.Files) == 0 {
		return fmt.Errorf("version.json 没有文件清单，无法校验")
	}
	for rel, want := range p.Files {
		f, ok := entries[rel]
		if !ok {
			return fmt.Errorf("升级包缺少清单列出的文件：%s", rel)
		}
		rc, err := f.Open()
		if err != nil {
			return fmt.Errorf("读取 %s 失败：%w", rel, err)
		}
		h := sha256.New()
		_, err = io.Copy(h, rc)
		rc.Close()
		if err != nil {
			return fmt.Errorf("读取 %s 失败：%w", rel, err)
		}
		got := hex.EncodeToString(h.Sum(nil))
		if got != want {
			return fmt.Errorf("升级包文件校验失败：%s（期望 %s，实际 %s）", rel, want, got)
		}
	}
	for _, req := range requiredFiles {
		if _, ok := p.Files[req]; !ok {
			return fmt.Errorf("升级包缺少必需文件：%s", req)
		}
	}
	if _, ok := p.Files["System/linkSlot/bin/linkslot_sync"]; !ok {
		if _, ok := p.Files["System/linkSlot/bin/linksave"]; !ok {
			return fmt.Errorf("升级包缺少同步引擎（linkslot_sync 或 linksave）")
		}
	}
	return nil
}

// ExtractOptions 控制解压行为。
type ExtractOptions struct {
	// OverwriteTheme 为 false 时保留卡上已有的 linkSlot/Config/theme.txt。
	OverwriteTheme bool
}

// Extract 把升级包解压到卡根。只写入包内文件/目录，不删除任何东西。
func (p *Package) Extract(cardRoot string, opts ExtractOptions) (written int, skippedTheme bool, err error) {
	zr, err := zip.OpenReader(p.Path)
	if err != nil {
		return 0, false, fmt.Errorf("无法打开升级包：%w", err)
	}
	defer zr.Close()

	themePath := filepath.Join(cardRoot, "linkSlot", "Config", "theme.txt")
	themeExists := fileExists(themePath)

	for _, f := range zr.File {
		name, err := normalizeZipName(f.Name)
		if err != nil {
			return written, skippedTheme, err
		}
		if name == "" {
			continue
		}
		target := filepath.Join(cardRoot, filepath.FromSlash(name))
		if f.FileInfo().IsDir() {
			if err := os.MkdirAll(target, 0o755); err != nil {
				return written, skippedTheme, fmt.Errorf("创建目录失败：%s：%w", target, err)
			}
			continue
		}
		if name == "linkSlot/Config/theme.txt" && themeExists && !opts.OverwriteTheme {
			skippedTheme = true
			continue
		}
		if err := os.MkdirAll(filepath.Dir(target), 0o755); err != nil {
			return written, skippedTheme, fmt.Errorf("创建目录失败：%s：%w", filepath.Dir(target), err)
		}
		if err := writeZipFile(f, target); err != nil {
			return written, skippedTheme, err
		}
		written++
	}
	return written, skippedTheme, nil
}

func writeZipFile(f *zip.File, target string) error {
	rc, err := f.Open()
	if err != nil {
		return fmt.Errorf("读取 %s 失败：%w", f.Name, err)
	}
	defer rc.Close()
	out, err := os.OpenFile(target, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o644)
	if err != nil {
		return fmt.Errorf("写入 %s 失败（卡只读或空间不足？）：%w", target, err)
	}
	if _, err := io.Copy(out, rc); err != nil {
		out.Close()
		return fmt.Errorf("写入 %s 失败（空间不足？）：%w", target, err)
	}
	if err := out.Close(); err != nil {
		return fmt.Errorf("写入 %s 失败：%w", target, err)
	}
	return nil
}
