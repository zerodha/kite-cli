use super::IST_OFFSET_SECS;
use super::table::{Col, Table, letters};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::SystemTime;

/// The instrument master fields used by the CLI. The full payload stays in the cache.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instrument {
    pub instrument_token: u32,
    pub tradingsymbol: String,
    pub name: String,
    pub exchange: String,
    /// The instruments master spells this key `expiry_date`; the alias accepts
    /// it on input (without which serde leaves this `None`, breaking option
    /// expiry grouping and the search modal's expiry column) while keeping our
    /// serialized output field named `expiry` for CLI JSON consumers.
    #[serde(alias = "expiry_date")]
    pub expiry: Option<String>,
    pub strike: Option<f64>,
    pub tick_size: f64,
    pub lot_size: u32,
    pub instrument_type: String,
    pub segment: String,
    pub freeze_quantity: Option<u32>,
    pub max_order_quantity: Option<u32>,
}

impl Instrument {
    #[must_use]
    pub fn label(&self) -> String {
        format!("{}:{}", self.exchange, self.tradingsymbol)
    }

    /// Whether this row is a spot index rather than a tradable instrument.
    /// The master reports indices with `instrument_type: "EQ"` (NIFTY 50,
    /// SENSEX, NIFTY BANK …); the `INDICES` segment is the only thing that
    /// distinguishes them from cash equities.
    #[must_use]
    pub fn is_index(&self) -> bool {
        self.segment.eq_ignore_ascii_case("INDICES")
    }

    /// Instrument type for display. Mirrors `instrument_type` except for
    /// indices, which would otherwise be mislabelled `EQ`.
    #[must_use]
    pub fn display_type(&self) -> &str {
        if self.is_index() {
            "INDEX"
        } else {
            &self.instrument_type
        }
    }
}

/// What a search matches for one instrument, before any text is joined. A
/// derivative also matches three aliases: its name with the suffix (`NIFTY` +
/// `25000CE`), and with the expiry's month or day and month between the two.
pub(super) struct SearchParts {
    pub symbol: String,
    pub name: String,
    /// The strike and type of an option, or `FUT`.
    pub suffix: Option<String>,
    /// The expiry as `month * 100 + day`, or 0 without expiry aliases.
    pub month_day: u32,
    /// Every letter in the symbol, name and aliases.
    pub letters: u64,
}

pub(super) fn search_parts(inst: &Instrument) -> SearchParts {
    let symbol = compact_upper(&inst.tradingsymbol);
    let name = compact_upper(&inst.name);
    let suffix = derivative_suffix(inst, &symbol, &name);
    let expiry = suffix
        .as_ref()
        .and_then(|_| iso_month_day(inst.expiry.as_deref()?));
    let mut all = letters(&symbol) | letters(&name);
    if let Some(suffix) = &suffix {
        all |= letters(suffix);
    }
    if let Some((month, day)) = expiry {
        all |= letters(MONTH_NAMES[usize::from(month) - 1]) | letters(&day.to_string());
    }
    SearchParts {
        symbol,
        name,
        suffix,
        month_day: expiry.map_or(0, |(month, day)| u32::from(month) * 100 + u32::from(day)),
        letters: all,
    }
}

/// Uppercase `text` with every whitespace character removed.
pub(super) fn compact_upper(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub(super) const MONTH_NAMES: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

pub(super) fn derivative_suffix(
    inst: &Instrument,
    compact_symbol: &str,
    compact_name: &str,
) -> Option<String> {
    if compact_name.is_empty() || !compact_symbol.starts_with(compact_name) {
        return None;
    }
    match inst.instrument_type.as_str() {
        "CE" | "PE" => Some(format!("{}{typ}", inst.strike?, typ = inst.instrument_type)),
        "FUT" => Some("FUT".to_string()),
        _ => None,
    }
}

pub(super) fn iso_month_day(expiry: &str) -> Option<(u8, u8)> {
    if !is_iso_date(expiry) {
        return None;
    }
    let bytes = expiry.as_bytes();
    let month = bytes[5].wrapping_sub(b'0') * 10 + bytes[6].wrapping_sub(b'0');
    let day = bytes[8].wrapping_sub(b'0') * 10 + bytes[9].wrapping_sub(b'0');
    (1..=12)
        .contains(&month)
        .then_some((month, day))
        .filter(|(_, day)| (1..=31).contains(day))
}

/// Order matches by quality, then start offset, then span.
/// Comparing the start first keeps the typed underlying ahead of a substring
/// in another underlying whose expiry digits give it a shorter fuzzy span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct MatchRank {
    tier: u8,
    start: usize,
    span: usize,
}

impl MatchRank {
    pub(super) const fn new(tier: u8, start: usize, span: usize) -> Self {
        Self { tier, start, span }
    }
}

pub struct InstrumentStore {
    table: Table,
    /// Rows handed out so far. Most commands need a handful of the 130,000.
    rows: Box<[OnceLock<Box<Instrument>>]>,
}

impl std::fmt::Debug for InstrumentStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstrumentStore")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

