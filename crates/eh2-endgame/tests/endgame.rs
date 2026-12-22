//! Map sessions from log lines in the real PoE 2 Client.txt format, through `eh2_core::parse_line`.
//! UNVERIFIED: no map was ever seen in a real log; ids come from RePoE world_areas.json (0.5.5.10).
//! Confirm with `cargo run -p eh2-core --example tail -- --replay` on a log with an endgame session.
use eh2_core::{Module, Rarity, parse_item_text, parse_line};
use eh2_endgame::{EndgameData, EndgameError, MapTracker, parse_waystone};

const DATA: &str = include_str!("../../../data/endgame.json");

fn tracker() -> MapTracker {
    MapTracker::new(EndgameData::from_json(DATA).expect("data/endgame.json is valid"))
}

fn generated(time: &str, level: u32, id: &str, seed: u64) -> String {
    format!(r#"2026/12/01 {time} 28749281 2caa22d2 [DEBUG Client 14152] Generating level {level} area "{id}" with seed {seed}"#)
}

fn scene(time: &str, name: &str) -> String {
    format!("2026/12/01 {time} 28749890 7fbd122e [INFO Client 14152] [SCENE] Set Source [{name}]")
}

fn death(time: &str) -> String {
    format!("2026/12/01 {time} 28901859 3ef232c2 [INFO Client 14152] : Exile has been slain.")
}

fn feed(t: &mut MapTracker, lines: &[String]) {
    for r in lines.iter().filter_map(|l| parse_line(l)) {
        t.on_event(&r);
    }
}

#[test]
fn data_file_loads() {
    let d = EndgameData::from_json(DATA).unwrap();
    assert_eq!(d.tiers.len(), 16);
    assert_eq!(d.area_level(1), Some(65)); // poe2db.tw/us/Waystones: level = 64 + tier
    assert_eq!(d.area_level(16), Some(80));
    assert_eq!(d.tier_for_level(79), Some(15));
    assert_eq!(d.map("MapSavanna").map(|m| m.name.as_str()), Some("Savannah"));
    assert!(d.maps.iter().all(|m| m.id.starts_with("Map")));
}

#[test]
fn rejects_bad_json_and_duplicate_ids() {
    assert!(matches!(EndgameData::from_json("{"), Err(EndgameError::Json(_))));
    let dup = r#"{"game_version":"x","tiers":[],"maps":[{"id":"MapA","name":"A"},{"id":"MapA","name":"B"}]}"#;
    assert!(matches!(EndgameData::from_json(dup), Err(EndgameError::DuplicateMapId(id)) if id == "MapA"));
}

#[test]
fn map_session_survives_portal_back_and_closes_on_next_map() {
    let mut t = tracker();
    assert_eq!(t.id(), "endgame");
    feed(
        &mut t,
        &[
            generated("20:00:00", 65, "HideoutFelled", 1),
            scene("20:00:01", "Felled Hideout"),
            generated("20:01:00", 78, "MapBurialBog", 111),
            scene("20:01:02", "Burial Bog"),
            death("20:03:00"),
            generated("20:04:00", 65, "HideoutFelled", 1),  // portal out
            generated("20:05:00", 78, "MapBurialBog", 111), // same instance: same session
            death("20:06:00"),
            generated("20:09:00", 65, "HideoutFelled", 1),
        ],
    );
    let s = t.state();
    let cur = s.current.as_ref().unwrap();
    assert_eq!(cur.area_id, "MapBurialBog");
    assert_eq!(cur.name.as_deref(), Some("Burial Bog"));
    assert_eq!((cur.area_level, cur.tier, cur.deaths), (78, Some(14), 2));
    assert_eq!(cur.duration_secs, 8 * 60); // until the last exit, hideout time not after it
    assert!(s.history.is_empty());

    feed(&mut t, &[generated("20:10:00", 79, "MapSavanna", 222), scene("20:10:01", "Savannah")]);
    let s = t.state();
    assert_eq!(s.history.len(), 1);
    assert_eq!(s.history[0].duration_secs, 8 * 60);
    assert_eq!(s.current.as_ref().map(|c| (c.tier, c.deaths)), Some((Some(15), 0)));
}

#[test]
fn unknown_map_id_takes_scene_name_and_sub_area_keeps_session() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            generated("21:00:00", 70, "MapSomethingNew", 5), // AreaKind::Map by prefix, not in data
            scene("21:00:01", "Something New"),
            generated("21:02:00", 70, "Abyss_Intro", 6), // sub-area from inside the map
            scene("21:02:01", "The Abyss"),
        ],
    );
    let cur = t.state().current.unwrap();
    assert_eq!(cur.name.as_deref(), Some("Something New"));
    assert_eq!((cur.tier, cur.duration_secs), (Some(6), 121));
}

