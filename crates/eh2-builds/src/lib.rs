//! Import of Path of Building (PoE 2) builds: export code -> XML -> `Build`.
//! Format from PathOfBuilding-PoE2 (dev): src/Classes/ImportTab.lua (code), src/Modules/Build.lua and the
//! tabs' `Save` functions (XML), src/Modules/BuildSiteTools.lua (links).
use std::fmt;
use std::io::Read;

use roxmltree::{Document, Node};
use serde::Serialize;

/// Decompressed XML larger than this is refused (zlib bomb guard; real builds are well under 1 MiB).
const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;
/// PoB builds nest about 6 levels; roxmltree recurses per level, and in debug ~250 levels overflow a 1 MB stack.
const MAX_XML_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    /// Text is not base64 (standard or url-safe).
    Base64,
    /// Base64 decoded, but it is not zlib data.
    Zlib,
    TooLarge,
    /// Decompressed data is not UTF-8.
    Utf8,
    Xml(String),
    /// XML nested deeper than `MAX_XML_DEPTH` (would overflow the stack in the parser).
    TooDeep,
    /// XML parsed, but it is not a PoB build (`<PathOfBuilding2>` with `<Build>`).
    NotABuild,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Base64 => write!(f, "o código do PoB não é base64 válido"),
            Self::Zlib => write!(f, "o código do PoB está corrompido (falha ao descomprimir)"),
            Self::TooLarge => write!(f, "o build é grande demais"),
            Self::Utf8 => write!(f, "o build não é texto UTF-8"),
            Self::Xml(e) => write!(f, "XML do build inválido: {e}"),
            Self::TooDeep => write!(f, "o XML do build tem níveis aninhados demais"),
            Self::NotABuild => write!(f, "o texto não é um build do Path of Building do PoE 2"),
        }
    }
}

impl std::error::Error for BuildError {}

/// Export code (base64 url-safe of zlib(XML), as PoB writes it) -> XML text.
/// Also accepts the standard alphabet, padding and whitespace/line breaks in the middle.
pub fn decode_code(code: &str) -> Result<String, BuildError> {
    let bytes = base64_decode(code).ok_or(BuildError::Base64)?;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(bytes.as_slice()).take(MAX_XML_BYTES + 1).read_to_end(&mut out).map_err(|_| BuildError::Zlib)?;
    if out.len() as u64 > MAX_XML_BYTES {
        return Err(BuildError::TooLarge);
    }
    String::from_utf8(out).map_err(|_| BuildError::Utf8)
}

