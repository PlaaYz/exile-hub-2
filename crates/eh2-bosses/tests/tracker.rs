//! Feeds the tracker lines in the real Client.txt format (PoE 2 4.5.0b) through `eh2_core::parse_line`.
use eh2_bosses::{BossError, BossTracker, Bosses};
use eh2_core::{Module, parse_line};

const DATA: &str = include_str!("../../../data/bosses.json");

/// The first pinnacle with an arena id in the data file (MapUberBoss_Monolith).
// UNVERIFIED: arena ids come from poe2db, not from a Client.txt; confirm with a log that enters a pinnacle arena.
fn arena(bosses: &Bosses) -> (String, String) {
    let p = bosses.pinnacles.iter().find(|p| !p.area_id.is_empty()).expect("data/bosses.json has an arena id");
    (p.name.clone(), p.area_id.clone())
}

fn feed(t: &mut BossTracker, lines: &[String]) {
    for r in lines.iter().filter_map(|l| parse_line(l)) {
        t.on_event(&r);
    }
}

// UNVERIFIED: map ids ("MapCrypt" here) are made up; confirm with an endgame Client.txt (SPEC.md §5 item 2).
fn generated(time: &str, level: u32, id: &str) -> String {
    generated_seed(time, level, id, 7)
}

fn generated_seed(time: &str, level: u32, id: &str, seed: u64) -> String {
    format!("2026/06/01 {time} 1 2caa22d2 [DEBUG Client 14152] Generating level {level} area \"{id}\" with seed {seed}")
}

fn slain(time: &str) -> String {
    format!("2026/06/01 {time} 1 3ef232c2 [INFO Client 14152] : Exile has been slain.")
}

#[test]
fn data_file_loads() {
    let bosses = Bosses::from_json(DATA).unwrap();
    assert!(!bosses.game_version.is_empty());
    for p in &bosses.pinnacles {
        assert!(!p.verified || !p.area_id.is_empty(), "{} is verified without an id", p.name);
        assert!(!p.verified || !p.sources.is_empty(), "{} is verified without a source", p.name);
    }
}

#[test]
fn rejects_bad_json_and_duplicate_ids() {
    assert!(matches!(Bosses::from_json("{"), Err(BossError::Json(_))));
    let dup = r#"{"game_version":"x","pinnacles":[
        {"name":"A","area_id":"X","entry":""},{"name":"B","area_id":"X","entry":""}]}"#;
    assert!(matches!(Bosses::from_json(dup), Err(BossError::DuplicateAreaId(id)) if id == "X"));
}

#[test]
fn arena_death_retry_and_leave() {
    let bosses = Bosses::from_json(DATA).unwrap();
    let (boss, id) = arena(&bosses);
    let mut t = BossTracker::new(bosses);
    feed(
        &mut t,
        &[
            generated("20:00:00", 80, "HideoutShoreline"),
            generated("20:00:10", 82, &id),
            "2026/06/01 20:00:12 1 7fbd122e [INFO Client 14152] [SCENE] Set Source [Arena]".into(),
            slain("20:01:10"),
        ],
    );
    let s = t.state().current.unwrap();
    assert_eq!((s.boss.as_str(), s.attempts, s.deaths, s.duration_secs), (boss.as_str(), 1, 1, 60));
    assert_eq!(s.area_level, 82);

    // Back to the hideout and through the same arena again: same session, second attempt.
    feed(&mut t, &[generated("20:01:20", 80, "HideoutShoreline"), generated("20:03:00", 82, &id), slain("20:04:00")]);
    let s = t.state().current.unwrap();
    assert_eq!((s.attempts, s.deaths), (2, 2));

    // A death in the hideout is not the boss's; leaving for a map closes the session.
    feed(&mut t, &[generated("20:04:30", 80, "HideoutShoreline"), slain("20:05:00"), generated("20:06:00", 79, "MapCrypt")]);
    let st = t.state();
    assert!(st.current.is_none());
    assert_eq!(st.history.len(), 1);
    let s = &st.history[0];
    assert_eq!((s.attempts, s.deaths, s.duration_secs), (2, 2, 260));
}

