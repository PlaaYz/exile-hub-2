use std::{cell::RefCell, collections::VecDeque, rc::Rc, time::Duration};

use eh2_core::parse_item_text;
use eh2_price_check::{build_query, PriceError, Response, StatIndex, TradeClient, Transport};

const STATS: &str = include_str!("fixtures/stats.json");
const LEAGUE: &str = "Runes of Aldur";
const RING: &str = "Item Class: Rings\r\nRarity: Rare\r\nDoom Loop\r\nRuby Ring\r\n--------\r\nRequires: Level 40\r\n--------\r\nItem Level: 80\r\n--------\r\n+25% to Fire Resistance (implicit)\r\n--------\r\n+70 to maximum Life\r\n+32% to Fire Resistance\r\n12% increased Rarity of Items found (desecrated)\r\nSome mod the index does not know\r\n";

type Log = Rc<RefCell<Vec<(String, Option<String>)>>>;

/// Replays canned responses and logs (url, body) of every request.
struct Fake {
    responses: VecDeque<Response>,
    log: Log,
}

impl Transport for Fake {
    fn request(&mut self, url: &str, user_agent: &str, json_body: Option<&str>) -> Result<Response, PriceError> {
        assert!(user_agent.starts_with("exile-hub-2-test/0.1 (contact: "), "{user_agent}");
        self.log.borrow_mut().push((url.to_owned(), json_body.map(str::to_owned)));
        self.responses.pop_front().ok_or_else(|| PriceError::Network("no canned response".into()))
    }
}

// Header shapes as documented in eh2_core::ratelimit; numbers are typical trade values.
fn search_headers(state: &str) -> Vec<(String, String)> {
    [("X-Rate-Limit-Policy", "trade-search-request-limit"), ("X-Rate-Limit-Rules", "Ip"), ("X-Rate-Limit-Ip", "5:10:60,15:60:300,30:300:1800"), ("X-Rate-Limit-Ip-State", state)]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .to_vec()
}

fn fetch_headers() -> Vec<(String, String)> {
    [("x-rate-limit-policy", "trade-fetch-request-limit"), ("x-rate-limit-rules", "Ip"), ("x-rate-limit-ip", "12:4:10,16:12:300"), ("x-rate-limit-ip-state", "1:4:0,1:12:0")]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .to_vec()
}

fn ok(headers: Vec<(String, String)>, body: String) -> Response {
    Response { status: 200, headers, body }
}

fn ids(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("hash{i:02}")).collect()
}