#[test]
fn leaving_to_non_map_area_ends_session_and_hideout_deaths_dont_count() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            generated("22:00:00", 80, "MapFortress", 9),
            generated("22:05:00", 65, "HideoutFelled", 1),
            death("22:05:30"),
            generated("22:06:00", 1, "G1_1", 3),
        ],
    );
    let s = t.state();
    assert!(s.current.is_none());
    assert_eq!((s.history[0].deaths, s.history[0].duration_secs), (0, 300));
    assert!(serde_json::to_string(&s).unwrap().contains(r#""area_id":"MapFortress""#));
}

#[test]
fn pinnacle_arenas_belong_to_bosses() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            generated("23:00:00", 65, "HideoutFelled", 1),
            generated("23:01:00", 74, "MapUberBoss_Monolith", 4),
            death("23:02:00"),
            generated("23:03:00", 65, "HideoutFelled", 1),
            generated("23:04:00", 79, "MapUberBoss_Ritual_Quest", 5),
        ],
    );
    let s = t.state();
    assert!(s.current.is_none() && s.history.is_empty());
}

#[test]
fn citadel_is_a_map_session() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            generated("23:00:00", 65, "HideoutFelled", 1),
            generated("23:01:00", 80, "MapUberBoss_IronCitadel", 4),
            death("23:02:00"),
            generated("23:03:00", 65, "HideoutFelled", 1),
        ],
    );
    let cur = t.state().current.unwrap();
    assert_eq!(cur.name.as_deref(), Some("The Iron Citadel"));
    assert_eq!((cur.deaths, cur.duration_secs, cur.tier), (1, 120, Some(16)));
}

#[test]
fn clock_going_back_never_gives_negative_duration() {
    let mut t = tracker();
    feed(&mut t, &[generated("23:00:00", 70, "MapSump", 4), death("22:00:00")]);
    assert_eq!(t.state().current.map(|c| c.duration_secs), Some(0));
}