/// XML -> export code, as PoB writes it (url-safe base64 of zlib).
pub fn encode_code(xml: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    // writing into a Vec does not fail
    let bytes = std::io::Write::write_all(&mut zip, xml.as_bytes()).and_then(|()| zip.finish()).unwrap_or_default();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Link to a build site -> URL of the raw code, using the sites PoB itself knows
/// (`buildSites.websiteList`). `None` when the text is not one of those links. The app downloads it.
pub fn raw_code_url(link: &str) -> Option<String> {
    let s = link.trim();
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let s = s.strip_prefix("www.").unwrap_or(s);
    let (prefix, before, after): (&str, &str, &str) = [
        ("maxroll.gg/poe2/pob/", "https://maxroll.gg/poe2/api/pob/", ""),
        ("pobb.in/pob/", "https://pobb.in/pob/", ""),
        ("pobb.in/", "https://pobb.in/pob/", ""),
        ("poe.ninja/poe2/pob/raw/", "https://poe.ninja/poe2/pob/raw/", ""),
        ("poe.ninja/poe2/pob/", "https://poe.ninja/poe2/pob/raw/", ""),
        ("poe2.ninja/pob/", "https://poe.ninja/poe2/pob/raw/", ""),
        ("poe2db.tw/pob/", "https://poe2db.tw/pob/", "/raw"),
        ("pastebin.com/raw/", "https://pastebin.com/raw/", ""),
        ("pastebin.com/", "https://pastebin.com/raw/", ""),
        ("pastebinp.com/raw/", "https://pastebinp.com/raw/", ""),
        ("pastebinp.com/", "https://pastebinp.com/raw/", ""),
        ("rentry.co/", "https://rentry.co/paste/", "/raw"),
    ]
    .into_iter()
    .find(|(p, _, _)| s.starts_with(p))?;
    let id = s[prefix.len()..].split(['?', '#']).next()?.trim_end_matches('/');
    let id = id.strip_suffix("/raw").unwrap_or(id);
    let ok = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| format!("{before}{id}{after}"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Build {
    pub class: String,
    pub ascendancy: Option<String>,
    pub level: u32,
    /// Name of the first active gem of the main socket group.
    pub main_skill: Option<String>,
    /// Groups of the active skill set.
    pub skill_groups: Vec<SkillGroup>,
    /// Items of the active item set, plus jewels socketed in the active tree (`Jewel <nodeId>`).
    pub items: Vec<SlotItem>,
    /// Allocated node ids of the active tree spec.
    pub tree_nodes: Vec<u32>,
    pub notes: String,
    /// `targetVersion` of `<Build>` (e.g. `0_1`).
    pub game_version: Option<String>,
    /// `treeVersion` of the active spec (e.g. `0_5`).
    pub tree_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillGroup {
    pub label: Option<String>,
    pub slot: Option<String>,
    pub enabled: bool,
    pub gems: Vec<Gem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Gem {
    pub name: String,
    pub level: u32,
    pub quality: u32,
    pub support: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlotItem {
    /// PoB slot name: `Weapon 1`, `Helmet`, `Ring 1`, `Charm 2`, `Jewel 26196`...
    pub slot: String,
    /// In-game clipboard layout, readable by `eh2_core::parse_item_text`.
    pub text: String,
}

impl Build {
    pub fn from_xml(xml: &str) -> Result<Build, BuildError> {
        if xml_depth(xml) > MAX_XML_DEPTH {
            return Err(BuildError::TooDeep);
        }
        let doc = Document::parse(xml).map_err(|e| BuildError::Xml(e.to_string()))?;
        let root = doc.root_element();
        let build = child(root, "Build").filter(|_| root.has_tag_name("PathOfBuilding2")).ok_or(BuildError::NotABuild)?;
        let class = build.attribute("className").filter(|c| !c.is_empty()).ok_or(BuildError::NotABuild)?;

        let skill_groups: Vec<SkillGroup> = active(child(root, "Skills"), "SkillSet", "activeSkillSet")
            .map(|set| set.children().filter(|n| n.has_tag_name("Skill")).map(skill_group).collect())
            .unwrap_or_default();
        let main_skill = num(build, "mainSocketGroup")
            .and_then(|i| skill_groups.get((i as usize).checked_sub(1)?))
            .and_then(|g| g.gems.iter().find(|g| !g.support))
            .map(|g| g.name.clone());

        let spec = active(child(root, "Tree"), "Spec", "activeSpec");
        let items_node = child(root, "Items");
        let item_text = |id: &str| {
            items_node?
                .children()
                .find(|n| n.has_tag_name("Item") && n.attribute("id") == Some(id))
                .and_then(|n| n.text())
                .and_then(clipboard_text)
        };
        let mut items: Vec<SlotItem> = active(items_node, "ItemSet", "activeItemSet")
            .into_iter()
            .flat_map(|set| set.children().filter(|n| n.has_tag_name("Slot")))
            .filter_map(|s| Some(SlotItem { slot: s.attribute("name")?.to_owned(), text: item_text(s.attribute("itemId")?)? }))
            .collect();
        if let Some(sockets) = spec.and_then(|s| child(s, "Sockets")) {
            items.extend(sockets.children().filter(|n| n.has_tag_name("Socket")).filter_map(|s| {
                Some(SlotItem { slot: format!("Jewel {}", s.attribute("nodeId")?), text: item_text(s.attribute("itemId")?)? })
            }));
        }

        Ok(Build {
            class: class.to_owned(),
            ascendancy: build.attribute("ascendClassName").filter(|a| !a.is_empty() && *a != "None").map(str::to_owned),
            level: num(build, "level").unwrap_or(1),
            main_skill,
            skill_groups,
            items,
            tree_nodes: spec
                .and_then(|s| s.attribute("nodes"))
                .map(|n| n.split(',').filter_map(|x| x.trim().parse().ok()).collect())
                .unwrap_or_default(),
            notes: child(root, "Notes").and_then(|n| n.text()).unwrap_or("").trim().to_owned(),
            game_version: build.attribute("targetVersion").map(str::to_owned),
            tree_version: spec.and_then(|s| s.attribute("treeVersion")).map(str::to_owned),
        })
    }
}

/// Maximum element nesting, by a plain scan of tags (comments, CDATA, `<?..?>` and `<!..>` skipped).
/// Malformed input only needs to be counted, not validated: the parser rejects it afterwards.
fn xml_depth(xml: &str) -> usize {
    let (mut depth, mut max, mut rest) = (0usize, 0usize, xml);
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        let skip_to = |end: &str| rest.find(end).map_or(rest.len(), |j| j + end.len());
        let n = if rest.starts_with("<!--") {
            skip_to("-->")
        } else if rest.starts_with("<![CDATA[") {
            skip_to("]]>")
        } else if rest.starts_with("<?") {
            skip_to("?>")
        } else if rest.starts_with("<!") || rest.starts_with("</") {
            depth = depth.saturating_sub(usize::from(rest.starts_with("</")));
            skip_to(">")
        } else {
            // Open tag: find its `>` outside quoted attribute values.
            let mut quote = None;
            let end = rest.char_indices().skip(1).find(|&(_, c)| match quote {
                Some(q) => {
                    if c == q {
                        quote = None;
                    }
                    false
                }
                None if c == '"' || c == '\'' => {
                    quote = Some(c);
                    false
                }
                None => c == '>',
            });
            match end {
                Some((j, _)) => {
                    if !rest[..j].ends_with('/') {
                        depth += 1;
                        max = max.max(depth);
                    }
                    j + 1
                }
                None => rest.len(),
            }
        };
        rest = &rest[n..];
    }
    max
}

fn child<'a, 'i>(n: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn num(n: Node, attr: &str) -> Option<u32> {
    n.attribute(attr)?.trim().parse().ok()
}

/// The set the section marks as active (`id` for skill/item sets, 1-based position for tree specs);
/// falls back to the first set.
fn active<'a, 'i>(section: Option<Node<'a, 'i>>, tag: &str, active_attr: &str) -> Option<Node<'a, 'i>> {
    let section = section?;
    let want = section.attribute(active_attr);
    let mut sets = section.children().filter(|n| n.has_tag_name(tag));
    let by_id = sets.clone().find(|n| n.attribute("id").is_some() && n.attribute("id") == want);
    let by_pos = want.and_then(|w| w.parse::<usize>().ok()).and_then(|i| sets.clone().nth(i.checked_sub(1)?));
    by_id.or(by_pos).or_else(|| sets.next())
}

fn skill_group(n: Node) -> SkillGroup {
    let attr = |a: &str| n.attribute(a).filter(|v| !v.is_empty()).map(str::to_owned);
    SkillGroup {
        label: attr("label"),
        slot: attr("slot"),
        enabled: n.attribute("enabled") != Some("false"),
        gems: n
            .children()
            .filter(|g| g.has_tag_name("Gem"))
            .filter_map(|g| {
                let id = |a| g.attribute(a).unwrap_or("");
                Some(Gem {
                    name: g.attribute("nameSpec").filter(|v| !v.is_empty())?.to_owned(),
                    level: num(g, "level").unwrap_or(1),
                    quality: num(g, "quality").unwrap_or(0),
                    // gemId is `Metadata/Items/Gem(s)/SupportGem...`; skillId alone misses e.g. `ProlongedDurationSupportPlayerTwo`.
                    support: id("gemId").contains("/SupportGem") || id("skillId").starts_with("Support"),
                    enabled: g.attribute("enabled") != Some("false"),
                })
            })
            .collect(),
    }
}

/// PoB item text (`Rarity: RARE`, name, base, then properties and mods with no separators)
/// -> clipboard layout: `Rarity: Rare`, name/base, `--------`, the rest as PoB wrote it
/// (mod tags such as `{enchant}` and the `Implicits: N` line are kept).
fn clipboard_text(raw: &str) -> Option<String> {
    let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty());
    let rarity = lines.next()?.strip_prefix("Rarity: ")?;
    let rarity = match rarity.to_ascii_uppercase().as_str() {
        "NORMAL" => "Normal",
        "MAGIC" => "Magic",
        "RARE" => "Rare",
        // The game copies relics as `Rarity: Unique` (PoB-PoE2 src/Classes/Item.lua:504-511 detects them by "Foil Unique").
        "UNIQUE" | "RELIC" => "Unique",
        _ => rarity,
    };
    let header = if matches!(rarity, "Rare" | "Unique") { 2 } else { 1 };
    let mut out = format!("Rarity: {rarity}");
    for _ in 0..header {
        out.push('\n');
        out.push_str(lines.next()?);
    }
    let rest: Vec<&str> = lines.collect();
    if !rest.is_empty() {
        out.push_str("\n--------\n");
        out.push_str(&rest.join("\n"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_scan() {
        assert_eq!(xml_depth("<?xml version=\"1.0\"?><a x=\"<b>\"><!-- <c> --><b/><![CDATA[<d>]]></a>"), 1);
        assert_eq!(xml_depth("<a><b><c></c></b><b/></a>"), 3);
    }

    #[test]
    fn deep_xml_is_refused_without_overflow() {
        let xml = format!("<PathOfBuilding2>{}", "<a>".repeat(100_000));
        let ok = format!("<PathOfBuilding2><Build className=\"Witch\"/>{}{}</PathOfBuilding2>", "<a>".repeat(62), "</a>".repeat(62));
        let (deep, ok) = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || (Build::from_xml(&xml), Build::from_xml(&ok)))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(deep, Err(BuildError::TooDeep));
        assert!(ok.is_ok());
    }

    #[test]
    fn base64_both_alphabets() {
        assert_eq!(base64_decode("-_-_"), base64_decode("+/+/"));
        assert_eq!(base64_decode("aGk=").as_deref(), Some(&b"hi"[..]));
        assert_eq!(base64_decode("a b\nc"), base64_decode("abc"));
        assert_eq!(base64_decode("!!"), None);
    }

    #[test]
    fn clipboard_text_magic_and_unique() {
        assert_eq!(
            clipboard_text("Rarity: MAGIC\nSapphire Ring of the Fox\nItem Level: 5").as_deref(),
            Some("Rarity: Magic\nSapphire Ring of the Fox\n--------\nItem Level: 5")
        );
        assert_eq!(clipboard_text("Rarity: UNIQUE\nX\nY").as_deref(), Some("Rarity: Unique\nX\nY"));
        assert_eq!(clipboard_text("nope"), None);
        assert_eq!(clipboard_text("Rarity: RARE\nonly name"), None);
    }
}

#[cfg(test)]
mod encode_tests {
    #[test]
    fn code_round_trip() {
        for xml in ["<a/>", "<ab/>", "<abc/>", "<PathOfBuilding2>ção</PathOfBuilding2>"] {
            assert_eq!(super::decode_code(&super::encode_code(xml)).unwrap(), xml);
        }
    }
}
