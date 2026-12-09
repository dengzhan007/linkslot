package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func mustPlan(t *testing.T, zipPath, cardRoot string, opts *Options) (*Plan, *Package) {
	t.Helper()
	pkg, err := openPackage(zipPath)
	if err != nil {
		t.Fatal(err)
	}
	if err := pkg.Validate(); err != nil {
		t.Fatal(err)
	}
	card, err := openCard(cardRoot)
	if err != nil {
		t.Fatal(err)
	}
	plan, err := buildPlan(pkg, card, opts)
	if err != nil {
		t.Fatal(err)
	}
	return plan, pkg
}

func assertFile(t *testing.T, root, rel, want string) {
	t.Helper()
	got := readCardFile(t, root, rel)
	if got != want {
		t.Fatalf("%s = %q, want %q", rel, got, want)
	}
}

func assertMissing(t *testing.T, root, rel string) {
	t.Helper()
	if _, err := os.Stat(filepath.Join(root, filepath.FromSlash(rel))); !os.IsNotExist(err) {
		t.Fatalf("%s should be missing (err=%v)", rel, err)
	}
}

func TestUpgradeKeepsUserDataAndTheme(t *testing.T) {
	zipPath := makePackage(t, "1.2.8")
	cardRoot := makeCard(t, "1.2.7")
	opts := &Options{}
	plan, pkg := mustPlan(t, zipPath, cardRoot, opts)
	if !plan.SkippedTheme {
		t.Fatal("plan should keep the card theme")
	}
	if err := execute(plan, pkg, opts); err != nil {
		t.Fatal(err)
	}

	// 系统文件被覆盖
	assertFile(t, cardRoot, "System/linkSlot/bin/linkslot", "slot-binary-1.2.8")
	// 覆盖升级不删除包外文件
	assertFile(t, cardRoot, "System/old-only.txt", "stale")
	// 用户数据保持
	assertFile(t, cardRoot, "Games/GBA/Test.gba", "rom")
	assertFile(t, cardRoot, "Saves/GBA/Test.sav", "sav")
	assertFile(t, cardRoot, "States/GBA/mgba/Test/resume.state", "state")
	assertFile(t, cardRoot, "linkSlot/Config/config.toml", "[webdav]\nurl=\"http://x\"\n")
	assertFile(t, cardRoot, "linkSlot/Config/wifi_saved.toml", "[[saved]]\nssid=\"home\"\n")
	assertFile(t, cardRoot, "linkSlot/Achievements/unlocks.json", "{}")
	assertFile(t, cardRoot, "linkSlot/mods/foo/manifest.json", "{}")
	assertFile(t, cardRoot, "linkSlot/Config/packs/installed.json", "{}")
	// 主题保留
	assertFile(t, cardRoot, "linkSlot/Config/theme.txt", "my-theme")
	// 版本更新
	if got := readCardFile(t, cardRoot, "linkSlot/version.json"); !strings.Contains(got, "1.2.8") {
		t.Fatalf("version.json not updated: %s", got)
	}
}

func TestUpgradeOverwriteThemeWhenAsked(t *testing.T) {
	zipPath := makePackage(t, "1.2.8")
	cardRoot := makeCard(t, "1.2.7")
	opts := &Options{OverwriteTheme: true}
	plan, pkg := mustPlan(t, zipPath, cardRoot, opts)
	if plan.SkippedTheme {
		t.Fatal("plan should overwrite the theme")
	}
	if err := execute(plan, pkg, opts); err != nil {
		t.Fatal(err)
	}
	assertFile(t, cardRoot, "linkSlot/Config/theme.txt", "default-theme")
}

