//! The plain definition of the store's lookups, which the table must reproduce.
//! It builds every key of every row and ranks all of them.

use super::store::{
    MONTH_NAMES, MatchRank, compact_upper, derivative_suffix, exchange_rank, expiry_sort_key,
    instrument_kind_rank, iso_month_day, spaces_a_number, split_query, subsequence_span, today_ist,
};
use super::{Instrument, InstrumentStore};
use proptest::prelude::*;
use std::collections::HashMap;

struct Keys {
    symbol: String,
    name: String,
    contract: Option<String>,
    month: Option<String>,
    date: Option<String>,
}

impl Keys {
    fn of(inst: &Instrument) -> Self {
        let symbol = compact_upper(&inst.tradingsymbol);
        let name = compact_upper(&inst.name);
        let suffix = derivative_suffix(inst, &symbol, &name);
        let expiry = suffix.as_deref().and_then(|suffix| {
            let (month, day) = iso_month_day(inst.expiry.as_deref()?)?;
            let month = MONTH_NAMES[usize::from(month) - 1];
            Some((
                format!("{name}{month}{suffix}"),
                format!("{name}{day}{month}{suffix}"),
            ))
        });
        let (month, date) = expiry.unzip();
        Self {
            contract: suffix.map(|suffix| format!("{name}{suffix}")),
            symbol,
            name,
            month,
            date,
        }
    }

    fn rank(&self, needle: &str, spaced_strike: bool) -> Option<MatchRank> {
        if self.symbol == needle {
            return Some(MatchRank::new(0, 0, needle.len()));
        }
        if !spaced_strike && self.symbol.starts_with(needle) {
            return Some(MatchRank::new(1, 0, needle.len()));
        }
        let (semantic, expiry_bearing) = if self.contract.is_some() {
            (
                [self.contract.as_deref(), self.month.as_deref()],
                [Some(&*self.symbol), self.date.as_deref()],
            )
        } else {
            ([Some(&*self.symbol), None], [None, None])
        };
        key_rank(2, needle, &semantic)
            .or_else(|| key_rank(4, needle, &expiry_bearing))
            .or_else(|| key_rank(6, needle, &[Some(&self.name)]))
    }
}

fn key_rank(tier: u8, needle: &str, keys: &[Option<&str>]) -> Option<MatchRank> {
    keys.iter()
        .flatten()
        .filter_map(|key| {
            if let Some(start) = key.find(needle) {
                Some(MatchRank::new(tier, start, needle.len()))
            } else if needle.len() >= 2 {
                subsequence_span(needle, key)
                    .map(|(start, span)| MatchRank::new(tier + 1, start, span))
            } else {
                None
            }
        })
        .min()
}

/// Tokens of the matches, in order. `on` and `contains` are what `resolve` adds.
fn ranked(
    rows: &[(Instrument, Keys)],
    query: &str,
    limit: usize,
    resolve: bool,
    on: Option<&str>,
) -> Vec<u32> {
    let (exchange, needle) = split_query(query);
    if needle.is_empty() {
        return Vec::new();
    }
    let spaced = spaces_a_number(query);
    let today = today_ist();
    let mut hits: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, (inst, keys))| {
            exchange
                .as_deref()
                .is_none_or(|ex| inst.exchange.eq_ignore_ascii_case(ex))
                && on.is_none_or(|ex| inst.exchange.eq_ignore_ascii_case(ex.trim()))
                && (!resolve || keys.symbol.contains(&needle))
        })
        .filter_map(|(row, (inst, keys))| {
            let rank = keys.rank(&needle, spaced)?;
            Some((
                (
                    rank,
                    instrument_kind_rank(&inst.segment, &inst.instrument_type),
                ),
                expiry_sort_key(inst.expiry.as_deref(), &today),
                (
                    exchange_rank(&inst.exchange),
                    inst.tradingsymbol.len(),
                    &inst.tradingsymbol,
                    row,
                ),
                inst.instrument_token,
            ))
        })
        .collect();
    hits.sort();
    if limit > 0 {
        hits.truncate(limit);
    }
    hits.into_iter().map(|(.., token)| token).collect()
}

fn tokens(found: Vec<&Instrument>) -> Vec<u32> {
    found
        .into_iter()
        .map(|inst| inst.instrument_token)
        .collect()
}

fn check(store: &InstrumentStore, rows: &[(Instrument, Keys)], query: &str) {
    for limit in [0, 1, 7, 50] {
        assert_eq!(
            tokens(store.search(query, limit)),
            ranked(rows, query, limit, false, None),
            "search {query:?} limit {limit}"
        );
        for on in [None, Some(" nfo ")] {
            assert_eq!(
                tokens(store.resolve(query, on, limit)),
                ranked(rows, query, limit, true, on),
                "resolve {query:?} on {on:?} limit {limit}"
            );
        }
    }
    let exact = compact_upper(query);
    let expected: Vec<u32> = rows
        .iter()
        .filter(|(_, keys)| keys.symbol == exact)
        .map(|(inst, _)| inst.instrument_token)
        .collect();
    assert_eq!(
        tokens(store.by_exact_symbol(query)),
        expected,
        "exact {query:?}"
    );
}

fn keyed(master: &[Instrument]) -> Vec<(Instrument, Keys)> {
    master
        .iter()
        .map(|inst| (inst.clone(), Keys::of(inst)))
        .collect()
}

