//! Price check on the PoE 2 trade site (trade2 API): item text -> search -> fetch -> prices.
//! Every request goes through a `RateGate`; when a gate says wait we return `RateLimited` at once
//! (no sleeping, no retry, no polling). Results are cached per (league, query).
use std::{
    collections::HashMap,
    fmt,
    time::{Duration, Instant},
};

use eh2_core::{ItemText, RateGate, Rarity};
use serde::{Deserialize, Serialize};

const SITE: &str = "https://www.pathofexile.com";
/// Filter minimum = item value × this, so near-identical items also show up.
const MIN_FACTOR: f64 = 0.9;
/// GGG's fetch endpoint takes at most 10 ids per call.
const FETCH_BLOCK: usize = 10;
/// Listings fetched per search (2 fetch calls).
const LISTINGS: usize = 20;
const CACHE_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, PartialEq)]
pub enum PriceError {
    /// A gate (or the server, via 429/Retry-After) says wait this long before the next request.
    RateLimited { wait: Duration },
    Http { status: u16, body: String },
    Network(String),
    Json(String),
}

impl fmt::Display for PriceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RateLimited { wait } => write!(f, "limite da trade: espere {} s", wait.as_secs().max(1)),
            Self::Http { status, .. } => write!(f, "a trade respondeu HTTP {status}"),
            Self::Network(e) => write!(f, "erro de rede: {e}"),
            Self::Json(e) => write!(f, "resposta inesperada da trade: {e}"),
        }
    }
}

impl std::error::Error for PriceError {}

// ---------- stats index ----------

/// Trade stats (`/api/trade2/data/stats`) keyed by (group, text with `#`), e.g. ("implicit", "#% to Fire Resistance").
#[derive(Debug, Default, Clone)]
pub struct StatIndex(HashMap<(String, String), String>);

impl StatIndex {
    pub fn from_json(json: &str) -> Result<Self, PriceError> {
        #[derive(Deserialize)]
        struct Data {
            result: Vec<Group>,
        }
        #[derive(Deserialize)]
        struct Group {
            id: String,
            entries: Vec<Entry>,
        }
        #[derive(Deserialize)]
        struct Entry {
            id: String,
            text: String,
        }
        let data: Data = serde_json::from_str(json).map_err(|e| PriceError::Json(e.to_string()))?;
        let mut map = HashMap::new();
        for g in data.result {
            for e in g.entries {
                // a few texts have two ids (e.g. "# to Spirit"): keep the first, like the site's own list order
                map.entry((g.id.clone(), e.text)).or_insert(e.id);
            }
        }
        Ok(Self(map))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// A clipboard mod line -> (stat id, item value). None when it is not a known stat.
    pub fn match_line(&self, line: &str) -> Option<(&str, f64)> {
        let (group, text) = mod_group(line);
        let (template, values) = template(text);
        let id = self.0.get(&(group.to_owned(), template))?;
        // "Adds 10 to 20" is filtered on the average of its numbers, like the trade site does
        let value = values.iter().sum::<f64>() / values.len().max(1) as f64;
        Some((id, value))
    }
}

/// Splits the clipboard suffix off a mod line and names its trade stat group.
// UNVERIFIED: suffixes come from Exiled Exchange 2 (parser/advanced-mod-desc.ts); confirm by copying items in game,
// also with the client in pt-BR (EE2 suggests the suffixes stay in English).
fn mod_group(line: &str) -> (&str, &str) {
    const SUFFIXES: [(&str, &str); 6] = [
        (" (implicit)", "implicit"),
        (" (rune)", "rune"),
        (" (enchant)", "enchant"),
        (" (crafted)", "crafted"),
        (" (fractured)", "fractured"),
        (" (desecrated)", "desecrated"),
    ];
    SUFFIXES.iter().find_map(|(s, g)| line.strip_suffix(s).map(|t| (*g, t))).unwrap_or(("explicit", line))
}

/// "+25% to Fire Resistance" -> ("#% to Fire Resistance", [25]). The sign goes into `#`, as in the trade texts.
fn template(text: &str) -> (String, Vec<f64>) {
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut values, mut i) = (String::new(), Vec::new(), 0);
    while i < chars.len() {
        let signed = matches!(chars[i], '+' | '-') && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if !(signed || chars[i].is_ascii_digit()) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        i += usize::from(signed);
        while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))) {
            i += 1;
        }
        let number: String = chars[start..i].iter().filter(|c| **c != '+').collect();
        values.extend(number.parse::<f64>().ok());
        out.push('#');
    }
    (out, values)
}