impl InstrumentStore {
    #[must_use]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers hand over the parsed master"
    )]
    pub fn new(instruments: Vec<Instrument>) -> Self {
        Self::from_table(Table::build(&instruments))
    }

    pub(super) fn from_table(table: Table) -> Self {
        let rows = (0..table.len()).map(|_| OnceLock::new()).collect();
        Self { table, rows }
    }

    pub(super) fn table_mut(&mut self) -> &mut Table {
        &mut self.table
    }

    fn row(&self, row: usize) -> &Instrument {
        self.rows[row].get_or_init(|| Box::new(self.table.instrument(row)))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.table.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn by_token(&self, token: u32) -> Option<&Instrument> {
        self.table.by_token(token).map(|row| self.row(row))
    }

    /// The first `count` instruments, in master order.
    #[must_use]
    pub fn first(&self, count: usize) -> Vec<Instrument> {
        (0..count.min(self.len()))
            .map(|row| self.table.instrument(row))
            .collect()
    }

    /// Every instrument whose `name` matches, ignoring case, in master order.
    pub(super) fn named(&self, name: &str) -> impl Iterator<Item = &Instrument> {
        // Contracts on one underlying sit together, so most rows repeat the last name.
        let mut last = (u32::MAX, false);
        (0..self.len())
            .filter(move |&row| {
                let id = self.table.get(Col::Name, row);
                if id != last.0 {
                    last = (
                        id,
                        self.table.text(Col::Name, row).eq_ignore_ascii_case(name),
                    );
                }
                last.1
            })
            .map(|row| self.row(row))
    }

    #[must_use]
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Instrument> {
        self.ranked_matches(query, limit, |_, _| true)
    }

    fn ranked_matches(
        &self,
        query: &str,
        limit: usize,
        include: impl Fn(usize, &str) -> bool,
    ) -> Vec<&Instrument> {
        let (exchange, needle) = split_query(query);
        if needle.is_empty() {
            return Vec::new();
        }
        let needle = needle.as_str();
        let spaced_strike = spaces_a_number(query);

        let table = &self.table;
        let mut left: Vec<usize> = table
            .rows_with(letters(needle))
            .filter(|&row| {
                exchange
                    .as_deref()
                    .is_none_or(|ex| table.text(Col::Exchange, row).eq_ignore_ascii_case(ex))
                    && include(row, needle)
            })
            .collect();
        let mut scored: Vec<(MatchRank, usize)> = Vec::new();
        let mut matcher = Matcher::new(table, needle, spaced_strike);
        for stage in Stage::ALL {
            left.retain(|&row| match matcher.rank(stage, row) {
                Some(rank) => {
                    scored.push((rank, row));
                    false
                }
                None => true,
            });
            // Every later stage ranks below this one, so it cannot enter the results.
            if limit > 0 && scored.len() >= limit {
                break;
            }
        }

        let today = today_ist();
        let mut sorted: Vec<_> = scored
            .into_iter()
            .map(|(rank, row)| {
                let symbol = table.text(Col::Symbol, row);
                (
                    rank,
                    instrument_kind_rank(table.text(Col::Segment, row), table.text(Col::Kind, row)),
                    expiry_sort_key(table.optional(Col::Expiry, row), &today),
                    exchange_rank(table.text(Col::Exchange, row)),
                    symbol.len(),
                    symbol,
                    row,
                )
            })
            .collect();
        if limit > 0 && limit < sorted.len() {
            sorted.select_nth_unstable(limit);
            sorted.truncate(limit);
        }
        sorted.sort_unstable();
        sorted.into_iter().map(|(.., row)| self.row(row)).collect()
    }

    /// All exact symbol matches, ignoring case and whitespace, without a limit.
    /// Alerts identify instruments by exchange and symbol, so exact lookup must
    /// not depend on a row surviving the fuzzy search limit.
    #[must_use]
    pub fn by_exact_symbol(&self, symbol: &str) -> Vec<&Instrument> {
        let needle = compact_upper(symbol);
        self.table
            .rows_with(letters(&needle))
            .filter(|&row| self.table.text(Col::SymbolKey, row) == needle)
            .map(|row| self.row(row))
            .collect()
    }

    /// Instruments with `symbol` anywhere in their trading symbol, best match first.
    #[must_use]
    pub fn resolve(&self, symbol: &str, exchange: Option<&str>, limit: usize) -> Vec<&Instrument> {
        self.resolve_by(symbol, exchange, limit, |key, needle| key.contains(needle))
    }

    /// As [`Self::resolve`], but only instruments whose whole trading symbol is `symbol`.
    #[must_use]
    pub fn resolve_exact(
        &self,
        symbol: &str,
        exchange: Option<&str>,
        limit: usize,
    ) -> Vec<&Instrument> {
        self.resolve_by(symbol, exchange, limit, |key, needle| key == needle)
    }

    fn resolve_by(
        &self,
        symbol: &str,
        exchange: Option<&str>,
        limit: usize,
        matches: impl Fn(&str, &str) -> bool,
    ) -> Vec<&Instrument> {
        let exchange = exchange.map(str::trim);
        self.ranked_matches(symbol, limit, |row, needle| {
            exchange.is_none_or(|ex| self.table.text(Col::Exchange, row).eq_ignore_ascii_case(ex))
                && matches(self.table.text(Col::SymbolKey, row), needle)
        })
    }
}

/// The ways a query can match, best first. A row takes the first that applies,
/// and every rank from one stage sorts before every rank from the next.
#[derive(Clone, Copy)]
enum Stage {
    /// The whole symbol, or its start.
    Symbol,
    /// Inside the symbol, or a derivative's name with its strike or month.
    Contract,
    ContractLetters,
    /// Inside a derivative's symbol, or its name with the day and month.
    Expiry,
    ExpiryLetters,
    Name,
    NameLetters,
}

impl Stage {
    const ALL: [Self; 7] = [
        Self::Symbol,
        Self::Contract,
        Self::ContractLetters,
        Self::Expiry,
        Self::ExpiryLetters,
        Self::Name,
        Self::NameLetters,
    ];
}

struct Matcher<'a> {
    table: &'a Table,
    needle: &'a str,
    spaced_strike: bool,
    /// Holds each alias while it is matched.
    alias: String,
}

