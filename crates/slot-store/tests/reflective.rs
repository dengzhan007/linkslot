use slot_store::{read_slot_state, write_slot_state, Shader, SlotState};

#[test]
fn reflective_shader_round_trips_for_gba_and_game_boy() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("linkSlot/Config")).unwrap();
    let mut state = SlotState::default();
    state.shader_gba = Shader::Reflective;
    state.shader_gb = Shader::Reflective;
    write_slot_state(dir.path(), &state).unwrap();
    let back = read_slot_state(dir.path());
    assert_eq!(back.shader_gba, Shader::Reflective);
    assert_eq!(back.shader_gb, Shader::Reflective);
    assert_eq!(back, state);
}

#[test]
fn reflective_shader_has_a_stable_key_and_wraps_both_ways() {
    assert_eq!(Shader::Reflective.name(), "reflective");
    assert_eq!(Shader::parse("reflective"), Some(Shader::Reflective));
    for choices in [&Shader::GBA[..], &Shader::GB[..]] {
        let last = *choices.last().unwrap();
        assert_eq!(last, Shader::Reflective);
        assert_eq!(Shader::Reflective.step(choices, true), choices[0]);
        assert_eq!(
            Shader::Reflective.step(choices, false),
            choices[choices.len() - 2]
        );
        assert_eq!(choices[0].step(choices, false), Shader::Reflective);
    }
}

#[test]
fn a_saved_reflective_selection_is_not_discarded_as_unknown() {
    assert!(Shader::GBA.contains(&Shader::parse("reflective").unwrap()));
    assert!(Shader::GB.contains(&Shader::parse("reflective").unwrap()));
}
