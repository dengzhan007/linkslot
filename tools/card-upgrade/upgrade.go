package main

import (
	"encoding/json"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// Options 是一次运行的命令行选项。
type Options struct {
	Zip            string
	Card           string
	Reinstall      bool
	DryRun         bool
	Yes            bool
	NoBackup       bool
	OverwriteTheme bool
	AllowSame      bool
	AllowDowngrade bool
}

// Plan 是执行前的完整计划（也用于 --dry-run 展示）。
type Plan struct {
	CardRoot     string
	OldVersion   string
	NewVersion   string
	Reinstall    bool
	WriteCount   int
	WriteBytes   int64
	SkippedTheme bool
	Deletes      []string
	BackupPath   string
	RestoreExt   bool
	RestoreCores []string
}

// transientPaths 是任何模式都可以安全删除的临时/可再生成文件。
func transientPaths() []string {
	return []string{
		"linkSlot/Config/upgrade",
		"linkSlot/Config/work",
		"linkSlot/Config/linkSlot.lock",
		"linkSlot/Config/last-run.txt",
	}
}

func buildPlan(pkg *Package, card *Card, opts *Options) (*Plan, error) {
	if card.Version != "" {
		cmp := compareVersions(pkg.Version, card.Version)
		if cmp == 0 && !opts.AllowSame {
			return nil, fmt.Errorf("卡上已经是 v%s；想重装同版本请加 --allow-same", card.Version)
		}
		if cmp < 0 && !opts.AllowDowngrade {
			return nil, fmt.Errorf("升级包 v%s 低于卡上 v%s，不允许降级（确有需要加 --allow-downgrade）", pkg.Version, card.Version)
		}
	}
	plan := &Plan{
		CardRoot:   card.Root,
		OldVersion: card.Version,
		NewVersion: pkg.Version,
		Reinstall:  opts.Reinstall,
		WriteCount: len(pkg.Files),
		WriteBytes: pkg.Size,
	}
	plan.SkippedTheme = fileExists(filepath.Join(card.Root, "linkSlot", "Config", "theme.txt")) && !opts.OverwriteTheme

	if opts.Reinstall {
		plan.Deletes = append([]string{"System", "linkSlot/version.json", "README-ZH-CN.md"}, transientPaths()...)
		plan.RestoreExt = dirExists(filepath.Join(card.Root, "System", "linkSlot", "extensions"))
		// 只暂存"新包里没有"的核心（扩展包装的），系统核心由新包提供。
		for _, name := range listDirs(filepath.Join(card.Root, "System", "linkSlot", "cores")) {
			prefix := "System/linkSlot/cores/" + name + "/"
			if !packageHasPrefix(pkg, prefix) {
				plan.RestoreCores = append(plan.RestoreCores, name)
			}
		}
		if !opts.NoBackup {
			plan.BackupPath = filepath.Join(
				card.Root, "linkSlot", "Backups",
				fmt.Sprintf("upgrade-%s-%s", versionTag(card.Version), time.Now().Format("20060102-150405")),
			)
		}
	} else {
		plan.Deletes = transientPaths()
	}
	return plan, nil
}

func versionTag(version string) string {
	if version == "" {
		return "unknown"
	}
	return strings.TrimPrefix(version, "v")
}

func printPlan(plan *Plan, pkg *Package) {
	mode := "覆盖升级（只替换包内文件）"
	if plan.Reinstall {
		mode = "重装系统（先删 System/，用户数据保留）"
	}
	old := plan.OldVersion
	if old == "" {
		old = "未知"
	}
	fmt.Printf("\n卡目录：%s\n", plan.CardRoot)
	fmt.Printf("当前版本：%s → 目标版本：v%s\n", old, plan.NewVersion)
	fmt.Printf("模式：%s\n", mode)
	fmt.Printf("将写入：%d 个文件（约 %.1f MB）\n", plan.WriteCount, float64(plan.WriteBytes)/1024/1024)
	if plan.Reinstall {
		fmt.Println("将删除：System/、linkSlot/version.json、README-ZH-CN.md")
	} else if len(plan.Deletes) > 0 {
		fmt.Println("将清理临时文件：linkSlot/Config/{upgrade,work,linkSlot.lock,last-run.txt}")
	}
	fmt.Println("保留用户数据：Games/ Saves/ States/ Cheats/ BIOS/ Info/ Guides/ Labels/ Overlay/")
	fmt.Println("            Wallpapers/ Music/ Bootlogos/ linkSlot/Config/ linkSlot/Achievements/")
	fmt.Println("            linkSlot/mods/ linkSlot/Bezel/ linkSlot/Metadata/ linkSlot/Fronts/")
	if plan.SkippedTheme {
		fmt.Println("主题设置：保留卡上的 linkSlot/Config/theme.txt（加 --overwrite-theme 可覆盖）")
	}
	if plan.Reinstall && plan.RestoreExt {
		fmt.Println("扩展包：System/linkSlot/extensions/ 会先备份并在安装后恢复")
	}
	if len(plan.RestoreCores) > 0 && plan.Reinstall {
		fmt.Printf("扩展核心：%d 个目录会先备份并在安装后恢复\n", len(plan.RestoreCores))
	}
	if plan.BackupPath != "" {
		fmt.Printf("备份：%s\n", plan.BackupPath)
	} else if plan.Reinstall {
		fmt.Println("备份：已关闭（--no-backup）")
	}
}

// execute 执行计划。调用前已确认（或 --yes）。
func execute(plan *Plan, pkg *Package, opts *Options) error {
	card := plan.CardRoot
	load := filepath.Join(card, "System")

	var tmp string
	var savedExt string
	savedCores := map[string]string{}
	if plan.Reinstall {
		var err error
		tmp, err = os.MkdirTemp("", "linkslot-upgrade-")
		if err != nil {
			return fmt.Errorf("创建临时目录失败：%w", err)
		}
		defer os.RemoveAll(tmp)

		if plan.RestoreExt {
			savedExt = filepath.Join(tmp, "extensions")
			fmt.Println("[1/5] 暂存 System/linkSlot/extensions/ …")
			result, err := copyTreeBestEffort(filepath.Join(load, "linkSlot", "extensions"), savedExt)
			if err != nil {
				return fmt.Errorf("暂存扩展包失败：%w", err)
			}
			if result.failed > 0 {
				fmt.Printf("      扩展包有 %d 个文件无法读取，已跳过（升级后需重装扩展包）\n", result.failed)
			}
		}
		if len(plan.RestoreCores) > 0 {
			for _, name := range plan.RestoreCores {
				dst := filepath.Join(tmp, "cores", name)
				result, err := copyTreeBestEffort(filepath.Join(load, "linkSlot", "cores", name), dst)
				if err != nil {
					fmt.Fprintf(os.Stderr, "警告：扩展核心 %s 无法读取，已跳过：%v\n", name, err)
					continue
				}
				if result.failed > 0 {
					fmt.Printf("      扩展核心 %s 有 %d 个文件损坏，已跳过（升级后该核心会消失，需重装扩展包）\n", name, result.failed)
					continue
				}
				savedCores[name] = dst
			}
		}

		if plan.BackupPath != "" {
			fmt.Printf("[2/5] 备份旧 System/ → %s\n", plan.BackupPath)
			result, err := copyTreeBestEffort(load, filepath.Join(plan.BackupPath, "System"))
			if err != nil {
				return fmt.Errorf("备份失败（检查空间）：%w", err)
			}
			if result.failed > 0 {
				fmt.Printf("      备份不完整：%d 个文件无法读取（卡可能有坏块，建议运行 chkdsk）\n", result.failed)
			}
			_ = copyFile(filepath.Join(card, "linkSlot", "version.json"), filepath.Join(plan.BackupPath, "version.json"), 0o644)
		} else {
			fmt.Println("[2/5] 跳过备份（--no-backup）")
		}
	}

	fmt.Println("[3/5] 清理旧系统文件 …")
	for _, rel := range plan.Deletes {
		path := filepath.Join(card, filepath.FromSlash(rel))
		if err := os.RemoveAll(path); err != nil {
			// 卡有坏块时删不掉个别文件；继续安装，损坏的路径会在写入时暴露。
			fmt.Fprintf(os.Stderr, "警告：无法完全删除 %s：%v\n", path, err)
		}
	}

	fmt.Println("[4/5] 写入新系统文件 …")
	written, skippedTheme, err := pkg.Extract(card, ExtractOptions{OverwriteTheme: opts.OverwriteTheme})
	if err != nil {
		return err
	}
	fmt.Printf("      已写入 %d 个文件", written)
	if skippedTheme {
		fmt.Print("（保留了卡上的 theme.txt）")
	}
	fmt.Println()

	if plan.Reinstall {
		fmt.Println("[5/5] 恢复扩展包 …")
		restoredCore := 0
		skippedCore := 0
		if savedExt != "" {
			entries, err := os.ReadDir(savedExt)
			if err == nil && len(entries) > 0 {
				dst := filepath.Join(card, "System", "linkSlot", "extensions")
				if _, err := copyTreeBestEffort(savedExt, dst); err != nil {
					fmt.Fprintf(os.Stderr, "警告：恢复扩展包失败：%v\n", err)
				} else {
					fmt.Printf("      已恢复扩展包：%d 项\n", len(entries))
				}
			}
		}
		for name, src := range savedCores {
			dst := filepath.Join(card, "System", "linkSlot", "cores", name)
			if dirExists(dst) {
				skippedCore++
				continue
			}
			if _, err := copyTreeBestEffort(src, dst); err != nil {
				fmt.Fprintf(os.Stderr, "警告：恢复扩展核心 %s 失败：%v\n", name, err)
				continue
			}
			restoredCore++
		}
		if restoredCore > 0 {
			fmt.Printf("      已恢复扩展核心：%d 个\n", restoredCore)
		}
		if skippedCore > 0 {
			fmt.Printf("      新包自带的同名核心已优先：%d 个\n", skippedCore)
		}
	}

	if err := verifyCard(card, pkg); err != nil {
		return err
	}
	return nil
}

// verifyCard 升级后自检：版本号与必需文件。
func verifyCard(card string, pkg *Package) error {
	versionPath := filepath.Join(card, "linkSlot", "version.json")
	data, err := os.ReadFile(versionPath)
	if err != nil {
		return fmt.Errorf("自检失败：找不到 %s", versionPath)
	}
	var manifest struct {
		Version string `json:"version"`
	}
	if err := json.Unmarshal(data, &manifest); err != nil {
		return fmt.Errorf("自检失败：version.json 无法解析：%w", err)
	}
	if manifest.Version != pkg.Version {
		return fmt.Errorf("自检失败：卡上版本是 %s，期望 %s", manifest.Version, pkg.Version)
	}
	mustExist := append([]string{}, requiredFiles...)
	mustExist = append(mustExist, "linkSlot/version.json")
	for _, name := range []string{
		"System/linkSlot/bin/linkslot_sync",
		"System/linkSlot/bin/linksave",
		"System/linkSlot/bin/linksave_ext",
	} {
		if _, ok := pkg.Files[name]; ok {
			mustExist = append(mustExist, name)
		}
	}
	for _, rel := range mustExist {
		path := filepath.Join(card, filepath.FromSlash(rel))
		if !fileExists(path) {
			return fmt.Errorf("自检失败：缺少 %s", rel)
		}
	}
	return nil
}

func fileExists(path string) bool {
	fi, err := os.Stat(path)
	return err == nil && !fi.IsDir()
}

func dirExists(path string) bool {
	fi, err := os.Stat(path)
	return err == nil && fi.IsDir()
}

// listDirs 返回目录下的一级子目录名。
// packageHasPrefix 判断升级包里是否有某目录下的文件。
func packageHasPrefix(pkg *Package, prefix string) bool {
	for name := range pkg.Files {
		if strings.HasPrefix(name, prefix) {
			return true
		}
	}
	return false
}

func listDirs(dir string) []string {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil
	}
	var names []string
	for _, entry := range entries {
		if entry.IsDir() {
			names = append(names, entry.Name())
		}
	}
	return names
}

