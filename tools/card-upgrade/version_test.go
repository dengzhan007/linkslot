package main

import "testing"

func TestCompareVersions(t *testing.T) {
	cases := []struct {
		a, b string
		want int
	}{
		{"1.2.8", "1.2.7", 1},
		{"1.2.7", "1.2.8", -1},
		{"1.2.8", "1.2.8", 0},
		{"v1.3.0", "1.2.9", 1},
		{"1.2", "1.2.0", 0},
		{"1.2.8-beta", "1.2.8", 0},
	}
	for _, c := range cases {
		if got := compareVersions(c.a, c.b); got != c.want {
			t.Fatalf("compareVersions(%q,%q)=%d want %d", c.a, c.b, got, c.want)
		}
	}
}

func TestParseVersionRejectsGarbage(t *testing.T) {
	for _, raw := range []string{"", "abc", "1", "1.x", "v", "1.2.3.4"} {
		if _, ok := parseVersion(raw); ok {
			t.Fatalf("parseVersion(%q) should fail", raw)
		}
	}
}
