package main

import (
	"errors"
	"fmt"
	"os"
	"strings"
	"time"
)

var errHelp = errors.New("help")

func usage() {
	fmt.Print(`linkSlot 一键升级工具

用法：
  card-upgrade [选项] [linkslot-vX.Y.Z-h700.zip]

选项和升级包顺序任意（例如：card-upgrade linkslot-v1.2.8-h700.zip --card E:\）。
不传升级包时会提示拖入/粘贴路径；不传 --card 时会自动检测 SD 卡。
默认模式：**重装系统**（掌机端升级失败时常用）——先删除 System/、linkSlot/version.json、
README-ZH-CN.md，再安装；用户数据全部保留，默认备份旧 System/，
并自动备份/恢复扩展包核心。
想只覆盖不删除，加 --overwrite。

选项：
  --card PATH           SD 卡根目录（如 E:\）
  --overwrite           只覆盖文件，不删 System/（默认是重装）
  --reinstall           显式指定重装（默认已是重装，可不写）
  --no-backup           重装时不备份旧 System/ 到 linkSlot/Backups/
  --overwrite-theme     用包内默认 theme.txt 覆盖卡上主题设置（默认保留）
  --allow-same          允许安装相同版本
  --allow-downgrade     允许安装更低版本
  --dry-run             只打印计划，不写卡
  --yes                 跳过确认（非交互模式必须加）
  --list                列出检测到的 SD 卡
  --pause               结束前暂停（双击运行或只拖入 zip 时自动暂停）
  -h, --help            显示帮助
`)
}

type cliArgs struct {
	opts     Options
	list     bool
	pause    bool
	hasFlags bool
}

func parseArgs(args []string) (*cliArgs, error) {
	out := &cliArgs{}
	out.opts.Reinstall = true // 默认重装：绝大多数场景是掌机端升级失败
	sawReinstall := false
	sawOverwrite := false
	take := func(name string, index *int) (string, error) {
		if *index+1 >= len(args) {
			return "", fmt.Errorf("%s 需要一个值", name)
		}
		*index = *index + 1
		return args[*index], nil
	}
	for i := 0; i < len(args); i++ {
		arg := args[i]
		switch {
		case arg == "-h" || arg == "--help":
			return nil, errHelp
		case arg == "--list":
			out.list = true
		case arg == "--pause":
			out.pause = true
		case arg == "--reinstall":
			sawReinstall = true
			out.opts.Reinstall = true
		case arg == "--overwrite":
			sawOverwrite = true
			out.opts.Reinstall = false
		case arg == "--no-backup":
			out.opts.NoBackup = true
		case arg == "--overwrite-theme":
			out.opts.OverwriteTheme = true
		case arg == "--allow-same":
			out.opts.AllowSame = true
		case arg == "--allow-downgrade":
			out.opts.AllowDowngrade = true
		case arg == "--dry-run":
			out.opts.DryRun = true
		case arg == "--yes" || arg == "-y":
			out.opts.Yes = true
		case arg == "--card":
			value, err := take("--card", &i)
			if err != nil {
				return nil, err
			}
			out.opts.Card = value
		case strings.HasPrefix(arg, "--card="):
			out.opts.Card = strings.TrimPrefix(arg, "--card=")
		case strings.HasPrefix(arg, "-"):
			return nil, fmt.Errorf("未知选项：%s", arg)
		default:
			if out.opts.Zip != "" {
				return nil, fmt.Errorf("多余参数：%s", arg)
			}
			out.opts.Zip = arg
		}
		out.hasFlags = true
	}
	if sawReinstall && sawOverwrite {
		return nil, fmt.Errorf("--reinstall 和 --overwrite 只能选一个")
	}
	return out, nil
}

