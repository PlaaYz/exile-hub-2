//! Feeds the tracker real Client.txt lines (PoE 2 4.5.0b) through `eh2_core::parse_line`.
use eh2_campaign::{CampaignError, CampaignTracker, Route};
use eh2_core::{Module, parse_line};

const ROUTE: &str = include_str!("../../../data/campaign.json");

fn tracker() -> CampaignTracker {
    CampaignTracker::new(Route::from_json(ROUTE).expect("data/campaign.json is valid"))
}

fn feed(t: &mut CampaignTracker, lines: &[&str]) {
    // `(null)` loading scenes parse to nothing, as in the real log.
    for r in lines.iter().filter_map(|l| parse_line(l)) {
        t.on_event(&r);
    }
}

#[test]
fn data_file_loads_and_log_confirmed_zones_have_ids() {
    let route = Route::from_json(ROUTE).unwrap();
    assert_eq!(route.game_version, "poe2_production/tags/1.0.0c");
    for z in route.acts.iter().flat_map(|a| &a.zones) {
        assert!(!z.verified || !z.area_id.is_empty(), "{} is verified without an id", z.name);
    }
}

#[test]
fn rejects_bad_json_and_duplicate_ids() {
    assert!(matches!(Route::from_json("{"), Err(CampaignError::Json(_))));
    let dup = r#"{"game_version":"x","acts":[{"act":1,"name":"Ato 1","zones":[
        {"area_id":"G1_1","name":"A","level":1},{"area_id":"G1_1","name":"B","level":2}]}]}"#;
    assert!(matches!(Route::from_json(dup), Err(CampaignError::DuplicateAreaId(id)) if id == "G1_1"));
}

#[test]
fn riverbank_then_town_keeps_zone() {
    let mut t = tracker();
    assert_eq!(t.id(), "campaign");
    feed(
        &mut t,
        &[
            r#"2026/05/16 17:31:45 28749281 2caa22d2 [DEBUG Client 14152] Generating level 1 area "G1_1" with seed 434313249"#,
            "2026/05/16 17:31:46 28749890 7fbd122e [INFO Client 14152] [SCENE] Set Source [The Riverbank]",
            "2026/05/16 17:34:18 28901859 3ef232c2 [INFO Client 14152] : Exile (Sorceress) is now level 2",
        ],
    );
    let s = t.state();
    assert_eq!(s.act, Some(1));
    assert_eq!(s.zone.as_ref().map(|z| z.name.as_str()), Some("The Riverbank"));
    assert!(!s.zone.unwrap().steps.is_empty());
    assert_eq!(s.next_zone.map(|z| z.area_id), Some("G1_2".into()));
    assert_eq!((s.character_level, s.area_level, s.level_gap), (Some(2), Some(1), Some(1)));

    // Town (level 15) changes neither the zone nor the area level.
    feed(
        &mut t,
        &[
            r#"2026/05/16 17:34:40 28924093 2caa22d2 [DEBUG Client 14152] Generating level 15 area "G1_town" with seed 1"#,
            "2026/05/16 17:34:41 28925484 7fbd122e [INFO Client 14152] [SCENE] Set Source [Clearfell Encampment]",
        ],
    );
    let s = t.state();
    assert_eq!(s.zone.map(|z| z.area_id), Some("G1_1".into()));
    assert_eq!(s.area_level, Some(1));
}

#[test]
fn hideout_keeps_zone_and_new_act_by_id() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            "2026/05/30 18:12:06 111285703 3ef23347 [INFO Client 16064] : Exile (Stormweaver) is now level 30",
            r#"2026/05/30 18:26:12 112132078 2caa233f [DEBUG Client 16064] Generating level 33 area "G3_1" with seed 3460360146"#,
            "2026/05/30 18:26:13 112133250 7fbd1225 [INFO Client 16064] [SCENE] Set Source [(null)]",
            "2026/05/30 18:26:13 112133265 7fbd1225 [INFO Client 16064] [SCENE] Set Source [Sandswept Marsh]",
            r#"2026/05/30 23:15:32 129492265 2caa233f [DEBUG Client 19168] Generating level 65 area "HideoutShoreline" with seed 1"#,
        ],
    );
    let s = t.state();
    assert_eq!(s.act, Some(3));
    assert_eq!(s.zone.map(|z| z.name), Some("Sandswept Marsh".into()));
    assert_eq!(s.level_gap, Some(-3));
}

