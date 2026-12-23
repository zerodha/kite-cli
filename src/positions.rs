//! How positions are grouped. The CLI and the TUI share these labels, which
//! follow Kite Web's grouped positions table.

use crate::instruments::Instrument;
use crate::tui::format::{MONTHS, date_ist};
use clap::ValueEnum;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PositionGrouping {
    /// All expiries of an underlying together.
    Underlying,
    /// Each expiry of an underlying apart.
    UnderlyingExpiry,
}

/// Groups sort by underlying, then expiry. `Others` is always last.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PositionGroup {
    others: bool,
    underlying: String,
    expiry: Option<Expiry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Expiry {
    year: u64,
    month: usize,
    day: ExpiryDay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ExpiryDay {
    Weekly(u8),
    Monthly,
}

impl PositionGroup {
    /// The group for a position in `instrument`, which is `None` when the
    /// instrument list does not have it.
    #[must_use]
    pub fn of(instrument: Option<&Instrument>, grouping: PositionGrouping) -> Self {
        let named = |underlying: &str, expiry| Self {
            others: false,
            underlying: underlying.into(),
            expiry,
        };
        match instrument {
            Some(inst) if matches!(inst.exchange.as_str(), "NSE" | "BSE") => named("Equity", None),
            Some(inst) if !inst.name.is_empty() => named(
                underlying_symbol(&inst.exchange, &inst.name),
                match grouping {
                    PositionGrouping::Underlying => None,
                    PositionGrouping::UnderlyingExpiry => {
                        contract_expiry(&inst.tradingsymbol, &inst.name)
                    }
                },
            ),
            _ => Self {
                others: true,
                underlying: "Others".into(),
                expiry: None,
            },
        }
    }

    #[must_use]
    pub fn is_others(&self) -> bool {
        self.others
    }

    /// The group's name. A monthly expiry names its year only when that is
    /// not the current one.
    #[must_use]
    pub fn label(&self) -> String {
        let Some(expiry) = self.expiry else {
            return self.underlying.clone();
        };
        let month = MONTHS[expiry.month];
        match expiry.day {
            ExpiryDay::Weekly(day) => format!("{} - {day} {month}", self.underlying),
            ExpiryDay::Monthly if expiry.year == current_year() => {
                format!("{} - {month}", self.underlying)
            }
            ExpiryDay::Monthly => {
                format!("{} - {month} {:02}", self.underlying, expiry.year % 100)
            }
        }
    }
}

fn current_year() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    date_ist(now).0
}

/// Kite Web names an index group after the index, not its contract symbol.
fn underlying_symbol<'a>(exchange: &str, name: &'a str) -> &'a str {
    match (exchange, name) {
        ("NFO", "NIFTY") => "NIFTY 50",
        ("NFO", "BANKNIFTY") => "NIFTY BANK",
        ("NFO", "FINNIFTY") => "NIFTY FIN SERVICE",
        ("NFO", "MIDCPNIFTY") => "NIFTY MID SELECT",
        ("NFO", "NIFTYNXT50") => "NIFTY NEXT 50",
        _ => name,
    }
}