fn fetch_body(ids: &[String]) -> String {
    let listings: Vec<String> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| match i {
            // the fetch API can return null for a listing that is gone, and listings without a price
            3 => "null".to_owned(),
            4 => format!(r#"{{"id":"{id}","listing":{{"indexed":"2026-12-01T10:00:00Z","account":{{"name":"Exile"}}}},"item":{{}}}}"#),
            _ => format!(r#"{{"id":"{id}","listing":{{"indexed":"2026-12-01T10:00:00Z","price":{{"type":"~price","amount":{},"currency":"exalted"}},"account":{{"name":"Exile"}}}},"item":{{}}}}"#, i + 1),
        })
        .collect();
    format!(r#"{{"result":[{}]}}"#, listings.join(","))
}

fn client(responses: Vec<Response>) -> (TradeClient<Fake>, Log) {
    let log = Log::default();
    let mut c = TradeClient::new(Fake { responses: responses.into(), log: log.clone() }, "exile-hub-2-test/0.1 (contact: test@example.invalid)");
    c.set_stats(StatIndex::from_json(STATS).unwrap());
    (c, log)
}

fn happy_responses() -> Vec<Response> {
    let all = ids(12);
    vec![
        ok(search_headers("1:10:0,1:60:0,1:300:0"), format!(r#"{{"id":"Ab3dEfG","complexity":4,"result":{},"total":340}}"#, serde_json::to_string(&all).unwrap())),
        ok(fetch_headers(), fetch_body(&all[..10])),
        ok(fetch_headers(), fetch_body(&all[10..])),
    ]
}

#[test]
fn stat_index_and_query() {
    let stats = StatIndex::from_json(STATS).unwrap();
    assert!(stats.len() >= 15);
    assert_eq!(stats.match_line("+25% to Fire Resistance (implicit)", false), Some(("implicit.stat_3372524247", 25.0)));
    assert_eq!(stats.match_line("Adds 10 to 20 Physical Damage", true), Some(("explicit.stat_1940865751", 15.0)));
    assert_eq!(stats.match_line("Item Level: 80", false), None);

    let q = serde_json::to_value(build_query(&parse_item_text(RING).unwrap(), &stats)).unwrap();
    assert_eq!(q["query"]["type"], "Ruby Ring");
    assert!(q["query"].get("name").is_none(), "rare names are random, never searched");
    assert_eq!(q["sort"]["price"], "asc");
    let filters = &q["query"]["stats"][0]["filters"];
    assert_eq!(q["query"]["stats"][0]["type"], "and");
    let pairs: Vec<(&str, f64)> = filters.as_array().unwrap().iter().map(|f| (f["id"].as_str().unwrap(), f["value"]["min"].as_f64().unwrap())).collect();
    assert_eq!(
        pairs,
        [("implicit.stat_3372524247", 22.5), ("explicit.stat_3299347043", 63.0), ("explicit.stat_3372524247", 28.8), ("desecrated.stat_3917489142", 10.8)]
    );
}

#[test]
fn unique_searches_by_name() {
    let item = parse_item_text("Item Class: Belts\nRarity: Unique\nMeginord's Girdle\nRawhide Belt\n--------\n+80 to maximum Life").unwrap();
    let q = serde_json::to_value(build_query(&item, &StatIndex::from_json(STATS).unwrap())).unwrap();
    assert_eq!(q["query"]["name"], "Meginord's Girdle");
    assert_eq!(q["query"]["type"], "Rawhide Belt");
    assert_eq!(q["query"]["stats"][0]["filters"].as_array().unwrap().len(), 0);
}

#[test]
fn happy_path_fetches_in_blocks_of_ten() {
    let (mut c, log) = client(happy_responses());
    let r = c.price(LEAGUE, &parse_item_text(RING).unwrap()).unwrap();
    assert_eq!(r.total, 340);
    assert_eq!(r.url, "https://www.pathofexile.com/trade2/search/poe2/Runes%20of%20Aldur/Ab3dEfG");
    // 10 + 2 listings, minus the null one and the unpriced one in the first block
    assert_eq!(r.prices.len(), 10);
    assert_eq!((r.prices[0].amount, r.prices[0].currency.as_str()), (1.0, "exalted"));

    let log = log.borrow();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].0, "https://www.pathofexile.com/api/trade2/search/poe2/Runes%20of%20Aldur");
    assert!(log[0].1.as_deref().unwrap().contains("explicit.stat_3299347043"));
    assert_eq!(log[1].0, format!("https://www.pathofexile.com/api/trade2/fetch/{}?query=Ab3dEfG", ids(10).join(",")));
    assert_eq!(log[1].1, None);
    assert_eq!(log[2].0, "https://www.pathofexile.com/api/trade2/fetch/hash10,hash11?query=Ab3dEfG");
}

#[test]
fn second_call_comes_from_cache() {
    let (mut c, log) = client(happy_responses());
    let item = parse_item_text(RING).unwrap();
    let first = c.price(LEAGUE, &item).unwrap();
    assert_eq!(c.price(LEAGUE, &item).unwrap(), first);
    assert_eq!(log.borrow().len(), 3, "no new request");
}

#[test]
fn rate_limit_returns_wait_and_never_retries() {
    let mut headers = search_headers("6:10:60,6:60:0,6:300:0");
    headers.push(("Retry-After".into(), "60".into()));
    let (mut c, log) = client(vec![Response { status: 429, headers, body: r#"{"error":{"code":3,"message":"Rate limit exceeded"}}"#.into() }]);
    let item = parse_item_text(RING).unwrap();

    let Err(PriceError::RateLimited { wait }) = c.price(LEAGUE, &item) else { panic!("expected RateLimited") };
    assert!(wait > Duration::from_secs(55) && wait <= Duration::from_secs(60), "{wait:?}");
    // the gate now blocks before sending anything
    assert!(matches!(c.price(LEAGUE, &item), Err(PriceError::RateLimited { .. })));
    assert_eq!(log.borrow().len(), 1);
}

#[test]
fn search_gate_blocks_when_state_is_full() {
    // server says 5 of 5 hits used in the 10 s window: the next search must wait, without a request
    let mut full = happy_responses();
    full[0].headers = search_headers("5:10:0,5:60:0,5:300:0");
    let (mut c, log) = client(full);
    c.price(LEAGUE, &parse_item_text(RING).unwrap()).unwrap();
    let other = parse_item_text("Item Class: Rings\nRarity: Rare\nX\nIron Ring\n--------\n+70 to maximum Life").unwrap();
    let Err(PriceError::RateLimited { wait }) = c.price(LEAGUE, &other) else { panic!("expected RateLimited") };
    assert!(wait > Duration::from_secs(5) && wait <= Duration::from_secs(10), "{wait:?}");
    assert_eq!(log.borrow().len(), 3);
}

#[test]
fn bad_json_is_an_error() {
    let (mut c, _) = client(vec![ok(search_headers("1:10:0,1:60:0,1:300:0"), "<html>Cloudflare</html>".into())]);
    assert!(matches!(c.price(LEAGUE, &parse_item_text(RING).unwrap()), Err(PriceError::Json(_))));
    assert!(matches!(StatIndex::from_json("{\"result\":5}"), Err(PriceError::Json(_))));
}

#[test]
fn http_error_keeps_status() {
    let (mut c, _) = client(vec![Response { status: 400, headers: search_headers("1:10:0,1:60:0,1:300:0"), body: r#"{"error":{"code":2,"message":"Invalid query"}}"#.into() }]);
    let Err(PriceError::Http { status, body }) = c.price(LEAGUE, &parse_item_text(RING).unwrap()) else { panic!() };
    assert_eq!(status, 400);
    assert!(body.contains("Invalid query"));
}

#[test]
fn local_mods_on_weapons_and_armour_only() {
    let stats = StatIndex::from_json(STATS).unwrap();
    let id = |text: &str| {
        let q = serde_json::to_value(build_query(&parse_item_text(text).unwrap(), &stats)).unwrap();
        q["query"]["stats"][0]["filters"][0]["id"].as_str().unwrap().to_owned()
    };
    // real ids: "# to Armour (Local)" = stat_3484657501, "# to Armour" = stat_809229260
    assert_eq!(id("Item Class: Body Armours\nRarity: Rare\nX\nFull Plate\n--------\n+50 to Armour"), "explicit.stat_3484657501");
    assert_eq!(id("Item Class: Rings\nRarity: Rare\nX\nIron Ring\n--------\n+50 to Armour"), "explicit.stat_809229260");
    // no local variant: falls back to the plain text
    assert_eq!(id("Item Class: Body Armours\nRarity: Rare\nX\nFull Plate\n--------\n+70 to maximum Life"), "explicit.stat_3299347043");
}

#[test]
fn nothing_to_search_on_is_refused_without_a_request() {
    let magic = parse_item_text("Item Class: Rings\nRarity: Magic\nIron Ring of the Unknown\n--------\nSome mod the index does not know").unwrap();
    let (mut c, log) = client(happy_responses());
    assert_eq!(c.price(LEAGUE, &magic), Err(PriceError::NoCriteria));
    assert_eq!(PriceError::NoCriteria.to_string(), "nenhum mod reconhecido neste item");
    // stats never loaded: a magic item has nothing either
    let log2 = Log::default();
    let mut bare = TradeClient::new(Fake { responses: happy_responses().into(), log: log2.clone() }, "exile-hub-2-test/0.1 (contact: test@example.invalid)");
    let known = parse_item_text("Item Class: Rings\nRarity: Magic\nIron Ring of Life\n--------\n+70 to maximum Life").unwrap();
    assert_eq!(bare.price(LEAGUE, &known), Err(PriceError::NoCriteria));
    assert_eq!((log.borrow().len(), log2.borrow().len()), (0, 0));
}

#[test]
fn failed_fetch_keeps_the_search() {
    let mut responses = happy_responses();
    responses.insert(1, Response { status: 503, headers: fetch_headers(), body: "busy".into() });
    let (mut c, log) = client(responses);
    let item = parse_item_text(RING).unwrap();
    assert!(matches!(c.price(LEAGUE, &item), Err(PriceError::Http { status: 503, .. })));
    let r = c.price(LEAGUE, &item).unwrap();
    assert_eq!(r.total, 340);
    let log = log.borrow();
    assert_eq!(log.len(), 4);
    assert_eq!(log.iter().filter(|(url, _)| url.contains("/search/")).count(), 1, "one search only");
}

#[test]
fn bare_429_blocks_the_gate() {
    let (mut c, log) = client(vec![Response { status: 429, headers: Vec::new(), body: String::new() }]);
    let item = parse_item_text(RING).unwrap();
    let Err(PriceError::RateLimited { wait }) = c.price(LEAGUE, &item) else { panic!("expected RateLimited") };
    assert_eq!(wait, Duration::from_secs(10));
    assert!(matches!(c.price(LEAGUE, &item), Err(PriceError::RateLimited { .. })));
    assert_eq!(log.borrow().len(), 1);
}

#[test]
fn new_user_agent_keeps_gates_and_cache() {
    let mut responses = happy_responses();
    responses.push(Response { status: 429, headers: Vec::new(), body: String::new() });
    let (mut c, log) = client(responses);
    let item = parse_item_text(RING).unwrap();
    let cached = c.price(LEAGUE, &item).unwrap();
    let other = parse_item_text("Item Class: Rings\nRarity: Rare\nX\nIron Ring\n--------\n+70 to maximum Life").unwrap();
    assert!(matches!(c.price(LEAGUE, &other), Err(PriceError::RateLimited { .. })));

    c.set_user_agent("exile-hub-2-test/0.1 (contact: other@example.invalid)");
    assert!(matches!(c.price(LEAGUE, &other), Err(PriceError::RateLimited { .. })));
    assert_eq!(c.price(LEAGUE, &item).unwrap(), cached);
    assert_eq!(log.borrow().len(), 4, "3 for the first price, 1 for the 429, none after");
}