#[test]
fn verified_defaults_to_false() {
    let d =
        EndgameData::from_json(r#"{"game_version":"x","tiers":[{"tier":1,"area_level":65}],"maps":[{"id":"MapA","name":"A"}]}"#).unwrap();
    assert!(!d.tiers[0].verified && !d.maps[0].verified);
}

// Exiled-Exchange-2 renderer/specs/Parser/items.ts fixture `RareMap` (lines 777-800), advanced copy (Ctrl+Alt+C).
// UNVERIFIED: fixture predates 0.5; confirm by copying a waystone in the current client.
const RARE: &str = "Item Class: Waystones\r\nRarity: Rare\r\nDesolate Route\r\nWaystone (Tier 14)\r\n--------\r\n\
Revives Available: 2 (augmented)\r\nPack Size: +34% (augmented)\r\nRare Monsters: +28% (augmented)\r\n\
Waystone Drop Chance: +75% (augmented)\r\n--------\r\nItem Level: 80\r\n--------\r\n\
{ Prefix Modifier \"Shocking\" (Tier: 1) }\r\nArea has patches of Shocked Ground — Unscalable Value\r\n\
{ Prefix Modifier \"Painful\" (Tier: 1) }\r\n28(26-30)% increased Monster Damage\r\n\
{ Suffix Modifier \"of Splitting\" (Tier: 2) }\r\nMonsters fire 2 additional Projectiles\r\n\
{ Suffix Modifier \"of Destruction\" (Tier: 1) }\r\nMonsters have 293(260-300)% increased Critical Hit Chance\r\n\
+26(26-30)% to Monster Critical Damage Bonus\r\n--------\r\n\
Can be used in a Map Device, allowing you to enter a Map. Waystones can only be used once.\r\n";

#[test]
fn rare_waystone() {
    let w = parse_waystone(&parse_item_text(RARE).unwrap()).unwrap();
    assert_eq!((w.tier, w.item_level, w.corrupted), (14, Some(80), false));
    assert_eq!(w.rarity, Rarity::Rare);
    assert_eq!(w.name.as_deref(), Some("Desolate Route"));
    assert_eq!(w.stats.revives_available, Some(2));
    assert_eq!(w.stats.pack_size, Some(34));
    assert_eq!(w.stats.rare_monsters, Some(28));
    assert_eq!(w.stats.waystone_drop_chance, Some(75));
    assert_eq!(w.stats.item_rarity, None);
    assert_eq!(w.mods.len(), 5);
    assert_eq!(w.mods[2], "Monsters fire 2 additional Projectiles");
}

#[test]
fn normal_corrupted_waystone_and_non_waystone() {
    // UNVERIFIED: built from the RareMap fixture's layout; "Corrupted" closing section as in EE2's RareMapFakeAllProps.
    let w = parse_waystone(
        &parse_item_text("Item Class: Waystones\nRarity: Normal\nWaystone (Tier 3)\n--------\nItem Level: 68\n--------\nCorrupted\n")
            .unwrap(),
    )
    .unwrap();
    assert_eq!((w.tier, w.corrupted, w.name, w.mods.len()), (3, true, None, 0));
    let ring = parse_item_text("Item Class: Rings\nRarity: Rare\nDoom Loop\nRuby Ring\n--------\n+70 to maximum Life").unwrap();
    assert_eq!(parse_waystone(&ring), None);
}

#[test]
fn game_restart_is_not_map_time_and_history_is_capped() {
    use eh2_core::Module;
    let data = eh2_endgame::EndgameData::from_json(include_str!("../../../data/endgame.json")).unwrap();
    let mut t = eh2_endgame::MapTracker::new(data);
    let ev = |pid: u32, hour: u8, area: &str, seed: u32| {
        eh2_core::parse_line(&format!(
            "2026/05/19 {hour:02}:00:00 1 2 [DEBUG Client {pid}] Generating level 79 area \"{area}\" with seed {seed}"
        ))
        .unwrap()
    };
    t.on_event(&ev(1, 10, "MapWoodland", 1));
    t.on_event(&ev(2, 20, "G_Endgame_Town", 1));
    assert_eq!(t.state().current.unwrap().duration_secs, 0);
    for seed in 2..150 {
        t.on_event(&ev(2, 20, "MapWoodland", seed));
    }
    assert_eq!(t.state().history.len(), 100);
}

#[test]
fn reentering_after_a_restart_skips_the_closed_time() {
    use eh2_core::Module;
    let data = eh2_endgame::EndgameData::from_json(include_str!("../../../data/endgame.json")).unwrap();
    let mut t = eh2_endgame::MapTracker::new(data);
    let ev = |pid: u32, time: &str, area: &str| {
        eh2_core::parse_line(&format!("2026/05/19 {time} 1 2 [DEBUG Client {pid}] Generating level 79 area \"{area}\" with seed 7"))
            .unwrap()
    };
    t.on_event(&ev(1, "10:00:00", "MapWoodland"));
    t.on_event(&ev(1, "10:05:00", "G_Endgame_Town"));
    t.on_event(&ev(2, "20:00:00", "MapWoodland"));
    t.on_event(&ev(2, "20:01:00", "G_Endgame_Town"));
    assert_eq!(t.state().current.unwrap().duration_secs, 6 * 60);
}

#[test]
fn portuguese_waystone() {
    let text = "Classe do Item: Pedras-guia\nRaridade: Mágico\nPedra-guia (Nível 3)\n--------\nTamanho de Grupos de Monstros: +10% (augmented)\nChance de obtenção de Pedra-guia: +50%\n--------\nNível do Item: 70\n--------\nMonstros causam 10% de Dano extra\n--------\nCorrompido";
    let w = eh2_endgame::parse_waystone(&eh2_core::parse_item_text(text).unwrap()).unwrap();
    assert_eq!((w.tier, w.item_level, w.corrupted), (3, Some(70), true));
    assert_eq!((w.stats.pack_size, w.stats.waystone_drop_chance), (Some(10), Some(50)));
    assert_eq!(w.mods, ["Monstros causam 10% de Dano extra"]);
}

#[test]
fn advanced_copy_splits_prefix_and_suffix() {
    let text = "Item Class: Waystones\nRarity: Rare\nDread Path\nWaystone (Tier 5)\n--------\n{ Prefix Modifier \"A\" (Tier: 1) }\nMonsters deal 10% extra Damage\n{ Suffix Modifier \"of B\" (Tier: 1) }\nPlayers are Cursed";
    let w = eh2_endgame::parse_waystone(&eh2_core::parse_item_text(text).unwrap()).unwrap();
    assert_eq!((w.prefixes.len(), w.suffixes.len(), w.mods.len()), (1, 1, 2));
}

#[test]
fn history_grouped_by_map_and_by_day() {
    let mut t = tracker();
    let day = |d: u8, time: &str, id: &str, seed: u64| generated(time, 79, id, seed).replacen("/01 ", &format!("/{d:02} "), 1);
    feed(
        &mut t,
        &[
            day(19, "10:00:00", "MapUnknownThing", 1),
            day(19, "10:05:00", "G_Endgame_Town", 9),
            day(20, "10:10:00", "MapUnknownThing", 2),
            // o nome só aparece na segunda vez
            scene("10:10:01", "Lugar Novo").replacen("/01 ", "/20 ", 1),
            day(20, "10:13:00", "G_Endgame_Town", 9),
            day(20, "10:20:00", "MapWoodland", 3),
        ],
    );
    let s = t.state();
    assert_eq!(s.by_map.len(), 1);
    assert_eq!((s.by_map[0].name.as_str(), s.by_map[0].runs), ("Lugar Novo", 2));
    let days: Vec<(&str, usize)> = s.days.iter().map(|d| (d.date.as_str(), d.maps)).collect();
    assert_eq!(days, [("2026-12-20", 1), ("2026-12-19", 1)]);
}

#[test]
fn map_row_keeps_the_last_known_tier() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            generated("10:00:00", 79, "MapWoodland", 1),
            generated("10:05:00", 65, "G_Endgame_Town", 9),
            // nível sem tier conhecido
            generated("10:10:00", 30, "MapWoodland", 2),
            generated("10:15:00", 65, "G_Endgame_Town", 9),
            // o mapa seguinte fecha o anterior
            generated("10:20:00", 79, "MapCrypt", 3),
        ],
    );
    let s = t.state();
    assert_eq!((s.history.len(), s.by_map[0].tier), (2, Some(15)));
}
