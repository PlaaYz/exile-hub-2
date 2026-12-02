//! Clipboard item text (Ctrl+C in game): header only. Mod parsing belongs to eh2-price-check.
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
    Unique,
    Currency,
    Gem,
    Other(String),
}

impl Rarity {
    fn from_label(label: &str) -> Self {
        // UNVERIFIED: pt-BR labels are guesses. Confirm by copying items with the client in Portuguese.
        match label {
            "Normal" => Self::Normal,
            "Magic" | "Mágico" => Self::Magic,
            "Rare" | "Raro" => Self::Rare,
            "Unique" | "Único" => Self::Unique,
            "Currency" | "Moeda" => Self::Currency,
            "Gem" | "Gema" => Self::Gem,
            other => Self::Other(other.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemText {
    pub item_class: Option<String>,
    pub rarity: Rarity,
    /// Rares and uniques only; normal and magic items have just the base line.
    pub name: Option<String>,
    pub base: String,
    /// Every section after the header, split on `--------`, as lines.
    pub sections: Vec<Vec<String>>,
}

/// None when the text is not an item (no `Rarity:`/`Raridade:` line in the first section).
pub fn parse_item_text(text: &str) -> Option<ItemText> {
    let text = text.replace("\r\n", "\n");
    let mut sections = text.split("--------").map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>());
    let header = sections.next()?;
    let mut item_class = None;
    let mut rarity = None;
    let mut names = Vec::new();
    for line in header {
        if let Some(v) = line.strip_prefix("Item Class: ").or_else(|| line.strip_prefix("Classe do Item: ")) {
            item_class = Some(v.to_owned());
        } else if let Some(v) = line.strip_prefix("Rarity: ").or_else(|| line.strip_prefix("Raridade: ")) {
            rarity = Some(Rarity::from_label(v));
        } else {
            names.push(line.to_owned());
        }
    }
    let base = names.pop()?;
    Some(ItemText {
        item_class,
        rarity: rarity?,
        name: names.pop(),
        base,
        sections: sections.filter(|s| !s.is_empty()).map(|s| s.into_iter().map(str::to_owned).collect()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rare_item() {
        let t = "Item Class: Rings\r\nRarity: Rare\r\nDoom Loop\r\nRuby Ring\r\n--------\r\nRequires: Level 40\r\n--------\r\n+25% to Fire Resistance (implicit)\r\n--------\r\n+70 to maximum Life\r\n";
        let i = parse_item_text(t).unwrap();
        assert_eq!(i.item_class.as_deref(), Some("Rings"));
        assert_eq!(i.rarity, Rarity::Rare);
        assert_eq!(i.name.as_deref(), Some("Doom Loop"));
        assert_eq!(i.base, "Ruby Ring");
        assert_eq!(i.sections.len(), 3);
        assert_eq!(i.sections[2], ["+70 to maximum Life"]);
    }

    #[test]
    fn magic_item_and_ptbr_header() {
        let i = parse_item_text("Classe do Item: Anéis\nRaridade: Mágico\nAnel de Rubi do Urso\n--------\nNível: 10").unwrap();
        assert_eq!(i.rarity, Rarity::Magic);
        assert_eq!(i.name, None);
        assert_eq!(i.base, "Anel de Rubi do Urso");
    }

    #[test]
    fn not_an_item() {
        assert_eq!(parse_item_text("hello"), None);
        assert_eq!(parse_item_text(""), None);
        assert_eq!(parse_item_text("Rarity: Rare\n--------\nx"), None); // no name line
    }
}
