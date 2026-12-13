use slot_store::{
    read_controls, write_controls, AssignError, Binding, ControllerId, ControllerRegistry, Device,
    GameButton, PlayerSlot,
};

fn id(key: &str) -> ControllerId {
    ControllerId::external(key)
}

#[test]
fn builtin_profile_is_created_and_locked_to_p1() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = ControllerRegistry::load(dir.path());
    assert_eq!(registry.builtin().player, PlayerSlot::P1);
    assert_eq!(
        registry.next_free_slot(),
        PlayerSlot::P2,
        "auto-assignment must leave P1 to the built-in pad"
    );

    let builtin = ControllerId::builtin();
    assert_eq!(
        registry.assign(&builtin, PlayerSlot::P2),
        Err(AssignError::BuiltinFixed)
    );
    assert_eq!(registry.assign(&builtin, PlayerSlot::P1), Ok(()));
    assert!(dir
        .path()
        .join("linkSlot/Config/controllers/builtin/profile.txt")
        .is_file());
}

#[test]
fn one_external_per_slot_and_p1_is_optional() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = ControllerRegistry::load(dir.path());
    let a = id("bt:AA:00:00:00:00:01");
    let b = id("bt:AA:00:00:00:00:02");
    let c = id("bt:AA:00:00:00:00:03");
    let d = id("bt:AA:00:00:00:00:04");
    let e = id("bt:AA:00:00:00:00:05");

    assert_eq!(
        registry.ensure_external(a.clone(), "A", 1, 1).player,
        PlayerSlot::P2
    );
    assert_eq!(
        registry.ensure_external(b.clone(), "B", 2, 2).player,
        PlayerSlot::P3
    );
    assert_eq!(
        registry.ensure_external(c.clone(), "C", 3, 3).player,
        PlayerSlot::P4
    );
    assert_eq!(
        registry.ensure_external(d.clone(), "D", 4, 4).player,
        PlayerSlot::None
    );
    assert_eq!(
        registry.ensure_external(e.clone(), "E", 5, 5).player,
        PlayerSlot::None
    );

    // P3 is reserved by B, even while disconnected.
    assert_eq!(
        registry.assign(&a, PlayerSlot::P3),
        Err(AssignError::SlotTaken(PlayerSlot::P3))
    );
    // P1 lets the built-in pad and one external share, but only manually.
    let f = id("bt:AA:00:00:00:00:06");
    registry.ensure_external(f.clone(), "F", 6, 6);
    assert_eq!(registry.get(&f).unwrap().player, PlayerSlot::None);
    assert_eq!(registry.assign(&a, PlayerSlot::P1), Ok(()));
    assert_eq!(
        registry.assign(&f, PlayerSlot::P1),
        Err(AssignError::SlotTaken(PlayerSlot::P1)),
        "P1 already has the external A"
    );
    assert_eq!(registry.assign(&a, PlayerSlot::None), Ok(()));
    assert_eq!(registry.assign(&f, PlayerSlot::P1), Ok(()));

    let reloaded = ControllerRegistry::load(dir.path());
    assert_eq!(reloaded.get(&f).unwrap().player, PlayerSlot::P1);
    assert_eq!(reloaded.get(&a).unwrap().player, PlayerSlot::None);
    assert_eq!(reloaded.get(&b).unwrap().player, PlayerSlot::P3);
}

#[test]
fn each_controller_owns_its_controls_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = ControllerRegistry::load(dir.path());
    let a = id("bt:AA:00:00:00:00:01");
    let b = id("bt:AA:00:00:00:00:02");
    registry.ensure_external(a.clone(), "A", 1, 1);
    registry.ensure_external(b.clone(), "B", 2, 2);

    let mut a_controls = registry.get(&a).unwrap().controls;
    a_controls.set_game(GameButton::A, Binding::plain(Device::Y));
    registry.save_controls(&a, a_controls).unwrap();

    let reloaded = ControllerRegistry::load(dir.path());
    assert_eq!(
        reloaded.get(&a).unwrap().controls.game(GameButton::A),
        Binding::plain(Device::Y)
    );
    assert_eq!(
        reloaded.get(&b).unwrap().controls.game(GameButton::A),
        Binding::plain(Device::A),
        "changing A must not touch B"
    );
    assert_eq!(
        reloaded.builtin().controls.game(GameButton::A),
        Binding::plain(Device::A),
        "changing an external pad must not touch the built-in pad"
    );
    assert!(dir
        .path()
        .join("linkSlot/Config/controllers")
        .join(a.slug())
        .join("controls.txt")
        .is_file());
}

#[test]
fn first_load_migrates_the_global_controls_to_builtin() {
    let dir = tempfile::tempdir().unwrap();
    let mut old = read_controls(dir.path());
    old.set_game(GameButton::A, Binding::plain(Device::X));
    write_controls(dir.path(), &old).unwrap();

    let registry = ControllerRegistry::load(dir.path());
    assert_eq!(
        registry.builtin().controls.game(GameButton::A),
        Binding::plain(Device::X)
    );

    // A later external controller starts from the standard map, not the
    // migrated built-in remap.
    let mut registry = registry;
    let a = id("bt:AA:00:00:00:00:01");
    assert_eq!(
        registry
            .ensure_external(a, "A", 1, 1)
            .controls
            .game(GameButton::A),
        Binding::plain(Device::A)
    );
}

#[test]
fn player_slots_map_to_libretro_ports() {
    assert_eq!(PlayerSlot::P1.port(), Some(0));
    assert_eq!(PlayerSlot::P2.port(), Some(1));
    assert_eq!(PlayerSlot::P3.port(), Some(2));
    assert_eq!(PlayerSlot::P4.port(), Some(3));
    assert_eq!(PlayerSlot::None.port(), None);
    assert_eq!(PlayerSlot::parse("P3"), Some(PlayerSlot::P3));
    assert_eq!(PlayerSlot::parse("none"), Some(PlayerSlot::None));
}
