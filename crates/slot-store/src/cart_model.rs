use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CartModel {
    #[default]
    Famicom,
    Nes,
    Snes,
}

impl CartModel {
    pub fn parse(value: &str) -> Option<CartModel> {
        match value.trim().to_ascii_lowercase().as_str() {
            "famicom" | "fc" | "sfc" | "default" | "" => Some(CartModel::Famicom),
            "nes" => Some(CartModel::Nes),
            "snes" => Some(CartModel::Snes),
            _ => None,
        }
    }

    pub fn to_value(self) -> &'static str {
        match self {
            CartModel::Famicom => "famicom",
            CartModel::Nes => "nes",
            CartModel::Snes => "snes",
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
        assert_eq!(CartModel::parse("nes"), Some(CartModel::Nes));
        assert_eq!(CartModel::parse("SNES"), Some(CartModel::Snes));
        assert_eq!(CartModel::parse("SFC"), Some(CartModel::Famicom));
        assert_eq!(CartModel::parse("unknown"), None);
        assert_eq!(CartModel::default(), CartModel::Famicom);
    }
}