#[test]
fn plain_map_opens_no_session() {
    let mut t = BossTracker::new(Bosses::from_json(DATA).unwrap());
    feed(&mut t, &[generated("21:00:00", 79, "MapCrypt"), slain("21:00:30")]);
    let st = t.state();
    assert!(st.current.is_none() && st.history.is_empty());
}

#[test]
fn state_json_for_the_ui() {
    let bosses = Bosses::from_json(DATA).unwrap();
    let (_, id) = arena(&bosses);
    let mut t = BossTracker::new(bosses);
    feed(&mut t, &[generated("20:00:10", 82, &id)]);
    let json = serde_json::to_value(t.state()).unwrap();
    assert_eq!(json["in_arena"], true);
    assert_eq!(json["current"]["attempts"], 1);
}

#[test]
fn new_seed_is_a_new_fight() {
    // UNVERIFIED: that a retry keeps the seed and new fragments give a new one; confirm with a Client.txt from a pinnacle.
    let mut t = BossTracker::new(Bosses::from_json(DATA).unwrap());
    feed(
        &mut t,
        &[
            generated_seed("20:00:00", 74, "MapUberBoss_Monolith", 1),
            generated_seed("20:05:00", 80, "HideoutShoreline", 1),
            generated_seed("21:00:00", 74, "MapUberBoss_Monolith", 2),
        ],
    );
    let st = t.state();
    assert_eq!(st.history.len(), 1);
    assert_eq!((st.history[0].attempts, st.history[0].duration_secs), (1, 300));
    assert_eq!(st.current.map(|s| s.attempts), Some(1));
}

#[test]
fn quest_arena_and_repoe_ids() {
    // UNVERIFIED: ids from RePoE world_areas.json 0.5.5.10 (only the Citadels show a `_Quest` id there).
    let mut t = BossTracker::new(Bosses::from_json(DATA).unwrap());
    feed(&mut t, &[generated("20:00:00", 79, "MapUberBoss_Divinity_Quest"), generated("20:10:00", 79, "MapUberBoss_Delirium")]);
    let st = t.state();
    assert_eq!(st.history[0].boss, "The Arbiter of Divinity");
    assert_eq!(st.history[0].area_id, "MapUberBoss_Divinity");
    assert_eq!(st.current.unwrap().boss, "Kosis, The Revelation");
}

#[test]
fn verified_defaults_to_false_and_citadels_are_not_bosses() {
    let b = Bosses::from_json(r#"{"game_version":"x","pinnacles":[{"name":"A","area_id":"X","entry":""}]}"#).unwrap();
    assert!(!b.pinnacles[0].verified);
    let all = Bosses::from_json(DATA).unwrap();
    assert!(all.pinnacles.iter().all(|p| !p.area_id.contains("Citadel")));
}

#[test]
fn restart_inside_the_arena_is_not_a_new_attempt() {
    use eh2_core::Module;
    let data = eh2_bosses::Bosses::from_json(include_str!("../../../data/bosses.json")).unwrap();
    let area = data.pinnacles.iter().find(|p| !p.area_id.is_empty()).unwrap().area_id.clone();
    let mut t = eh2_bosses::BossTracker::new(data);
    let ev = |pid: u32, time: &str| {
        eh2_core::parse_line(&format!("2026/05/19 {time} 1 2 [DEBUG Client {pid}] Generating level 80 area \"{area}\" with seed 7"))
            .unwrap()
    };
    t.on_event(&ev(1, "10:00:00"));
    t.on_event(&ev(2, "20:00:00"));
    let s = t.state().current.unwrap();
    assert_eq!((s.attempts, s.duration_secs), (1, 0));
}

#[test]
fn per_boss_adds_up_fights_and_counts_the_current_one() {
    let data = Bosses::from_json(DATA).unwrap();
    let (name, arena_id) = arena(&data);
    let mut t = BossTracker::new(data);
    feed(&mut t, &[generated_seed("10:00:00", 80, &arena_id, 1), slain("10:01:00"), generated("10:02:00", 65, "G_Endgame_Town")]);
    feed(&mut t, &[generated_seed("11:00:00", 80, &arena_id, 2)]);
    let rows = t.state().per_boss;
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].boss.as_str(), rows[0].fights, rows[0].attempts, rows[0].deaths), (name.as_str(), 2, 2, 1));
    assert_eq!(rows[0].attempts_by_day.values().sum::<u32>(), 2);
}