impl<'a> Matcher<'a> {
    fn new(table: &'a Table, needle: &'a str, spaced_strike: bool) -> Self {
        Self {
            table,
            needle,
            spaced_strike,
            alias: String::new(),
        }
    }

    fn rank(&mut self, stage: Stage, row: usize) -> Option<MatchRank> {
        let (table, needle) = (self.table, self.needle);
        let symbol = table.text(Col::SymbolKey, row);
        let suffix = table.optional(Col::Suffix, row);
        let name = || table.text(Col::NameKey, row);
        let month_day = match table.get(Col::MonthDay, row) {
            0 => None,
            packed => Some((MONTH_NAMES[packed as usize / 100 - 1], packed % 100)),
        };
        let find: fn(u8, &str, &str) -> Option<MatchRank> = match stage {
            Stage::ContractLetters | Stage::ExpiryLetters | Stage::NameLetters => find_letters,
            _ => find_whole,
        };
        let tier = stage as u8 + 1;
        match (stage, suffix) {
            (Stage::Symbol, _) if symbol == needle => Some(MatchRank::new(0, 0, needle.len())),
            (Stage::Symbol, _) => (!self.spaced_strike && symbol.starts_with(needle))
                .then(|| MatchRank::new(1, 0, needle.len())),
            (Stage::Name | Stage::NameLetters, _) => find(tier, needle, name()),
            (Stage::Contract | Stage::ContractLetters, None) => find(tier, needle, symbol),
            (Stage::Expiry | Stage::ExpiryLetters, None) => None,
            (Stage::Contract | Stage::ContractLetters, Some(suffix)) => {
                let contract = find(tier, needle, self.join(name(), None, "", suffix));
                let month = month_day.and_then(|(month, _)| {
                    find(tier, needle, self.join(name(), None, month, suffix))
                });
                best(contract, month)
            }
            (_, Some(suffix)) => {
                let date = month_day.and_then(|(month, day)| {
                    find(tier, needle, self.join(name(), Some(day), month, suffix))
                });
                best(find(tier, needle, symbol), date)
            }
        }
    }

    fn join(&mut self, name: &str, day: Option<u32>, month: &str, suffix: &str) -> &str {
        self.alias.clear();
        self.alias.push_str(name);
        if let Some(day) = day {
            if day >= 10 {
                self.alias.extend(char::from_digit(day / 10, 10));
            }
            self.alias.extend(char::from_digit(day % 10, 10));
        }
        self.alias.push_str(month);
        self.alias.push_str(suffix);
        &self.alias
    }
}

fn best(a: Option<MatchRank>, b: Option<MatchRank>) -> Option<MatchRank> {
    a.into_iter().chain(b).min()
}

fn find_whole(tier: u8, needle: &str, key: &str) -> Option<MatchRank> {
    key.find(needle)
        .map(|start| MatchRank::new(tier, start, needle.len()))
}

fn find_letters(tier: u8, needle: &str, key: &str) -> Option<MatchRank> {
    if needle.len() < 2 {
        return None;
    }
    subsequence_span(needle, key).map(|(start, span)| MatchRank::new(tier, start, span))
}

/// Return one stable ordering key for an expiry, nearest first.
///
/// The daily master normally contains only live derivatives, but test fixtures,
/// stale caches, and a session that crosses midnight can include a past row.
/// Put the nearest expiry on or after today first, then past expiries,
/// malformed values, and absent expiries. A key is required instead of a
/// pairwise fallback because valid, past, and malformed rows can be mixed.
pub(super) fn expiry_sort_key<'a>(expiry: Option<&'a str>, today: &str) -> (u8, &'a str) {
    match expiry {
        Some(expiry) if is_iso_date(expiry) => (u8::from(expiry < today), expiry),
        Some(expiry) => (2, expiry),
        None => (3, ""),
    }
}

fn is_iso_date(value: &str) -> bool {
    value.len() == 10
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value
            .bytes()
            .enumerate()
            .all(|(idx, byte)| matches!(idx, 4 | 7) || byte.is_ascii_digit())
}

/// Today's date in IST as an ISO string.
pub(super) fn today_ist() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let days = (now + IST_OFFSET_SECS) / 86_400;
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}")
}

/// Split a query into its optional `EXCHANGE:` prefix and the compacted needle.
/// Compacting both halves ignores whitespace around the exchange separator.
pub(super) fn split_query(query: &str) -> (Option<String>, String) {
    let query = query.trim();
    match query.split_once(':') {
        Some((exchange, rest)) if !rest.trim().is_empty() => {
            (Some(compact_upper(exchange)), compact_upper(rest))
        }
        _ => (None, compact_upper(query)),
    }
}

pub(super) fn spaces_a_number(query: &str) -> bool {
    let words = query.split_whitespace();
    words.clone().zip(words.skip(1)).any(|(prev, next)| {
        prev.ends_with(|c: char| c.is_ascii_alphabetic())
            && next.starts_with(|c: char| c.is_ascii_digit())
    })
}

/// Rank instruments by kind so a broad underlying search surfaces the spot
/// index, cash, and futures before the option strikes. Indices are spelled
/// `instrument_type: "EQ"` in the master and are only told apart by their
/// `INDICES` segment, so `NSE:NIFTY 50` outranks the NIFTY ETFs for `nifty`.
pub(super) fn instrument_kind_rank(segment: &str, kind: &str) -> u8 {
    if segment.eq_ignore_ascii_case("INDICES") {
        return 0;
    }
    match kind {
        "EQ" | "FUT" => 1,
        "CE" | "PE" => 2,
        _ => 3,
    }
}

