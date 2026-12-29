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
	"testing"
)

func sha256Hex(content string) string {
	sum := sha256.Sum256([]byte(content))
	return hex.EncodeToString(sum[:])
}

// makePackage 生成一个最小的 linkSlot 升级包（含清单与必需文件）。
func makePackage(t *testing.T, version string) string {
	t.Helper()
	dir := t.TempDir()
	zipPath := filepath.Join(dir, fmt.Sprintf("linkslot-v%s-h700.zip", version))
	file, err := os.Create(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	zw := zip.NewWriter(file)

	files := map[string]string{
		"System/linkSlot/bin/linkslot":              "slot-binary-" + version,
		"System/linkSlot/bin/linkslot_sync":         "sync-binary-" + version,
		"System/linkSlot/bin/linksave_ext":          "ext-binary-" + version,
		"System/linkSlot/shell/launch.sh":           "#!/bin/sh\n",
		"System/linkSlot/shell/linkslot.sh":         "#!/bin/sh\n",
		"System/linkSlot/assets/bezels/640x480.png": "png",
		"README-ZH-CN.md":                           "docs-" + version,
		"linkSlot/Config/README.txt":                "readme",
		"linkSlot/Config/theme.txt":                 "default-theme",
	}
	files["linkSlot/version.json"] = ""

	manifest := map[string]string{}
	for name, content := range files {
		if name == "linkSlot/version.json" {
			continue
		}
		manifest[name] = "sha256:" + sha256Hex(content)
	}
	manifestJSON, err := json.Marshal(map[string]any{
		"version": version,
		"files":   manifest,
	})
	if err != nil {
		t.Fatal(err)
	}
	files["linkSlot/version.json"] = string(manifestJSON)

	for name, content := range files {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write([]byte(content)); err != nil {
			t.Fatal(err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	return zipPath
}

func writeCardFile(t *testing.T, root, rel, content string) {
	t.Helper()
	path := filepath.Join(root, filepath.FromSlash(rel))
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
}

func readCardFile(t *testing.T, root, rel string) string {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(rel)))
	if err != nil {
		t.Fatalf("read %s: %v", rel, err)
	}
	return string(data)
}

func makeCard(t *testing.T, version string) string {
	t.Helper()
	root := t.TempDir()
	writeCardFile(t, root, "linkSlot/version.json", fmt.Sprintf(`{"version":%q}`, version))
	writeCardFile(t, root, "System/linkSlot/bin/linkslot", "old-slot")
	writeCardFile(t, root, "System/linkSlot/bin/linkslot_sync", "old-sync")
	writeCardFile(t, root, "System/linkSlot/bin/linksave_ext", "old-ext")
	writeCardFile(t, root, "System/linkSlot/shell/launch.sh", "old")
	writeCardFile(t, root, "System/linkSlot/shell/linkslot.sh", "old")
	writeCardFile(t, root, "System/old-only.txt", "stale")
	writeCardFile(t, root, "System/linkSlot/extensions/platforms/arcade/x.bin", "pack-data")
	writeCardFile(t, root, "System/linkSlot/cores/nestopia/nestopia_libretro.so", "pack-core")
	writeCardFile(t, root, "Games/GBA/Test.gba", "rom")
	writeCardFile(t, root, "Saves/GBA/Test.sav", "sav")
	writeCardFile(t, root, "States/GBA/mgba/Test/resume.state", "state")
	writeCardFile(t, root, "linkSlot/Config/config.toml", "[webdav]\nurl=\"http://x\"\n")
	writeCardFile(t, root, "linkSlot/Config/wifi_saved.toml", "[[saved]]\nssid=\"home\"\n")
	writeCardFile(t, root, "linkSlot/Config/theme.txt", "my-theme")
	writeCardFile(t, root, "linkSlot/Achievements/unlocks.json", "{}")
	writeCardFile(t, root, "linkSlot/mods/foo/manifest.json", "{}")
	writeCardFile(t, root, "linkSlot/Config/packs/installed.json", "{}")
	return root
}

func TestOpenAndValidatePackage(t *testing.T) {
	zipPath := makePackage(t, "1.2.8")
	pkg, err := openPackage(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	if pkg.Version != "1.2.8" {
		t.Fatalf("version=%s", pkg.Version)
	}
	if err := pkg.Validate(); err != nil {
		t.Fatalf("validate: %v", err)
	}
}

func TestValidateRejectsTamperedFile(t *testing.T) {
	zipPath := makePackage(t, "1.2.8")
	// 重写 zip，把 linkslot 的内容改掉但不改清单哈希。
	rewriteZip(t, zipPath, func(name string, content []byte) []byte {
		if name == "System/linkSlot/bin/linkslot" {
			return []byte("tampered")
		}
		return content
	})
	pkg, err := openPackage(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	if err := pkg.Validate(); err == nil {
		t.Fatal("tampered package should fail validation")
	}
}

func TestZipSlipIsRejected(t *testing.T) {
	dir := t.TempDir()
	zipPath := filepath.Join(dir, "evil.zip")
	file, _ := os.Create(zipPath)
	zw := zip.NewWriter(file)
	w, _ := zw.Create("../evil.txt")
	w.Write([]byte("x"))
	zw.Close()
	file.Close()
	if _, err := openPackage(zipPath); err == nil {
		t.Fatal("zip slip should be rejected")
	}
}

// rewriteZip 重建 zip，允许测试修改文件内容。
func rewriteZip(t *testing.T, zipPath string, mutate func(name string, content []byte) []byte) {
	t.Helper()
	zr, err := zip.OpenReader(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	type entry struct {
		name    string
		content []byte
	}
	var entries []entry
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatal(err)
		}
		data, err := io.ReadAll(rc)
		if err != nil {
			t.Fatal(err)
		}
		rc.Close()
		entries = append(entries, entry{f.Name, mutate(f.Name, data)})
	}
	zr.Close()
	file, err := os.Create(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	zw := zip.NewWriter(file)
	for _, e := range entries {
		w, err := zw.Create(e.name)
		if err != nil {
			t.Fatal(err)
		}
		w.Write(e.content)
	}
	zw.Close()
	file.Close()
}