/// Reads the expiry from the trading symbol, as Kite Web does. Monthly
/// contracts spell the month (`NIFTY25JULFUT`) and weekly ones number the month
/// and day (`NIFTY2571725000CE`, with `O`, `N` and `D` for the last months).
fn contract_expiry(tradingsymbol: &str, name: &str) -> Option<Expiry> {
    let suffix = tradingsymbol.strip_prefix(name)?;
    let year = 2000 + suffix.get(..2)?.parse::<u64>().ok()?;
    let month = suffix.get(2..5)?;
    if let Some(month) = MONTHS
        .iter()
        .position(|candidate| candidate.eq_ignore_ascii_case(month))
    {
        return Some(Expiry {
            year,
            month,
            day: ExpiryDay::Monthly,
        });
    }
    let (month, day) = month.split_at_checked(1)?;
    Some(Expiry {
        year,
        month: match month {
            "O" => 9,
            "N" => 10,
            "D" => 11,
            digit => digit.parse::<usize>().ok()?.checked_sub(1)?,
        },
        day: ExpiryDay::Weekly(day.parse().ok()?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instrument(exchange: &str, name: &str, tradingsymbol: &str) -> Instrument {
        serde_json::from_value(serde_json::json!({
            "instrument_token": 1, "tradingsymbol": tradingsymbol, "name": name,
            "exchange": exchange, "tick_size": 0.05, "lot_size": 1,
            "instrument_type": "", "segment": exchange
        }))
        .unwrap()
    }

    #[test]
    fn labels_match_kite_web() {
        for (exchange, name, symbol, underlying, with_expiry) in [
            (
                "NFO",
                "NIFTY",
                "NIFTY2571725000CE",
                "NIFTY 50",
                "NIFTY 50 - 17 Jul",
            ),
            (
                "NFO",
                "NIFTY",
                "NIFTY25D0225000CE",
                "NIFTY 50",
                "NIFTY 50 - 2 Dec",
            ),
            (
                "NFO",
                "NIFTY",
                "NIFTY25DEC25000CE",
                "NIFTY 50",
                "NIFTY 50 - Dec 25",
            ),
            (
                "NFO",
                "NIFTYNXT50",
                "NIFTYNXT5025JULFUT",
                "NIFTY NEXT 50",
                "NIFTY NEXT 50 - Jul 25",
            ),
            (
                "BFO",
                "SENSEX50",
                "SENSEX5025JULFUT",
                "SENSEX50",
                "SENSEX50 - Jul 25",
            ),
            ("NFO", "M&M", "M&M25JUL3000PE", "M&M", "M&M - Jul 25"),
            (
                "MCX",
                "CRUDEOIL",
                "CRUDEOIL25JULFUT",
                "CRUDEOIL",
                "CRUDEOIL - Jul 25",
            ),
            (
                "CDS",
                "USDINR",
                "USDINR25O0385CE",
                "USDINR",
                "USDINR - 3 Oct",
            ),
            ("BSE", "INFOSYS", "INFY", "Equity", "Equity"),
            ("NFO", "", "NIFTY25JULFUT", "Others", "Others"),
        ] {
            let inst = instrument(exchange, name, symbol);
            let label = |grouping| PositionGroup::of(Some(&inst), grouping).label();
            assert_eq!(label(PositionGrouping::Underlying), underlying, "{symbol}");
            assert_eq!(
                label(PositionGrouping::UnderlyingExpiry),
                with_expiry,
                "{symbol}"
            );
        }
        assert_eq!(
            PositionGroup::of(None, PositionGrouping::Underlying).label(),
            "Others"
        );
    }

    #[test]
    fn a_monthly_expiry_this_year_leaves_the_year_out() {
        let year = current_year() % 100;
        let inst = instrument("NFO", "INFY", &format!("INFY{year:02}JULFUT"));
        assert_eq!(
            PositionGroup::of(Some(&inst), PositionGrouping::UnderlyingExpiry).label(),
            "INFY - Jul"
        );
    }

    #[test]
    fn groups_sort_by_expiry_date_with_others_last() {
        let mut groups: Vec<PositionGroup> = [
            ("ZINC", "ZINC25JULFUT"),
            ("NIFTY", "NIFTY25AUGFUT"),
            ("", "UNKNOWN"),
            ("NIFTY", "NIFTY25JULFUT"),
            ("NIFTY", "NIFTY2571725000CE"),
            ("NIFTY", "NIFTY26JANFUT"),
        ]
        .into_iter()
        .map(|(name, symbol)| {
            PositionGroup::of(
                Some(&instrument("NFO", name, symbol)),
                PositionGrouping::UnderlyingExpiry,
            )
        })
        .collect();
        groups.sort();
        let expiries: Vec<_> = groups
            .iter()
            .map(|group| {
                (
                    group.underlying.as_str(),
                    group.expiry.map(|expiry| (expiry.year, expiry.month + 1)),
                )
            })
            .collect();
        assert_eq!(
            expiries,
            [
                ("NIFTY 50", Some((2025, 7))),
                ("NIFTY 50", Some((2025, 7))),
                ("NIFTY 50", Some((2025, 8))),
                ("NIFTY 50", Some((2026, 1))),
                ("ZINC", Some((2025, 7))),
                ("Others", None),
            ]
        );
        assert_eq!(groups[0].label(), "NIFTY 50 - 17 Jul");
    }
}