/// Locate `needle` as a subsequence of `haystack`, returning the tightest
/// `(start, span)` window that contains it: scan forward for the earliest end,
/// then walk back from there for the latest start.
pub(super) fn subsequence_span(needle: &str, haystack: &str) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    let needle = needle.as_bytes();
    let hay = haystack.as_bytes();

    let mut matched = 0;
    let mut end = None;
    for (i, &byte) in hay.iter().enumerate() {
        if byte == needle[matched] {
            matched += 1;
            if matched == needle.len() {
                end = Some(i);
                break;
            }
        }
    }
    let end = end?;

    let mut remaining = needle.len();
    let mut start = end;
    for i in (0..=end).rev() {
        if hay[i] == needle[remaining - 1] {
            remaining -= 1;
            start = i;
            if remaining == 0 {
                break;
            }
        }
    }
    Some((start, end - start + 1))
}

pub(super) fn exchange_rank(exchange: &str) -> u8 {
    match exchange {
        "NSE" => 0,
        "BSE" => 1,
        "NFO" => 2,
        "BFO" => 3,
        "MCX" => 4,
        "NCO" => 5,
        "CDS" => 6,
        "BCD" => 7,
        _ => 8,
    }
}

#[cfg(test)]
mod tests {
    use super::{InstrumentStore, subsequence_span};

    fn inst(token: u32, exchange: &str, symbol: &str, name: &str) -> super::Instrument {
        super::Instrument {
            instrument_token: token,
            tradingsymbol: symbol.to_string(),
            name: name.to_string(),
            exchange: exchange.to_string(),
            expiry: None,
            strike: None,
            tick_size: 0.05,
            lot_size: 1,
            instrument_type: "EQ".to_string(),
            segment: exchange.to_string(),
            freeze_quantity: None,
            max_order_quantity: None,
        }
    }

    #[test]
    fn search_and_resolve() {
        let store = InstrumentStore::new(vec![
            inst(408_065, "NSE", "INFY", "INFOSYS"),
            inst(9_604_354, "NFO", "INFY24AUGFUT", "INFY"),
            inst(256_265, "NSE", "NIFTY 50", "NIFTY 50"),
        ]);
        assert_eq!(store.search("infy", 10)[0].tradingsymbol, "INFY");
        assert_eq!(store.search("nfo:infy", 10)[0].exchange, "NFO");
        assert_eq!(store.resolve("NSE:INFY", None, 10)[0].tradingsymbol, "INFY");
        assert_eq!(
            store.resolve("nse:infy", Some("NSE"), 1)[0].instrument_token,
            408_065
        );
    }

    #[test]
    fn resolve_exact_leaves_out_symbols_that_only_contain_the_query() {
        let store = InstrumentStore::new(vec![
            inst(1, "NFO", "BANKNIFTY26DECFUT", "BANKNIFTY"),
            inst(2, "NFO", "NIFTY26DECFUT", "NIFTY"),
            inst(3, "BSE", "INFY", "INFOSYS"),
            inst(4, "NSE", "INFY", "INFOSYS"),
            inst(5, "NSE", "NIFTY 50", "NIFTY 50"),
        ]);
        let tokens = |symbol, exchange| -> Vec<u32> {
            store
                .resolve_exact(symbol, exchange, 0)
                .iter()
                .map(|found| found.instrument_token)
                .collect()
        };
        assert_eq!(store.resolve("NFO:NIFTY26DECFUT", None, 0).len(), 2);
        assert_eq!(tokens("NFO:NIFTY26DECFUT", None), [2]);
        assert_eq!(tokens("infy", None), [4, 3], "every exchange, NSE first");
        assert_eq!(tokens("infy", Some("BSE")), [3]);
        assert_eq!(tokens("nse:nifty 50", None), [5]);
        assert_eq!(tokens("NIFTY", None), [0; 0]);
    }

