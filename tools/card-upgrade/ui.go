package main

import (
	"bufio"
	"fmt"
	"os"
	"strings"
)

func isTerminal(f *os.File) bool {
	fi, err := f.Stat()
	if err != nil {
		return false
	}
	return fi.Mode()&os.ModeCharDevice != 0
}

// promptLine 打印提示并读一行。
func promptLine(prompt string) string {
	fmt.Print(prompt)
	scanner := bufio.NewScanner(os.Stdin)
	if scanner.Scan() {
		return strings.TrimSpace(scanner.Text())
	}
	return ""
}

// confirmYes 只有明确回答 y/yes/是 才返回 true。
func confirmYes(prompt string) bool {
	answer := strings.ToLower(promptLine(prompt))
	return answer == "y" || answer == "yes" || answer == "是"
}

func pausePrompt() {
	promptLine("按回车键退出…")
}

// cleanDroppedPath 处理 Windows/资源管理器拖拽带来的引号和空格。
func cleanDroppedPath(raw string) string {
	raw = strings.TrimSpace(raw)
	raw = strings.Trim(raw, "\"'")
	return raw
}
