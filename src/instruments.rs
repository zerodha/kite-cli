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

/// The index behind an index contract, by the contract's `name`. Kite Web uses
/// the same names.
pub(crate) fn index_symbol(underlying: &str) -> Option<&'static str> {
    Some(match underlying {
        "NIFTY" => "NIFTY 50",
        "BANKNIFTY" => "NIFTY BANK",
        "FINNIFTY" => "NIFTY FIN SERVICE",
        "MIDCPNIFTY" => "NIFTY MID SELECT",
        "NIFTYNXT50" => "NIFTY NEXT 50",
        "NIFTYFPI" => "NIFTY FPI 150",
        "FOCIT" => "BSE FOCUSED IT",
        _ => return None,
    })
}