    /// Callers that already hold an exact symbol (the alerts API names
    /// instruments rather than tokening them) must not go through the ranked,
    /// capped search: whether the row they want survives a result limit is an
    /// implementation detail of `search`'s ranking, not something they should
    /// depend on. Whitespace and case are insignificant, and the caller still
    /// disambiguates between exchanges itself.
    #[test]
    fn by_exact_symbol_finds_the_row_regardless_of_search_ranking() {
        let mut rows = vec![
            inst(256_265, "NSE", "NIFTY 50", "NIFTY 50"),
            inst(260_105, "NSE", "NIFTY BANK", "NIFTY BANK"),
        ];
        for i in 0..40u32 {
            rows.push(inst(
                900_000 + i,
                "NFO",
                &format!("NIFTY24AUG{}CE", 20_000 + i * 50),
                "NIFTY",
            ));
        }
        let store = InstrumentStore::new(rows);

        let hits = store.by_exact_symbol("NIFTY 50");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].instrument_token, 256_265);
        assert_eq!(
            store.by_exact_symbol("nifty50")[0].instrument_token,
            256_265
        );
        assert!(store.by_exact_symbol("NIFTY").is_empty());
    }

    #[test]
    fn search_orders_same_underlying_by_expiry_ascending() {
        let mut aug = inst(1, "NFO", "INFY24AUGFUT", "INFY");
        aug.expiry = Some("2024-08-29".to_string());
        let mut sep = inst(2, "NFO", "INFY24SEPFUT", "INFY");
        sep.expiry = Some("2024-09-26".to_string());
        let mut jul = inst(3, "NFO", "INFY24JULFUT", "INFY");
        jul.expiry = Some("2024-07-25".to_string());

        let store = InstrumentStore::new(vec![aug, sep, jul]);
        let expiries: Vec<_> = store
            .search("infy", 10)
            .into_iter()
            .map(|i| i.expiry.clone())
            .collect();
        assert_eq!(
            expiries,
            vec![
                Some("2024-07-25".to_string()),
                Some("2024-08-29".to_string()),
                Some("2024-09-26".to_string()),
            ]
        );
    }

    #[test]
    fn search_prefers_nearest_live_expiry_before_result_limit() {
        let mut past = inst(1, "NFO", "INFY24PASTFUT", "INFY");
        past.instrument_type = "FUT".to_string();
        past.expiry = Some("2000-01-01".to_string());
        let mut far = inst(2, "NFO", "INFY99FARFUT", "INFY");
        far.instrument_type = "FUT".to_string();
        far.expiry = Some("2999-12-31".to_string());
        let mut near = inst(3, "NFO", "INFY99NEARFUT", "INFY");
        near.instrument_type = "FUT".to_string();
        near.expiry = Some("2099-01-01".to_string());

        let store = InstrumentStore::new(vec![past, far, near]);
        let matches = store.search("INFY", 1);
        assert_eq!(matches[0].tradingsymbol, "INFY99NEARFUT");
    }

    #[test]
    fn cross_exchange_contracts_are_ordered_by_expiry_before_exchange() {
        let mut mcx_nov = inst(1, "MCX", "CRUDEOIL26NOVFUT", "CRUDEOIL");
        mcx_nov.instrument_type = "FUT".to_string();
        mcx_nov.expiry = Some("2099-11-19".to_string());
        let mut nco_nov = inst(2, "NCO", "CRUDEOIL26NOVFUT", "CRUDEOIL");
        nco_nov.instrument_type = "FUT".to_string();
        nco_nov.expiry = Some("2099-11-19".to_string());
        let mut mcx_aug = inst(3, "MCX", "CRUDEOIL26AUGFUT", "CRUDEOIL");
        mcx_aug.instrument_type = "FUT".to_string();
        mcx_aug.expiry = Some("2099-08-19".to_string());
        let mut nco_aug = inst(4, "NCO", "CRUDEOIL26AUGFUT", "CRUDEOIL");
        nco_aug.instrument_type = "FUT".to_string();
        nco_aug.expiry = Some("2099-08-19".to_string());

        let store = InstrumentStore::new(vec![mcx_nov, nco_nov, mcx_aug, nco_aug]);
        let labels: Vec<_> = store
            .search("CRUDEOIL", 10)
            .into_iter()
            .map(|inst| (inst.exchange.as_str(), inst.expiry.as_deref().unwrap()))
            .collect();
        assert_eq!(
            labels,
            vec![
                ("MCX", "2099-08-19"),
                ("NCO", "2099-08-19"),
                ("MCX", "2099-11-19"),
                ("NCO", "2099-11-19"),
            ]
        );
    }

    #[test]
    fn underlying_search_does_not_bury_nco_futures_behind_option_strikes() {
        let mut instruments = Vec::new();
        for strike in 0..60 {
            let mut option = inst(
                strike + 1,
                "MCX",
                &format!("CRUDEOIL26AUG{}CE", 4000 + strike * 50),
                "CRUDEOIL",
            );
            option.instrument_type = "CE".to_string();
            option.segment = "MCX-OPT".to_string();
            option.expiry = Some("2026-08-17".to_string());
            instruments.push(option);
        }
        let mut nco_future = inst(1000, "NCO", "CRUDEOIL26AUGFUT", "CRUDEOIL");
        nco_future.instrument_type = "FUT".to_string();
        nco_future.segment = "NCO-FUT".to_string();
        nco_future.expiry = Some("2026-08-19".to_string());
        instruments.push(nco_future);

        let store = InstrumentStore::new(instruments);
        let matches = store.search("CRUDEOIL", 50);
        assert_eq!(matches[0].tradingsymbol, "CRUDEOIL26AUGFUT");
        assert!(matches.iter().any(|inst| inst.exchange == "NCO"));
    }

    /// Build an option instrument on top of the base equity fixture.
    fn opt(token: u32, symbol: &str, itype: &str, strike: f64, expiry: &str) -> super::Instrument {
        let mut inst = inst(token, "NFO", symbol, "NIFTY");
        inst.segment = "NFO-OPT".to_string();
        inst.instrument_type = itype.to_string();
        inst.strike = Some(strike);
        inst.expiry = Some(expiry.to_string());
        inst.lot_size = 65;
        inst
    }

    #[test]
    fn expiry_date_field_populates() {
        let json = r#"{"instrument_token":13155586,"tradingsymbol":"NIFTY2671424400CE",
            "name":"NIFTY","exchange":"NFO","last_price":0,"strike":24400,"tick_size":0.05,
            "lot_size":65,"instrument_type":"CE","segment":"NFO-OPT","expiry_date":"2026-07-14"}"#;
        let inst: super::Instrument = serde_json::from_str(json).unwrap();
        assert_eq!(inst.expiry.as_deref(), Some("2026-07-14"));
        assert_eq!(inst.strike, Some(24400.0));
    }

    #[test]
    fn subsequence_cases() {
        assert_eq!(subsequence_span("ABC", "ABC"), Some((0, 3)));
        assert_eq!(subsequence_span("ABC", "AXBXC"), Some((0, 5)));
        assert_eq!(subsequence_span("ABC", "ZZABC"), Some((2, 3)));
        assert_eq!(subsequence_span("ABC", "AB"), None);
        assert_eq!(subsequence_span("", "ABC"), None);
    }

    /// Build the option legs a `nifty24500`-style query has to rank, using the
    /// real symbols from the bug report's screenshot.
    fn strike_master() -> Vec<super::Instrument> {
        let mut out = Vec::new();
        let rows: [(&str, &str, &str, f64, &str); 6] = [
            (
                "BANKNIFTY26SEP45000CE",
                "BANKNIFTY",
                "CE",
                45000.0,
                "2026-09-29",
            ),
            (
                "BANKNIFTY26SEP45000PE",
                "BANKNIFTY",
                "PE",
                45000.0,
                "2026-09-29",
            ),
            ("NIFTY2681824500CE", "NIFTY", "CE", 24500.0, "2026-08-18"),
            ("NIFTY2681824500PE", "NIFTY", "PE", 24500.0, "2026-08-18"),
            ("NIFTY26AUG24500CE", "NIFTY", "CE", 24500.0, "2026-08-25"),
            (
                "FINNIFTY26AUG24500CE",
                "FINNIFTY",
                "CE",
                24500.0,
                "2026-08-25",
            ),
        ];
        for (i, (symbol, name, itype, strike, expiry)) in rows.into_iter().enumerate() {
            let mut it = inst(u32::try_from(i).unwrap() + 1, "NFO", symbol, name);
            it.segment = "NFO-OPT".to_string();
            it.instrument_type = itype.to_string();
            it.strike = Some(strike);
            it.expiry = Some(expiry.to_string());
            out.push(it);
        }
        out
    }

    #[test]
    fn strike_search_ranks_the_typed_underlying_first() {
        let store = InstrumentStore::new(strike_master());
        let symbols: Vec<&str> = store
            .search("nifty24500", 10)
            .into_iter()
            .map(|i| i.tradingsymbol.as_str())
            .collect();
        assert_eq!(
            symbols,
            vec![
                "NIFTY2681824500CE",
                "NIFTY2681824500PE",
                "NIFTY26AUG24500CE",
                "FINNIFTY26AUG24500CE",
                "BANKNIFTY26SEP45000CE",
                "BANKNIFTY26SEP45000PE",
            ]
        );
    }

    #[test]
    fn resolve_applies_the_limit_after_excluding_expiry_aliases() {
        let store = InstrumentStore::new(vec![
            opt(1, "NIFTY2690824000CE", "CE", 24000.0, "2099-09-08"),
            opt(2, "NIFTY26SEP24000CE", "CE", 24000.0, "2099-09-29"),
        ]);
        assert_eq!(store.search("sep24000ce", 1)[0].instrument_token, 1);
        for limit in [0, 1] {
            let matches = store.resolve("sep24000ce", Some("NFO"), limit);
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0].instrument_token, 2);
        }
    }

    #[test]
    fn weekly_expiry_aliases_match_month_date_strike_and_type_queries() {
        let rows = [
            ("NIFTY2690824000CE", "2099-09-08"),
            ("NIFTY2691524000CE", "2099-09-15"),
            ("NIFTY2692224000CE", "2099-09-22"),
            ("NIFTY26SEP24000CE", "2099-09-29"),
        ];
        let store = InstrumentStore::new(
            rows.into_iter()
                .enumerate()
                .map(|(idx, (symbol, expiry))| {
                    opt(
                        u32::try_from(idx).unwrap() + 1,
                        symbol,
                        "CE",
                        24000.0,
                        expiry,
                    )
                })
                .collect(),
        );

        let month_matches: Vec<_> = store
            .search("nifty sep 24000 ce", 10)
            .into_iter()
            .map(|inst| inst.tradingsymbol.as_str())
            .collect();
        assert_eq!(
            month_matches,
            vec![
                "NIFTY2690824000CE",
                "NIFTY2691524000CE",
                "NIFTY2692224000CE",
                "NIFTY26SEP24000CE",
            ]
        );

        let date_matches = store.search("nifty 8 sep 24000 ce", 10);
        assert_eq!(date_matches.len(), 1);
        assert_eq!(date_matches[0].tradingsymbol, "NIFTY2690824000CE");
    }

    #[test]
    fn expiry_aliases_rank_before_truncation_but_raw_symbol_wins() {
        let rows = [
            ("NIFTY2690824000CE", "2099-09-08"),
            ("NIFTY2691524000CE", "2099-09-15"),
            ("NIFTY2692224000CE", "2099-09-22"),
            ("NIFTY26SEP24000CE", "2099-09-29"),
        ];
        let store = InstrumentStore::new(
            rows.into_iter()
                .enumerate()
                .map(|(idx, (symbol, expiry))| {
                    opt(
                        u32::try_from(idx).unwrap() + 1,
                        symbol,
                        "CE",
                        24000.0,
                        expiry,
                    )
                })
                .collect(),
        );

        assert_eq!(
            store.search("nifty sep 24000 ce", 1)[0].tradingsymbol,
            "NIFTY2690824000CE"
        );
        assert_eq!(
            store.search("NIFTY2692224000CE", 1)[0].tradingsymbol,
            "NIFTY2692224000CE"
        );
    }

    fn expiry_master() -> Vec<super::Instrument> {
        let rows = [
            ("NIFTY20OCT26000CE", "NIFTY", "CE", 26000.0, "2000-10-27"),
            ("NIFTY26N0326000CE", "NIFTY", "CE", 26000.0, "2099-11-03"),
            ("NIFTY26N0326000PE", "NIFTY", "PE", 26000.0, "2099-11-03"),
            (
                "BANKNIFTY26OCT26000CE",
                "BANKNIFTY",
                "CE",
                26000.0,
                "2099-10-27",
            ),
            ("NIFTY26OCT26050CE", "NIFTY", "CE", 26050.0, "2099-10-27"),
            ("NIFTY26OCT26000PE", "NIFTY", "PE", 26000.0, "2099-10-27"),
            ("NIFTY26OCT26000CE", "NIFTY", "CE", 26000.0, "2099-10-27"),
        ];
        rows.into_iter()
            .enumerate()
            .map(|(idx, (symbol, name, itype, strike, expiry))| {
                let mut it = opt(
                    u32::try_from(idx).unwrap() + 1,
                    symbol,
                    itype,
                    strike,
                    expiry,
                );
                it.name = name.to_string();
                it
            })
            .collect()
    }

    #[test]
    fn a_strike_query_picks_the_nearest_live_expiry_in_either_master_order() {
        let mut rows = expiry_master();
        for _ in 0..2 {
            let store = InstrumentStore::new(rows.clone());
            let first = |query: &str| store.search(query, 1)[0].tradingsymbol.clone();
            assert_eq!(first("NIFTY 26000"), "NIFTY26OCT26000CE");
            assert_eq!(first("nifty 260"), "NIFTY26OCT26000CE");
            assert_eq!(first("nifty 26000 p"), "NIFTY26OCT26000PE");
            assert_eq!(first("NIFTY26N0326000CE"), "NIFTY26N0326000CE");
            assert_eq!(first("nifty26n03"), "NIFTY26N0326000CE");
            assert_eq!(first("nifty nov 26000"), "NIFTY26N0326000CE");
            assert_eq!(first("nifty 3 nov 26000 ce"), "NIFTY26N0326000CE");
            assert_eq!(first("banknifty 26000"), "BANKNIFTY26OCT26000CE");
            assert_eq!(first("nif260"), "NIFTY26OCT26000CE");

            let abbreviated: Vec<_> = store
                .search("nift26000", 0)
                .into_iter()
                .map(|inst| inst.tradingsymbol.as_str())
                .collect();
            assert_eq!(
                abbreviated,
                [
                    "NIFTY26OCT26000CE",
                    "NIFTY26OCT26000PE",
                    "NIFTY26N0326000CE",
                    "NIFTY26N0326000PE",
                    "NIFTY20OCT26000CE",
                    "BANKNIFTY26OCT26000CE",
                ]
            );

            let symbols: Vec<_> = store
                .search("NIFTY 26000", 0)
                .into_iter()
                .map(|inst| inst.tradingsymbol.as_str())
                .collect();
            assert_eq!(
                symbols,
                [
                    "NIFTY26OCT26000CE",
                    "NIFTY26OCT26000PE",
                    "NIFTY26N0326000CE",
                    "NIFTY26N0326000PE",
                    "NIFTY20OCT26000CE",
                    "BANKNIFTY26OCT26000CE",
                ]
            );
            rows.reverse();
        }
    }

    #[test]
    fn a_spaced_strike_query_is_not_taken_for_a_later_year_symbol_prefix() {
        let mut rows = vec![
            opt(1, "NIFTY27JUN20000CE", "CE", 20000.0, "2100-06-29"),
            opt(2, "NIFTY2710520000CE", "CE", 20000.0, "2100-01-05"),
            opt(3, "NIFTY26OCT27000CE", "CE", 27000.0, "2099-10-27"),
        ];
        for _ in 0..2 {
            let store = InstrumentStore::new(rows.clone());
            let first = |query: &str| store.search(query, 1)[0].tradingsymbol.clone();
            assert_eq!(first("nifty 27"), "NIFTY26OCT27000CE");
            assert_eq!(first("NFO:nifty 27000"), "NIFTY26OCT27000CE");
            assert_eq!(first("nifty27"), "NIFTY2710520000CE");
            assert_eq!(first("nifty 2710"), "NIFTY2710520000CE");
            assert_eq!(first("nifty 27jun"), "NIFTY27JUN20000CE");
            assert_eq!(first("nifty jun 20000"), "NIFTY27JUN20000CE");
            assert_eq!(first("nifty 5 jan 20000"), "NIFTY2710520000CE");
            rows.reverse();
        }
    }

    fn contract(token: u32, symbol: &str, strike: f64, expiry: &str) -> super::Instrument {
        let itype = if symbol.ends_with("FUT") {
            "FUT"
        } else {
            &symbol[symbol.len() - 2..]
        };
        let mut it = opt(token, symbol, itype, strike, expiry);
        it.name = symbol
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect();
        it
    }

    fn strike_distractors() -> Vec<super::Instrument> {
        let mut index = inst(256_265, "NSE", "NIFTY 50", "NIFTY 50");
        index.segment = "INDICES".to_string();
        vec![
            index,
            contract(101, "NIFTY26OCTFUT", 0.0, "2099-10-27"),
            contract(102, "NIFTY27JANFUT", 0.0, "2100-01-26"),
            contract(103, "NIFTY26OCT20000CE", 20000.0, "2099-10-27"),
            contract(104, "NIFTY26OCT26000CE", 26000.0, "2099-10-27"),
            contract(105, "NIFTY26OCT27000CE", 27000.0, "2099-10-27"),
            contract(106, "NIFTY27JAN20000CE", 20000.0, "2100-01-26"),
            contract(107, "BANKNIFTY26OCT22700CE", 22700.0, "2099-10-27"),
            contract(108, "FINNIFTY26OCT22700CE", 22700.0, "2099-10-27"),
        ]
    }

    #[test]
    fn a_spaced_strike_match_outranks_every_expiry_digit_match() {
        let mut rows = strike_distractors();
        rows.push(contract(1, "NIFTY26OCT22700CE", 22700.0, "2099-10-27"));
        rows.push(contract(2, "NIFTY27JAN22700CE", 22700.0, "2100-01-26"));
        for _ in 0..2 {
            let store = InstrumentStore::new(rows.clone());
            let first = |query: &str| store.search(query, 1)[0].tradingsymbol.clone();
            assert_eq!(first("nift 27"), "NIFTY26OCT27000CE");
            assert_eq!(first("nift 227"), "NIFTY26OCT22700CE");
            assert_eq!(first("nifty 26"), "NIFTY26OCT26000CE");
            assert_eq!(first("nifty 27"), "NIFTY26OCT27000CE");
            assert_eq!(first("nifty 22"), "NIFTY26OCT22700CE");
            assert_eq!(first("nifty 5"), "NIFTY 50");

            assert_eq!(first("NIFTY27JAN22700CE"), "NIFTY27JAN22700CE");
            assert_eq!(first("NFO:NIFTY27JAN20000CE"), "NIFTY27JAN20000CE");
            assert!(first("nifty27").starts_with("NIFTY27"));
            assert!(first("nifty 27jan").starts_with("NIFTY27JAN"));
            assert_eq!(first("nifty jan 22700"), "NIFTY27JAN22700CE");
            assert_eq!(first("nifty 26 jan 22700 ce"), "NIFTY27JAN22700CE");
            assert_eq!(first("nifty 27 oct 22700"), "NIFTY26OCT22700CE");
            rows.reverse();
        }

        let mut repro = vec![
            contract(1, "NIFTY26OCT22700CE", 22700.0, "2099-10-27"),
            contract(2, "NIFTY27JAN22700CE", 22700.0, "2100-01-26"),
            contract(3, "NIFTY27JANFUT", 0.0, "2100-01-26"),
        ];
        for _ in 0..2 {
            let store = InstrumentStore::new(repro.clone());
            assert_eq!(
                store.search("nift 27", 1)[0].tradingsymbol,
                "NIFTY26OCT22700CE"
            );
            repro.reverse();
        }
    }

    #[test]
    fn the_nearest_expiry_wins_for_every_spelling_of_one_contract() {
        let symbols = [
            "NIFTY26OCT22700CE",
            "NIFTY27JAN22700CE",
            "NIFTY26O2022700CE",
        ];
        let dates = ["2099-10-20", "2099-10-27", "2100-01-26"];
        let permutations = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        let underlyings = ["nifty", "nift", "nif", "nfty"];
        let strikes = ["2", "22", "227", "2270", "22700", "22700 c", "27", "7"];
        let unique = ["22", "227", "2270", "22700", "22700 c"];

        for permutation in permutations {
            let mut rows = strike_distractors();
            for (token, (symbol, date)) in symbols.iter().zip(permutation).enumerate() {
                rows.push(contract(
                    u32::try_from(token).unwrap() + 1,
                    symbol,
                    22700.0,
                    dates[date],
                ));
            }
            let nearest = symbols[permutation.iter().position(|&date| date == 0).unwrap()];
            for _ in 0..2 {
                let store = InstrumentStore::new(rows.clone());
                for underlying in underlyings {
                    for strike in strikes {
                        let query = format!("{underlying} {strike}");
                        let expiries: Vec<_> = store
                            .search(&query, 0)
                            .into_iter()
                            .filter(|inst| symbols.contains(&inst.tradingsymbol.as_str()))
                            .map(|inst| inst.expiry.clone().unwrap())
                            .collect();
                        assert_eq!(expiries.len(), 3, "{query} {permutation:?}");
                        assert!(expiries.is_sorted(), "{query} {permutation:?} {expiries:?}");
                        if unique.contains(&strike) {
                            assert_eq!(
                                store.search(&query, 1)[0].tradingsymbol,
                                nearest,
                                "{query} {permutation:?}"
                            );
                        }
                    }
                }
                rows.reverse();
            }
        }
    }

    #[test]
    fn whitespace_in_the_query_is_ignored() {
        let store = InstrumentStore::new(strike_master());
        assert_eq!(
            store.search("nifty 24500", 10)[0].tradingsymbol,
            "NIFTY2681824500CE"
        );
        assert_eq!(store.search("NFO: nifty", 10).len(), 6);
        assert_eq!(store.search("  nfo : nifty 24500 ", 10).len(), 6);
        assert!(store.search("NFO:   ", 10).is_empty());
    }

    #[test]
    fn spaced_symbols_match_either_spelling() {
        let mut index = inst(256_265, "NSE", "NIFTY 50", "NIFTY 50");
        index.segment = "INDICES".to_string();
        let store = InstrumentStore::new(vec![
            inst(4_634_113, "NSE", "NIFTY1", "KOTAK NIFTY 50 ETF"),
            inst(
                11_719_170,
                "NSE",
                "NIFTYBEES",
                "NIPPON INDIA ETF NIFTY 50 BEES",
            ),
            index,
        ]);
        assert_eq!(store.search("nifty50", 10)[0].tradingsymbol, "NIFTY 50");
        assert_eq!(store.search("NIFTY 50", 10)[0].tradingsymbol, "NIFTY 50");
        assert_eq!(store.search("nifty", 10)[0].tradingsymbol, "NIFTY 50");
        assert_eq!(store.search("nifty", 10)[0].display_type(), "INDEX");
        assert_eq!(store.search("niftybees", 10)[0].display_type(), "EQ");
        assert_eq!(
            store.resolve("NIFTY50", Some("NSE"), 10)[0].tradingsymbol,
            "NIFTY 50"
        );
    }

    #[test]
    fn a_lowercase_or_spaced_symbol_matches_either_spelling() {
        let store = InstrumentStore::new(vec![
            inst(256_265, "NSE", "NIFTY 50", "NIFTY 50"),
            inst(408_065, "NSE", "infy", "INFOSYS"),
        ]);
        assert_eq!(store.search("INFY", 10)[0].tradingsymbol, "infy");
        assert_eq!(store.by_exact_symbol("Infy")[0].instrument_token, 408_065);
    }
}