#[test]
fn same_name_resolves_by_id() {
    let mut t = tracker();
    feed(&mut t, &[r#"2026/05/28 19:15:44 790025546 2caa22d2 [DEBUG Client 23332] Generating level 20 area "G2_3a" with seed 4080265034"#]);
    assert_eq!(t.state().next_zone.map(|z| z.area_id), Some("G2_10_1".into()));
    feed(&mut t, &[r#"2026/05/28 19:35:41 791223093 2caa22d2 [DEBUG Client 23332] Generating level 20 area "G2_3" with seed 1099116078"#]);
    assert_eq!(t.state().zone.map(|z| z.area_id), Some("G2_3".into()));
}

#[test]
fn zone_without_id_is_found_by_scene_name() {
    let route = r#"{"game_version":"x","acts":[{"act":3,"name":"Ato 3","zones":[{"name":"Jungle Ruins","level":34}]}]}"#;
    let mut t = CampaignTracker::new(Route::from_json(route).unwrap());
    feed(
        &mut t,
        &[
            r#"2026/05/30 18:40:00 112132078 2caa233f [DEBUG Client 16064] Generating level 34 area "G3_3" with seed 1"#,
            "2026/05/30 18:40:01 112133265 7fbd1225 [INFO Client 16064] [SCENE] Set Source [Jungle Ruins]",
        ],
    );
    let s = t.state();
    assert_eq!(s.zone.map(|z| (z.name, z.verified)), Some(("Jungle Ruins".into(), false)));
    assert_eq!(s.area_level, Some(34));
}

#[test]
fn league_area_does_not_move_route() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            r#"2026/05/16 17:31:45 28749281 2caa22d2 [DEBUG Client 14152] Generating level 1 area "G1_1" with seed 434313249"#,
            r#"2026/05/29 20:02:14 31493593 2caa233f [DEBUG Client 1996] Generating level 22 area "Abyss_Intro" with seed 2841528282"#,
            "2026/05/29 20:02:14 31494078 7fbd1225 [INFO Client 1996] [SCENE] Set Source [(null)]",
            "2026/05/29 20:02:14 31494078 7fbd1225 [INFO Client 1996] [SCENE] Set Source [Lightless Passage]",
        ],
    );
    assert_eq!(t.state().zone.map(|z| z.area_id), Some("G1_1".into()));
}

#[test]
fn state_serializes_for_the_ui() {
    let json = serde_json::to_string(&tracker().state()).unwrap();
    assert!(json.contains(r#""level_gap":null"#), "{json}");
}

#[test]
fn sanctum_does_not_jump_back_to_act_2() {
    let mut t = tracker();
    feed(
        &mut t,
        &[
            r#"2026/05/30 18:26:12 112132078 2caa233f [DEBUG Client 16064] Generating level 33 area "G3_1" with seed 3460360146"#,
            "2026/05/30 18:26:13 112133265 7fbd1225 [INFO Client 16064] [SCENE] Set Source [Sandswept Marsh]",
            r#"2026/05/29 21:04:29 35229203 2caa233f [DEBUG Client 1996] Generating level 22 area "Sanctum_1_Foyer_1" with seed 1"#,
            "2026/05/29 21:04:30 35229203 7fbd1225 [INFO Client 1996] [SCENE] Set Source [Trial of the Sekhemas]",
        ],
    );
    let s = t.state();
    assert_eq!(s.zone.map(|z| z.area_id), Some("G3_1".into()));
    assert_eq!(s.area_level, Some(22));
}

#[test]
fn location_marks_and_restore() {
    let mut t = tracker();
    let area = |id: &str| format!("2026/05/16 17:31:45 1 2 [DEBUG Client 1] Generating level 2 area \"{id}\" with seed 1");
    feed(&mut t, &[area("G1_1").as_str(), area("G1_2").as_str(), area("G1_town").as_str()]);
    let s = t.state();
    assert_eq!(s.location, eh2_campaign::Location::Town);
    assert_eq!(s.act_zones.iter().filter(|z| z.visited).count(), 2);
    assert!(s.act_zones[1].current && s.act_zones[2].next);
    let mut again = tracker();
    again.restore(t.save());
    assert_eq!(again.state(), s);
}
