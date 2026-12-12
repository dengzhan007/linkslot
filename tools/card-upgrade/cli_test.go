package main

import "testing"

func TestParseArgsDefaultsToReinstall(t *testing.T) {
	args, err := parseArgs([]string{"pkg.zip"})
	if err != nil {
		t.Fatal(err)
	}
	if !args.opts.Reinstall {
		t.Fatal("default mode should be reinstall")
	}
	if args.opts.Zip != "pkg.zip" {
		t.Fatalf("zip = %q", args.opts.Zip)
	}
}

func TestParseArgsOverwriteDisablesReinstall(t *testing.T) {
	args, err := parseArgs([]string{"pkg.zip", "--overwrite", "--card", `E:\`})
	if err != nil {
		t.Fatal(err)
	}
	if args.opts.Reinstall {
		t.Fatal("--overwrite should disable reinstall")
	}
	if args.opts.Card != `E:\` {
		t.Fatalf("card = %q", args.opts.Card)
	}
}

func TestParseArgsRejectsBothModes(t *testing.T) {
	if _, err := parseArgs([]string{"pkg.zip", "--overwrite", "--reinstall"}); err == nil {
		t.Fatal("--overwrite + --reinstall should be rejected")
	}
}

func TestParseArgsFlagsBeforeZip(t *testing.T) {
	args, err := parseArgs([]string{"--card=E:\\", "--dry-run", "pkg.zip"})
	if err != nil {
		t.Fatal(err)
	}
	if !args.opts.DryRun || args.opts.Card != `E:\` || args.opts.Zip != "pkg.zip" {
		t.Fatalf("unexpected args: %+v", args.opts)
	}
}