func copyFile(src, dst string, mode os.FileMode) error {
	in, err := os.Open(src)
	if err != nil {
		return err
	}
	defer in.Close()
	if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
		return err
	}
	out, err := os.OpenFile(dst, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, mode)
	if err != nil {
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		return err
	}
	return out.Close()
}

// copyTreeBestEffort 递归复制目录；单个文件读取/写入失败只记警告并跳过，
// 用于暂存/备份/恢复这类"尽力而为"的步骤（卡有坏块时不应因此中断升级）。
func copyTreeBestEffort(src, dst string) (copyStats, error) {
	var stats copyStats
	err := filepath.WalkDir(src, func(path string, entry fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			stats.failed++
			fmt.Fprintf(os.Stderr, "警告：无法读取 %s：%v\n", path, walkErr)
			return nil
		}
		rel, err := filepath.Rel(src, path)
		if err != nil {
			stats.failed++
			fmt.Fprintf(os.Stderr, "警告：无法处理 %s：%v\n", path, err)
			return nil
		}
		target := filepath.Join(dst, rel)
		if entry.IsDir() {
			if err := os.MkdirAll(target, 0o755); err != nil {
				return err
			}
			return nil
		}
		if !entry.Type().IsRegular() {
			return nil
		}
		if err := copyFile(path, target, 0o644); err != nil {
			stats.failed++
			fmt.Fprintf(os.Stderr, "警告：无法读取 %s：%v\n", path, err)
			return nil
		}
		stats.copied++
		return nil
	})
	return stats, err
}

type copyStats struct {
	copied int
	failed int
}