func TestReinstallDeletesOnlySystemAndRestoresPacks(t *testing.T) {
	zipPath := makePackage(t, "1.2.8")
	cardRoot := makeCard(t, "1.2.7")
	opts := &Options{Reinstall: true, NoBackup: true}
	plan, pkg := mustPlan(t, zipPath, cardRoot, opts)
	if !plan.RestoreExt {
		t.Fatal("plan should restore extensions")
	}
	if err := execute(plan, pkg, opts); err != nil {
		t.Fatal(err)
	}

	// 系统目录被清掉后重建，旧文件消失
	assertMissing(t, cardRoot, "System/old-only.txt")
	assertFile(t, cardRoot, "System/linkSlot/bin/linkslot", "slot-binary-1.2.8")
	// 扩展包与扩展核心被恢复
	assertFile(t, cardRoot, "System/linkSlot/extensions/platforms/arcade/x.bin", "pack-data")
	assertFile(t, cardRoot, "System/linkSlot/cores/nestopia/nestopia_libretro.so", "pack-core")
	// 用户数据、配置、主题保持
	for _, rel := range []string{
		"Games/GBA/Test.gba",
		"Saves/GBA/Test.sav",
		"linkSlot/Config/config.toml",
		"linkSlot/Config/wifi_saved.toml",
		"linkSlot/Achievements/unlocks.json",
		"linkSlot/Config/packs/installed.json",
	} {
		if _, err := os.Stat(filepath.Join(cardRoot, filepath.FromSlash(rel))); err != nil {
			t.Fatalf("user data %s lost: %v", rel, err)
		}
	}
	assertFile(t, cardRoot, "linkSlot/Config/theme.txt", "my-theme")
}

func TestReinstallWritesBackup(t *testing.T) {
	zipPath := makePackage(t, "1.2.8")
	cardRoot := makeCard(t, "1.2.7")
	opts := &Options{Reinstall: true}
	plan, pkg := mustPlan(t, zipPath, cardRoot, opts)
	if plan.BackupPath == "" {
		t.Fatal("reinstall should plan a backup")
	}
	if err := execute(plan, pkg, opts); err != nil {
		t.Fatal(err)
	}
	rel, err := filepath.Rel(cardRoot, plan.BackupPath)
	if err != nil {
		t.Fatal(err)
	}
	assertFile(t, cardRoot, filepath.ToSlash(filepath.Join(rel, "System/linkSlot/bin/linkslot")), "old-slot")
}

func TestVersionChecks(t *testing.T) {
	zipPath := makePackage(t, "1.2.8")
	cardRoot := makeCard(t, "1.2.8")
	if _, err := buildPlanForTest(t, zipPath, cardRoot, &Options{}); err == nil {
		t.Fatal("same version should be rejected by default")
	}
	if _, err := buildPlanForTest(t, zipPath, cardRoot, &Options{AllowSame: true}); err != nil {
		t.Fatalf("allow-same should pass: %v", err)
	}

	cardRoot = makeCard(t, "1.3.0")
	if _, err := buildPlanForTest(t, zipPath, cardRoot, &Options{}); err == nil {
		t.Fatal("downgrade should be rejected by default")
	}
	if _, err := buildPlanForTest(t, zipPath, cardRoot, &Options{AllowDowngrade: true}); err != nil {
		t.Fatalf("allow-downgrade should pass: %v", err)
	}
}

func buildPlanForTest(t *testing.T, zipPath, cardRoot string, opts *Options) (*Plan, error) {
	t.Helper()
	pkg, err := openPackage(zipPath)
	if err != nil {
		return nil, err
	}
	if err := pkg.Validate(); err != nil {
		return nil, err
	}
	card, err := openCard(cardRoot)
	if err != nil {
		return nil, err
	}
	return buildPlan(pkg, card, opts)
}

func TestCopyTreeBestEffortSkipsFailures(t *testing.T) {
	src := t.TempDir()
	if err := os.WriteFile(filepath.Join(src, "a.txt"), []byte("a"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(src, "b.txt"), []byte("b"), 0o644); err != nil {
		t.Fatal(err)
	}
	dst := t.TempDir()
	// 目标位置被目录占住，复制 a.txt 会失败；b.txt 仍应复制成功。
	if err := os.MkdirAll(filepath.Join(dst, "a.txt"), 0o755); err != nil {
		t.Fatal(err)
	}
	stats, err := copyTreeBestEffort(src, dst)
	if err != nil {
		t.Fatalf("best-effort copy should not fail: %v", err)
	}
	if stats.failed != 1 || stats.copied != 1 {
		t.Fatalf("stats = %+v, want failed=1 copied=1", stats)
	}
	if got := readCardFile(t, dst, "b.txt"); got != "b" {
		t.Fatalf("b.txt = %q", got)
	}
}
