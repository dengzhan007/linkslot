package main

import (
	"strconv"
	"strings"
)

// parseVersion 把 "1.2.8" / "v1.2.8" / "1.2.8-beta" 解析成三段数字。
// 后缀（-xxx / +xxx）忽略，只看主版本号。
func parseVersion(raw string) ([3]int, bool) {
	var out [3]int
	s := strings.TrimSpace(raw)
	s = strings.TrimPrefix(s, "v")
	s = strings.TrimPrefix(s, "V")
	if s == "" {
		return out, false
	}
	if i := strings.IndexAny(s, "-+"); i >= 0 {
		s = s[:i]
	}
	parts := strings.Split(s, ".")
	if len(parts) < 2 || len(parts) > 3 {
		return out, false
	}
	for i, p := range parts {
		n, err := strconv.Atoi(p)
		if err != nil || n < 0 {
			return out, false
		}
		out[i] = n
	}
	return out, true
}

// compareVersions 返回 -1 / 0 / 1。无法解析时退回字符串比较，
// 保证两个未知格式也不会被当成"更新"。
func compareVersions(a, b string) int {
	va, oka := parseVersion(a)
	vb, okb := parseVersion(b)
	if oka && okb {
		for i := 0; i < 3; i++ {
			if va[i] < vb[i] {
				return -1
			}
			if va[i] > vb[i] {
				return 1
			}
		}
		return 0
	}
	return strings.Compare(strings.TrimSpace(a), strings.TrimSpace(b))
}