/// Few letters, so that random queries often match.
fn arb_instrument() -> impl Strategy<Value = Instrument> {
    let name = prop::sample::select(vec![
        "NIFTY",
        "Nifty 50",
        "BANKNIFTY",
        "GOLD",
        "INFY",
        "infosys ltd",
        "M&M",
        "É-1",
        "",
    ]);
    let kind = prop::sample::select(vec![
        ("EQ", "NSE", "NSE"),
        ("EQ", "NSE", "INDICES"),
        ("CE", "NFO", "NFO-OPT"),
        ("PE", "MCX", "MCX-OPT"),
        ("FUT", "NCO", "NCO-FUT"),
        ("", "BSE", ""),
    ]);
    let expiry = prop::sample::select(vec![
        None,
        Some(""),
        Some("2020-01-30"),
        Some("2099-07-04"),
        Some("2099-12-28"),
        Some("2099-13-01"),
        Some("bad"),
    ]);
    (
        name,
        kind,
        expiry,
        prop::option::of(prop::sample::select(vec![0.0, 97.5, 100.0, 24_400.0])),
        "[ A-Z0-9a-z]{0,4}",
        any::<u32>(),
        prop::option::of(any::<u32>()),
    )
        .prop_map(
            |(name, (kind, exchange, segment), expiry, strike, tail, token, freeze)| Instrument {
                instrument_token: token,
                tradingsymbol: format!("{name}{tail}{kind}"),
                name: name.into(),
                exchange: exchange.into(),
                expiry: expiry.map(Into::into),
                strike,
                tick_size: 0.05,
                lot_size: token % 100,
                instrument_type: kind.into(),
                segment: segment.into(),
                freeze_quantity: freeze,
                max_order_quantity: freeze.map(|value| value / 2),
            },
        )
}

fn same(a: &Instrument, b: &Instrument) -> bool {
    serde_json::to_value(a).unwrap() == serde_json::to_value(b).unwrap()
}

proptest! {
    #[test]
    fn the_table_answers_like_the_plain_definition(
        master in prop::collection::vec(arb_instrument(), 1..40),
        typed in "[ A-Z0-9a-z:&]{0,6}",
        words in prop::sample::subsequence(vec!["nse:", "nifty", "gold", "jul", "4 jul", " 24400", " 97.5", " ce", "fut", "É"], 0..5),
    ) {
        let store = InstrumentStore::new(master.clone());
        let rows = keyed(&master);
        check(&store, &rows, &typed);
        check(&store, &rows, &words.concat());
        for (at, inst) in master.iter().enumerate() {
            check(&store, &rows, &inst.tradingsymbol);
            let last = master.iter().rposition(|other| other.instrument_token == inst.instrument_token);
            if last == Some(at) {
                prop_assert!(same(store.by_token(inst.instrument_token).unwrap(), inst));
            }
        }
        assert_same_names(&store, &master);
        for (a, b) in store.first(store.len()).iter().zip(&master) {
            prop_assert!(same(a, b), "{a:?} {b:?}");
        }
    }
}

/// Option chains start from every row of one name, in master order.
fn assert_same_names(store: &InstrumentStore, master: &[Instrument]) {
    let mut plain: HashMap<String, Vec<u32>> = HashMap::new();
    for inst in master {
        plain
            .entry(inst.name.to_ascii_uppercase())
            .or_default()
            .push(inst.instrument_token);
    }
    for (name, tokens) in plain {
        let found: Vec<u32> = store
            .named(&name)
            .map(|inst| inst.instrument_token)
            .collect();
        assert_eq!(found, tokens, "{name}");
    }
}

/// The same check over the real master, when one is cached on this machine.
#[tokio::test]
#[ignore = "needs a downloaded instrument master; run with --release --ignored"]
async fn the_real_master_answers_like_the_plain_definition() {
    let path = super::cache_path().unwrap();
    let store = super::cache::load_cached(&path).await.unwrap();
    let master = super::cache::read_instruments(&std::fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(store.len(), master.len());
    for inst in &master {
        assert!(
            same(store.by_token(inst.instrument_token).unwrap(), inst),
            "{inst:?}"
        );
    }
    assert_same_names(&store, &master);
    let rows = keyed(&master);
    let mut queries: Vec<String> = [
        "i",
        "in",
        "nifty",
        "nifty 25000 ce",
        "NSE:INFY",
        "gold",
        "zzzzqq",
        "nfo:nifty jan",
        "2 jan 25000",
        "m&m",
        "fut",
        "bank nifty 5",
        "sensex 85000 pe",
        "97.5",
    ]
    .map(String::from)
    .to_vec();
    // Every prefix a user types on the way to real symbols and names from across the master.
    for inst in master.iter().step_by(master.len() / 60) {
        for text in [&inst.tradingsymbol, &inst.name] {
            queries.extend(
                (1..=text.len().min(12))
                    .filter_map(|end| text.get(..end))
                    .map(str::to_lowercase),
            );
        }
    }
    queries.sort();
    queries.dedup();
    let threads = std::thread::available_parallelism().unwrap().get();
    std::thread::scope(|scope| {
        for part in queries.chunks(queries.len().div_ceil(threads)) {
            let (store, rows) = (&store, &rows);
            scope.spawn(move || part.iter().for_each(|query| check(store, rows, query)));
        }
    });
    println!("{} rows and {} queries agree", master.len(), queries.len());
}
