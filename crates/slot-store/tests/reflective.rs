use slot_store::{read_slot_state, write_slot_state, Shader, SlotState};

#[test]
fn old_reflective_shader_setting_is_readable_but_no_longer_selectable() {
    assert_eq!(Shader::Reflective.name(), "reflective");
    assert_eq!(Shader::parse("reflective"), Some(Shader::Reflective));
    assert!(!Shader::GBA.contains(&Shader::Reflective));
    assert!(!Shader::GB.contains(&Shader::Reflective));
    for choices in [&Shader::GBA[..], &Shader::GB[..]] {
        let last = *choices.last().unwrap();
        assert_eq!(
            last,
            Shader::FourPass,
            "FourPass is now the last listed effect"
        );
        assert_eq!(last.step(choices, true), choices[0]);
        assert_eq!(choices[0].step(choices, false), last);
    }
}

#[test]
fn a_saved_reflective_selection_falls_back_to_the_platform_default() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("linkSlot/Config")).unwrap();
    let mut state = SlotState::default();
    state.shader_gba = Shader::Reflective;
    state.shader_gb = Shader::Reflective;
    write_slot_state(dir.path(), &state).unwrap();
    let back = read_slot_state(dir.path());
    assert_eq!(back.shader_gba, Shader::Grid);
    assert_eq!(back.shader_gb, Shader::Simpletex);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("linkSlot/Config/slot.state"))
            .unwrap()
            .matches("reflective")
            .count(),
        2,
        "fixture really wrote the retired key"
    );
}