func main() {
	args, err := parseArgs(os.Args[1:])
	if errors.Is(err, errHelp) {
		usage()
		return
	}
	if err != nil {
		fmt.Fprintf(os.Stderr, "错误：%v\n\n", err)
		usage()
		os.Exit(2)
	}

	interactive := isTerminal(os.Stdin) && isTerminal(os.Stdout)
	// 双击（无参数）或拖入 zip（只有位置参数、没有选项）时，结束前暂停。
	shouldPause := args.pause || (interactive && (len(os.Args) == 1 || (args.opts.Zip != "" && !args.hasFlags)))

	if args.list {
		cards := findCards()
		if len(cards) == 0 {
			fmt.Println("没有检测到 linkSlot SD 卡")
		}
		for _, card := range cards {
			fmt.Printf("%s\t%s\n", card.Root, versionLabel(card.Version))
		}
		if shouldPause {
			pausePrompt()
		}
		return
	}

	if err := run(&args.opts, interactive); err != nil {
		fmt.Fprintf(os.Stderr, "\n错误：%v\n", err)
		if shouldPause {
			pausePrompt()
		}
		os.Exit(1)
	}
	if shouldPause {
		pausePrompt()
	}
}

func run(opts *Options, interactive bool) error {
	pkgPath := cleanDroppedPath(opts.Zip)
	if pkgPath == "" {
		if !interactive {
			return fmt.Errorf("缺少升级包路径（用法：card-upgrade [选项] <linkslot-vX.Y.Z-h700.zip>）")
		}
		pkgPath = cleanDroppedPath(promptLine("把 linkslot-vX.Y.Z-h700.zip 拖到这里（或输入路径）："))
		if pkgPath == "" {
			return fmt.Errorf("没有输入升级包路径")
		}
	}

	pkg, err := openPackage(pkgPath)
	if err != nil {
		return err
	}
	fmt.Printf("升级包：%s（v%s，%d 个文件，解压后约 %.1f MB）\n",
		pkgPath, pkg.Version, len(pkg.Files), float64(pkg.Size)/1024/1024)
	fmt.Println("校验包内容（sha256）…")
	if err := pkg.Validate(); err != nil {
		return fmt.Errorf("升级包校验失败：%w", err)
	}

	card, err := resolveCard(opts, interactive)
	if err != nil {
		return err
	}
	plan, err := buildPlan(pkg, card, opts)
	if err != nil {
		return err
	}
	printPlan(plan, pkg)
	if opts.DryRun {
		fmt.Println("\n--dry-run：未写入任何文件。")
		return nil
	}
	if !opts.Yes {
		if !interactive {
			return fmt.Errorf("非交互模式需要 --yes")
		}
		if !confirmYes("\n确认执行？[y/N] ") {
			return fmt.Errorf("已取消")
		}
	}

	start := time.Now()
	if err := execute(plan, pkg, opts); err != nil {
		return err
	}
	fmt.Printf("\n完成：%s → v%s（用时 %s）\n", versionLabel(plan.OldVersion), plan.NewVersion, time.Since(start).Round(time.Second))
	fmt.Println("用户数据（游戏 / 存档 / 配置 / 成就 / mods）未改动。")
	return nil
}

func resolveCard(opts *Options, interactive bool) (*Card, error) {
	if opts.Card != "" {
		return openCard(opts.Card)
	}
	cards := findCards()
	if len(cards) == 0 {
		return nil, fmt.Errorf("没有找到 linkSlot SD 卡；插好卡后重试，或用 --card 指定卡根（例如 E:\\）")
	}
	if len(cards) == 1 {
		card := cards[0]
		fmt.Printf("检测到 SD 卡：%s（当前版本 %s）\n", card.Root, versionLabel(card.Version))
		return &card, nil
	}
	fmt.Println("检测到多张卡：")
	for i, card := range cards {
		fmt.Printf("  %d) %s（%s）\n", i+1, card.Root, versionLabel(card.Version))
	}
	if !interactive {
		return nil, fmt.Errorf("检测到多张卡，请用 --card 指定")
	}
	for {
		answer := promptLine(fmt.Sprintf("选择卡 [1-%d]：", len(cards)))
		var index int
		if _, err := fmt.Sscanf(answer, "%d", &index); err == nil && index >= 1 && index <= len(cards) {
			card := cards[index-1]
			return &card, nil
		}
		fmt.Println("输入无效，请重新输入。")
	}
}

func versionLabel(version string) string {
	if version == "" {
		return "版本未知"
	}
	return "v" + version
}
