//! Real PoB (PoE 2) export codes, downloaded from https://pobb.in/pob/<id> (links posted in
//! issues of github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2):
//! - ranger_pathfinder.txt: https://pobb.in/1NIoh2Be6w2p
//! - druid_shaman.txt:      https://pobb.in/2k0EPn6QOhTx
use eh2_builds::{Build, BuildError, decode_code, raw_code_url};
use eh2_core::{Rarity, parse_item_text};

fn load(name: &str) -> Build {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let code = std::fs::read_to_string(path).unwrap();
    Build::from_xml(&decode_code(&code).unwrap()).unwrap()
}

fn check_items(b: &Build) {
    assert!(!b.items.is_empty());
    for item in &b.items {
        let parsed = parse_item_text(&item.text).unwrap_or_else(|| panic!("{}: {}", item.slot, item.text));
        assert!(!matches!(parsed.rarity, Rarity::Other(_)), "{}", item.text);
    }
}

#[test]
fn ranger_pathfinder() {
    let b = load("ranger_pathfinder.txt");
    assert_eq!(b.class, "Ranger");
    assert_eq!(b.ascendancy.as_deref(), Some("Pathfinder"));
    assert_eq!(b.level, 94);
    assert_eq!(b.game_version.as_deref(), Some("0_1"));
    assert_eq!(b.tree_version.as_deref(), Some("0_5"));
    assert!(b.main_skill.is_some());
    assert!(b.tree_nodes.len() > 50);
    assert!(b.skill_groups.iter().any(|g| g.gems.iter().any(|g| g.support)));
    check_items(&b);
}

#[test]
fn druid_shaman() {
    let b = load("druid_shaman.txt");
    assert_eq!(b.class, "Druid");
    assert_eq!(b.ascendancy.as_deref(), Some("Shaman"));
    assert_eq!(b.level, 90);
    assert_eq!(b.tree_version.as_deref(), Some("0_5"));
    // mainSocketGroup="3": Apocalypse + supports.
    assert_eq!(b.main_skill.as_deref(), Some("Apocalypse"));
    let volcano = &b.skill_groups[0].gems[0];
    assert_eq!((volcano.name.as_str(), volcano.level, volcano.quality, volcano.support), ("Volcano", 20, 20, false));
    // gemId SupportGemPersistenceTwo, skillId without the Support prefix.
    let prolonged = b.skill_groups[2].gems.iter().find(|g| g.name == "Prolonged Duration II").unwrap();
    assert!(prolonged.support);
    assert_eq!(b.tree_nodes.first(), Some(&6006));
    assert_eq!(b.notes, "");

    let weapon = b.items.iter().find(|i| i.slot == "Weapon 1").unwrap();
    let w = parse_item_text(&weapon.text).unwrap();
    assert_eq!((w.rarity, w.name.as_deref(), w.base.as_str()), (Rarity::Rare, Some("Beast Cry"), "Sanctified Staff"));
    assert!(b.items.iter().any(|i| i.slot == "Jewel 26196"));
    assert!(!b.items.iter().any(|i| i.slot == "Weapon 2"), "itemId 0 = empty slot");
    check_items(&b);
    assert!(serde_json::to_string(&b).unwrap().contains("\"class\":\"Druid\""));
}

#[test]
fn notes_and_no_ascendancy() {
    let xml = r#"<PathOfBuilding2><Build className="Monk" ascendClassName="None" level="12" mainSocketGroup="9"/>
        <Notes>  ^7Leveling notes  </Notes></PathOfBuilding2>"#;
    let b = Build::from_xml(xml).unwrap();
    assert_eq!((b.ascendancy, b.main_skill, b.notes.as_str()), (None, None, "^7Leveling notes"));
}

#[test]
fn errors() {
    assert_eq!(decode_code("not base64!"), Err(BuildError::Base64));
    assert_eq!(decode_code("aGVsbG8"), Err(BuildError::Zlib));
    assert_eq!(Build::from_xml("<PathOfBuilding><Build className=\"Witch\"/></PathOfBuilding>"), Err(BuildError::NotABuild));
    assert!(matches!(Build::from_xml("<a"), Err(BuildError::Xml(_))));
    assert_eq!(BuildError::NotABuild.to_string(), "o texto não é um build do Path of Building do PoE 2");
}

#[test]
fn links() {
    // pobb.in/pob/<id> was used to download the fixtures above.
    assert_eq!(raw_code_url("https://pobb.in/2k0EPn6QOhTx").as_deref(), Some("https://pobb.in/pob/2k0EPn6QOhTx"));
    assert_eq!(raw_code_url(" pobb.in/2k0EPn6QOhTx/ ").as_deref(), Some("https://pobb.in/pob/2k0EPn6QOhTx"));
    // UNVERIFIED: download URLs below come from src/Modules/BuildSiteTools.lua of PathOfBuilding-PoE2 (dev), not fetched.
    assert_eq!(raw_code_url("https://poe.ninja/poe2/pob/abc").as_deref(), Some("https://poe.ninja/poe2/pob/raw/abc"));
    assert_eq!(raw_code_url("https://poe2.ninja/pob/abc").as_deref(), Some("https://poe.ninja/poe2/pob/raw/abc"));
    assert_eq!(raw_code_url("https://maxroll.gg/poe2/pob/x1").as_deref(), Some("https://maxroll.gg/poe2/api/pob/x1"));
    assert_eq!(raw_code_url("https://poe2db.tw/pob/x1").as_deref(), Some("https://poe2db.tw/pob/x1/raw"));
    assert_eq!(raw_code_url("https://pastebin.com/AbC123").as_deref(), Some("https://pastebin.com/raw/AbC123"));
    assert_eq!(raw_code_url("https://rentry.co/abc").as_deref(), Some("https://rentry.co/paste/abc/raw"));
    assert_eq!(raw_code_url("https://example.com/abc"), None);
    assert_eq!(raw_code_url("https://pobb.in/"), None);
    assert_eq!(raw_code_url("https://pobb.in/a/../b"), None);
}