// ---------- query ----------

/// Body of `POST /api/trade2/search/poe2/{league}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchQuery {
    pub query: Query,
    pub sort: Sort,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Query {
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    pub stats: Vec<StatGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub option: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatGroup {
    #[serde(rename = "type")]
    pub kind: String,
    pub filters: Vec<StatFilter>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatFilter {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<MinMax>,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MinMax {
    pub min: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sort {
    pub price: String,
}

/// Uniques: name + base. Rares: base + every known mod. Magic: mods only (the base line carries affix names).
pub fn build_query(item: &ItemText, stats: &StatIndex) -> SearchQuery {
    let unique = item.rarity == Rarity::Unique;
    let filters = if unique {
        Vec::new()
    } else {
        item.sections
            .iter()
            .flatten()
            .filter_map(|line| stats.match_line(line))
            .map(|(id, v)| StatFilter {
                id: id.to_owned(),
                // shortcut: negative values get no minimum; add a max filter if negative mods ever matter
                value: (v > 0.0).then(|| MinMax { min: (v * MIN_FACTOR * 10.0).floor() / 10.0 }),
                disabled: false,
            })
            .collect()
    };
    SearchQuery {
        query: Query {
            // UNVERIFIED: "securable" (instant buyout) is Exiled Exchange 2's default (filters/create-item-filters.ts); confirm on the trade site
            status: Status { option: "securable".into() },
            name: if unique { item.name.clone() } else { None },
            base: (item.rarity != Rarity::Magic).then(|| item.base.clone()),
            stats: vec![StatGroup { kind: "and".into(), filters }],
        },
        sort: Sort { price: "asc".into() },
    }
}

// ---------- HTTP ----------

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    fn header(&self, name: &str) -> Option<String> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
    }
}

pub trait Transport {
    /// `json_body: None` = GET, `Some` = POST with `Content-Type: application/json`.
    /// Non-2xx statuses are a `Response`, not an error: the rate limit headers matter on 429.
    fn request(&mut self, url: &str, user_agent: &str, json_body: Option<&str>) -> Result<Response, PriceError>;
}

pub struct UreqTransport(ureq::Agent);

impl Default for UreqTransport {
    fn default() -> Self {
        Self(ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build())
    }
}

impl Transport for UreqTransport {
    fn request(&mut self, url: &str, user_agent: &str, json_body: Option<&str>) -> Result<Response, PriceError> {
        let result = match json_body {
            Some(body) => self.0.post(url).set("User-Agent", user_agent).set("Content-Type", "application/json").send_string(body),
            None => self.0.get(url).set("User-Agent", user_agent).call(),
        };
        let resp = match result {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(e) => return Err(PriceError::Network(e.to_string())),
        };
        let status = resp.status();
        let headers = resp.headers_names().into_iter().filter_map(|n| resp.header(&n).map(|v| (n.clone(), v.to_owned()))).collect();
        let body = resp.into_string().map_err(|e| PriceError::Network(e.to_string()))?;
        Ok(Response { status, headers, body })
    }
}

// ---------- client ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub amount: f64,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PriceResult {
    /// Cheapest first, listings without a price left out.
    pub prices: Vec<Price>,
    pub total: u64,
    /// The same search on the trade site.
    pub url: String,
}

pub struct TradeClient<T: Transport> {
    transport: T,
    user_agent: String,
    stats: StatIndex,
    search_gate: RateGate,
    fetch_gate: RateGate,
    cache: HashMap<(String, String), (Instant, PriceResult)>,
}

impl<T: Transport> TradeClient<T> {
    /// `user_agent` must carry app name, version and contact (GGG requirement); the app provides it.
    pub fn new(transport: T, user_agent: impl Into<String>) -> Self {
        Self {
            transport,
            user_agent: user_agent.into(),
            stats: StatIndex::default(),
            search_gate: RateGate::new(),
            fetch_gate: RateGate::new(),
            cache: HashMap::new(),
        }
    }

    /// The app downloads `/api/trade2/data/stats` and hands it over; without it searches carry no mod filters.
    pub fn set_stats(&mut self, stats: StatIndex) {
        self.stats = stats;
    }

    pub fn price(&mut self, league: &str, item: &ItemText) -> Result<PriceResult, PriceError> {
        let query = serde_json::to_string(&build_query(item, &self.stats)).map_err(|e| PriceError::Json(e.to_string()))?;
        let key = (league.to_owned(), query);
        if let Some((at, hit)) = self.cache.get(&key)
            && at.elapsed() < CACHE_TTL
        {
            return Ok(hit.clone());
        }
        let league_path = encode(league);

        #[derive(Deserialize)]
        struct Search {
            id: String,
            result: Vec<String>,
            total: u64,
        }
        // UNVERIFIED: the "poe2/" path segment is from SPEC 4.5; Exiled Exchange 2 builds it from its league id. Confirm in the site's network tab.
        let url = format!("{SITE}/api/trade2/search/poe2/{league_path}");
        let resp = send(&mut self.transport, &mut self.search_gate, &url, &self.user_agent, Some(&key.1))?;
        let search: Search = serde_json::from_str(&resp).map_err(|e| PriceError::Json(e.to_string()))?;

        #[derive(Deserialize)]
        struct Fetch {
            result: Vec<Option<Listing>>,
        }
        #[derive(Deserialize)]
        struct Listing {
            listing: Inner,
        }
        #[derive(Deserialize)]
        struct Inner {
            price: Option<Price>,
        }
        let mut prices = Vec::new();
        let mut complete = true;
        for block in search.result.iter().take(LISTINGS).collect::<Vec<_>>().chunks(FETCH_BLOCK) {
            let ids = block.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(",");
            let url = format!("{SITE}/api/trade2/fetch/{ids}?query={}", encode(&search.id));
            let body = match send(&mut self.transport, &mut self.fetch_gate, &url, &self.user_agent, None) {
                Ok(b) => b,
                // the search hit is already spent: show what we have instead of throwing it away
                Err(PriceError::RateLimited { .. }) if !prices.is_empty() => {
                    complete = false;
                    break;
                }
                Err(e) => return Err(e),
            };
            let fetch: Fetch = serde_json::from_str(&body).map_err(|e| PriceError::Json(e.to_string()))?;
            prices.extend(fetch.result.into_iter().flatten().filter_map(|l| l.listing.price));
        }

        let result = PriceResult { prices, total: search.total, url: format!("{SITE}/trade2/search/poe2/{league_path}/{}", encode(&search.id)) };
        if complete {
            self.cache.retain(|_, (at, _)| at.elapsed() < CACHE_TTL);
            self.cache.insert(key, (Instant::now(), result.clone()));
        }
        Ok(result)
    }
}

/// One request through `gate`: wait check, record, send, learn headers. Returns the 2xx body.
fn send<T: Transport>(transport: &mut T, gate: &mut RateGate, url: &str, ua: &str, body: Option<&str>) -> Result<String, PriceError> {
    let wait = gate.wait(Instant::now());
    if !wait.is_zero() {
        return Err(PriceError::RateLimited { wait });
    }
    gate.record_request(Instant::now());
    let resp = transport.request(url, ua, body)?;
    let now = Instant::now();
    gate.update(|name| resp.header(name), now);
    match resp.status {
        200..=299 => Ok(resp.body),
        // no Retry-After learned: still never retry on our own, tell the app to wait a bit
        429 => Err(PriceError::RateLimited { wait: gate.wait(now).max(Duration::from_secs(1)) }),
        status => Err(PriceError::Http { status, body: resp.body.chars().take(300).collect() }),
    }
}

/// Percent-encodes a path segment ("Runes of Aldur" -> "Runes%20of%20Aldur").
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        assert_eq!(template("+25% to Fire Resistance"), ("#% to Fire Resistance".into(), vec![25.0]));
        assert_eq!(template("Adds 10 to 21 Physical Damage"), ("Adds # to # Physical Damage".into(), vec![10.0, 21.0]));
        assert_eq!(template("-1.5 to x"), ("# to x".into(), vec![-1.5]));
        assert_eq!(template("Non-Channelling 3."), ("Non-Channelling #.".into(), vec![3.0]));
    }

    #[test]
    fn encodes_league() {
        assert_eq!(encode("HC Runes of Aldur"), "HC%20Runes%20of%20Aldur");
    }
}
