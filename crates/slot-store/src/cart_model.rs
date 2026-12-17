use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 卡带外壳模型。
///
/// 旧版（经典）卡壳仍是默认：`Famicom` 表示该机种的默认外壳，`Nes` 是 FC 的
/// 美版 NES Game Pak。`Slot66` 起是 66SLOT 精绘卡壳：`Slot66` 是机种默认外壳，
/// `Slot66Nes` / `Slot66Snes` 是 FC / SFC 的对应美版型号（旧版没有 SNES 壳）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CartModel {
    #[default]
    Famicom,
    Nes,
    Slot66,
    Slot66Nes,
    Slot66Snes,
}

impl CartModel {
    pub fn parse(value: &str) -> Option<CartModel> {
        match value.trim().to_ascii_lowercase().as_str() {
            "famicom" | "fc" | "sfc" | "classic" | "default" | "" => Some(CartModel::Famicom),
            "nes" => Some(CartModel::Nes),
            "66slot" | "66-slot" | "slot66" | "66" => Some(CartModel::Slot66),
            "66slot-nes" | "66-slot-nes" | "slot66-nes" => Some(CartModel::Slot66Nes),
            // `snes` predates the 66SLOT split: the Super Nintendo moulding
            // only ships in the 66SLOT set, so an old record maps onto it.
            "66slot-snes" | "66-slot-snes" | "slot66-snes" | "snes" => Some(CartModel::Slot66Snes),
            _ => None,
        }
    }

    pub fn to_value(self) -> &'static str {
        match self {
            CartModel::Famicom => "famicom",
            CartModel::Nes => "nes",
            CartModel::Slot66 => "66slot",
            CartModel::Slot66Nes => "66slot-nes",
            CartModel::Slot66Snes => "66slot-snes",
        }
    }

    /// True for any 66SLOT moulding (the classic art sets are the default).
    pub fn is_66slot(self) -> bool {
        matches!(
            self,
            CartModel::Slot66 | CartModel::Slot66Nes | CartModel::Slot66Snes
        )
    }

    /// The front-face model tag this shell accepts.  Custom fronts are keyed
    /// on the physical model (`famicom` / `nes`) rather than the art style, so
    /// a front uploaded for a Famicom shell still fits the 66SLOT one.
    pub fn face_model(self) -> &'static str {
        match self {
            CartModel::Famicom | CartModel::Slot66 => "famicom",
            CartModel::Nes | CartModel::Slot66Nes => "nes",
            CartModel::Slot66Snes => "snes",
        }
    }

    pub fn from_meta(extra: &std::collections::HashMap<String, Value>) -> CartModel {
        extra
            .get("cart_model")
            .and_then(Value::as_str)
            .and_then(CartModel::parse)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::CartModel;

    #[test]
    fn parses_both_shell_names_and_the_default() {
        assert_eq!(CartModel::parse("famicom"), Some(CartModel::Famicom));
        assert_eq!(CartModel::parse("FC"), Some(CartModel::Famicom));
        assert_eq!(CartModel::parse("SFC"), Some(CartModel::Famicom));
        assert_eq!(CartModel::parse("classic"), Some(CartModel::Famicom));
        assert_eq!(CartModel::parse("nes"), Some(CartModel::Nes));
        assert_eq!(CartModel::parse("66slot"), Some(CartModel::Slot66));
        assert_eq!(CartModel::parse("66Slot"), Some(CartModel::Slot66));
        assert_eq!(CartModel::parse("66slot-nes"), Some(CartModel::Slot66Nes));
        assert_eq!(CartModel::parse("66slot-snes"), Some(CartModel::Slot66Snes));
        // Legacy records: the SNES shell only exists in the 66SLOT set.
        assert_eq!(CartModel::parse("SNES"), Some(CartModel::Slot66Snes));
        assert_eq!(CartModel::parse("unknown"), None);
        assert_eq!(CartModel::default(), CartModel::Famicom);
    }

    #[test]
    fn round_trips_every_model_and_tags_the_right_front_model() {
        let cases = [
            (CartModel::Famicom, "famicom", "famicom"),
            (CartModel::Nes, "nes", "nes"),
            (CartModel::Slot66, "66slot", "famicom"),
            (CartModel::Slot66Nes, "66slot-nes", "nes"),
            (CartModel::Slot66Snes, "66slot-snes", "snes"),
        ];
        for (model, value, face) in cases {
            assert_eq!(model.to_value(), value);
            assert_eq!(CartModel::parse(value), Some(model));
            assert_eq!(model.face_model(), face);
        }
        assert!(!CartModel::Famicom.is_66slot());
        assert!(!CartModel::Nes.is_66slot());
        assert!(CartModel::Slot66.is_66slot());
        assert!(CartModel::Slot66Nes.is_66slot());
        assert!(CartModel::Slot66Snes.is_66slot());
    }
}
