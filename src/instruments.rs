mod cache;
mod chain;
#[cfg(test)]
mod reference;
mod store;
mod table;

pub(crate) use cache::last_publication_cutoff;
#[cfg(test)]
pub(crate) use cache::load_from;
pub use cache::{
    CacheInfo, cache_info, cache_is_fresh, cache_path, clear_cache, load, load_recent,
    load_store_from_path, refresh,
};
pub use chain::{OptionChain, OptionLeg, OptionRow};
pub use store::{Instrument, InstrumentStore};

const IST_OFFSET_SECS: u64 = 19_800;

/// The `name` of an index's contracts and the index they follow, where the two
/// differ. Kite Web uses the same names.
const INDEX_SYMBOLS: [(&str, &str); 7] = [
    ("NIFTY", "NIFTY 50"),
    ("BANKNIFTY", "NIFTY BANK"),
    ("FINNIFTY", "NIFTY FIN SERVICE"),
    ("MIDCPNIFTY", "NIFTY MID SELECT"),
    ("NIFTYNXT50", "NIFTY NEXT 50"),
    ("NIFTYFPI", "NIFTY FPI 150"),
    ("FOCIT", "BSE FOCUSED IT"),
];

/// Not in `INDEX_SYMBOLS`, as Kite Web shows this one by its contract name.
const SENSEX50: (&str, &str) = ("SENSEX50", "SNSX50");

/// The index behind an index contract, by the contract's `name`.
pub(crate) fn index_symbol(underlying: &str) -> Option<&'static str> {
    INDEX_SYMBOLS
        .iter()
        .find(|(name, _)| *name == underlying)
        .map(|(_, symbol)| *symbol)
}

/// The symbol whose price contracts on `underlying` follow.
pub(crate) fn spot_symbol(underlying: &str) -> &str {
    if underlying == SENSEX50.0 {
        return SENSEX50.1;
    }
    index_symbol(underlying).unwrap_or(underlying)
}

/// The reverse of `spot_symbol`: the `name` of the contracts on `symbol`.
pub(crate) fn contract_name(symbol: &str) -> &str {
    INDEX_SYMBOLS
        .iter()
        .chain([&SENSEX50])
        .find(|(_, index)| *index == symbol)
        .map_or(symbol, |(name, _)| *name)
}
