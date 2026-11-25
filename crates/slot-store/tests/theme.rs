use slot_store::{Theme, ThemePreset};

#[test]
fn a_broken_line_leaves_that_colour_alone_and_the_rest_applies() {
    let t = Theme::parse(
        "housing #102030\n\
         recess  not-a-colour\n\
         openin  #ffffff\n\
         edge\n\
         opening #010203\n",
    );
    let d = Theme::default();
    assert_eq!(t.housing, [0x10, 0x20, 0x30], "a good line was dropped");
    assert_eq!(
        t.opening,
        [0x01, 0x02, 0x03],
        "a line after a bad one was lost"
    );
    assert_eq!(t.recess, d.recess, "a malformed value was taken anyway");
    assert_eq!(t.edge, d.edge, "a line with no value was taken anyway");
}

#[test]
fn a_leading_hash_is_a_comment_and_a_value_hash_is_not() {
    let t = Theme::parse("# housing #ffffff\nhousing #102030\n");
    assert_eq!(t.housing, [0x10, 0x20, 0x30]);
}

#[test]
fn a_colour_reads_with_or_without_its_hash() {
    assert_eq!(
        Theme::parse("edge #0a0b0c").edge,
        Theme::parse("edge 0a0b0c").edge
    );
}

#[test]
fn a_line_with_more_than_a_name_and_a_value_is_ignored() {
    assert_eq!(
        Theme::parse("housing #102030 #405060").housing,
        Theme::default().housing
    );
}

#[test]
fn a_missing_file_is_the_default_theme() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(Theme::read(d.path()), Theme::default());
}

#[test]
fn preset_lines_select_a_complete_ui_palette() {
    // `web` is the old dark teal palette; it now lands on Warm rather than
    // unexpectedly lighting the device up.
    let web = Theme::parse("preset web\n");
    assert_eq!(web.preset, ThemePreset::Warm);
    assert_eq!(web.bg, [0x1c, 0x19, 0x17, 0xff]);
    assert_eq!(web.accent, [0xc9, 0xa4, 0x5c]);

    let paper = Theme::parse("theme paper\n");
    assert_eq!(paper.preset, ThemePreset::Paper);
    assert_eq!(paper.bg, [0xef, 0xe9, 0xdc, 0xff]);
    assert_eq!(paper.ink, [0x24, 0x1f, 0x1a]);
}

#[test]
fn explicit_colours_still_override_a_preset() {
    let t = Theme::parse("preset paper\naccent #112233\n");
    assert_eq!(t.preset, ThemePreset::Paper);
    assert_eq!(t.accent, [0x11, 0x22, 0x33]);
    assert_eq!(t.bg, [0xef, 0xe9, 0xdc, 0xff]);
}

#[test]
fn writing_a_preset_round_trips() {
    let d = tempfile::tempdir().unwrap();
    Theme::write_preset(d.path(), ThemePreset::Paper).unwrap();
    assert_eq!(Theme::read(d.path()).preset, ThemePreset::Paper);
}
