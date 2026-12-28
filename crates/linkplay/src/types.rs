//! Link kind (cable vs. wireless) and the per-cart arqGBA port choice.
//!
//! Moved from the frontend's `link_kind.rs` unchanged.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Cable,
    Wireless,
}

impl LinkKind {
    pub fn other(self) -> LinkKind {
        match self {
            LinkKind::Cable => LinkKind::Wireless,
            LinkKind::Wireless => LinkKind::Cable,
        }
    }
}

/// The arqGBA core option value for a link port.
pub fn arqgba_port(kind: LinkKind) -> &'static str {
    match kind {
        LinkKind::Cable => "cable",
        LinkKind::Wireless => "wireless",
    }
}

const WIRELESS: [&str; 43] = [
    "B2WE", "B3AE", "B4UE", "B4UP", "B85A", "B85P", "BDGE", "BDGP", "BG3E", "BKRJ", "BMGD", "BMGE",
    "BMGF", "BMGI", "BMGJ", "BMGP", "BMGS", "BMGU", "BPED", "BPEE", "BPEF", "BPEI", "BPEJ", "BPES",
    "BPGD", "BPGE", "BPGF", "BPGI", "BPGJ", "BPGS", "BPRD", "BPRE", "BPRF", "BPRI", "BPRJ", "BPRS",
    "BR5E", "BR6E", "BRBE", "BRKE", "BTME", "BTMJ", "BTMP",
];

pub fn link_kind(code: &str, title: &str, clean: bool) -> LinkKind {
    if pokemon(code, title) {
        let retail = clean
            && WIRELESS.contains(&code)
            && ["POKEMON FIRE", "POKEMON LEAF", "POKEMON EMER"].contains(&title);
        return if retail {
            LinkKind::Wireless
        } else {
            LinkKind::Cable
        };
    }
    if WIRELESS.contains(&code) {
        LinkKind::Wireless
    } else {
        LinkKind::Cable
    }
}

pub fn serial_option(chosen: LinkKind, auto: LinkKind, code: &str, title: &str) -> &'static str {
    if chosen == auto {
        return "auto";
    }
    match chosen {
        LinkKind::Wireless => "rfu",
        LinkKind::Cable if pokemon(code, title) => "mul_poke",
        LinkKind::Cable if code.starts_with("AWR") => "mul_aw1",
        LinkKind::Cable if code.starts_with("AW2") => "mul_aw2",
        LinkKind::Cable => "auto",
    }
}

pub fn link_carried(code: &str, title: &str) -> bool {
    WIRELESS.contains(&code)
        || pokemon(code, title)
        || code.starts_with("AWR")
        || code.starts_with("AW2")
}

/// arqGBA's netpacket link starts from gpSP's carried list. A cart is only
/// offered a link after its game has been proven to survive the game's own
/// link checks on arqGBA; an unknown cart (Mario Kart, for example) runs solo
/// instead of starting a session that waits for a reply forever.
pub fn arqgba_link_carried(code: &str, title: &str) -> bool {
    link_carried(code, title)
}

fn pokemon(code: &str, title: &str) -> bool {
    title.starts_with("POKEMON")
        || ["AXV", "AXP", "BPE", "BPR", "BPG"]
            .iter()
            .any(|p| code.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arqgba_starts_with_the_gpsp_carried_list() {
        assert!(arqgba_link_carried("BPEE", "POKEMON EMER"));
        assert!(arqgba_link_carried("AXVE", "POKEMON RUBY"));
        assert!(arqgba_link_carried("AWRE", "ADVANCEWARS"));
        assert!(!arqgba_link_carried("AMKE", "MARIO KART"));
        assert!(!arqgba_link_carried("2ATE", "APOTRIS"));
    }
}
