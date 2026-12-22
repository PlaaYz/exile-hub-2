//! O app lê um arquivo de terceiro e a área de transferência: entrada esquisita não pode derrubar.

const SEEDS: &[&str] = &[
    "2026/05/19 10:00:00 1 2 [DEBUG Client 1] Generating level 79 area \"MapWoodland\" with seed 12",
    "2026/05/19 11:01:00 1 2 [INFO Client 1] : Exile (Sorceress) is now level 3",
    "2026/05/19 09:59:00 ***** LOG FILE OPENING *****",
    "Item Class: Waystones\nRarity: Rare\nDread Path\nWaystone (Tier 5)\n--------\nWaystone Drop Chance: +50%\n--------\nItem Level: 70\n--------\n{ Prefix Modifier \"A\" (Tier: 1) }\nMonsters deal 10% extra Damage",
    "Classe do Item: Pedras-guia\nRaridade: Mágico\nPedra-guia (Nível 3)\n--------\nNível do Item: 70\n--------\nCorrompido",
];

#[test]
fn mutated_input_never_panics() {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n.max(1) as u64) as usize
    };
    let odd = ['\n', '-', ':', '{', '}', '"', '(', ')', '%', '+', '9', ' ', 'é', '—', '\0', '['];
    for _ in 0..20_000 {
        let mut text: Vec<char> = SEEDS[next(SEEDS.len())].chars().collect();
        for _ in 0..1 + next(8) {
            let at = next(text.len());
            match next(5) {
                0 if !text.is_empty() => drop(text.remove(at)),
                1 => text.insert(at, odd[next(odd.len())]),
                2 => text.truncate(at),
                3 => text.extend_from_within(at..),
                _ => text.extend(std::iter::repeat_n('9', 40)),
            }
            text.truncate(4_000);
        }
        let text: String = text.into_iter().collect();
        for line in text.lines() {
            let _ = eh2_core::parse_line(line);
            let _ = eh2_core::system_message(line);
        }
        if let Some(item) = eh2_core::parse_item_text(&text) {
            let _ = eh2_endgame::parse_waystone(&item);
        }
    }
}
