//! How positions are grouped. The CLI and the TUI share these groups, which are
//! modelled on Kite Web's grouped positions table.

use crate::instruments::{Instrument, index_symbol};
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
                index_symbol(&inst.name).unwrap_or(&inst.name),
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

    /// The group's name. A monthly expiry names its year only when that is not
    /// `current_year`.
    #[must_use]
    pub fn label(&self, current_year: u64) -> String {
        let Some(expiry) = self.expiry else {
            return self.underlying.clone();
        };
        let month = MONTHS[expiry.month];
        match expiry.day {
            ExpiryDay::Weekly(day) => format!("{} - {day} {month}", self.underlying),
            ExpiryDay::Monthly if expiry.year == current_year => {
                format!("{} - {month}", self.underlying)
            }
            ExpiryDay::Monthly => {
                format!("{} - {month} {:02}", self.underlying, expiry.year % 100)
            }
        }
    }
}

/// The current year in IST, for [`PositionGroup::label`].
#[must_use]
pub fn current_year() -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    date_ist(now).0
}

/// The groups of a list of positions, worked out once so that drawing and
/// sorting only compare numbers.
#[derive(Debug, Default)]
pub struct PositionGroups {
    /// Labels in group order.
    labels: Vec<String>,
    /// Each position's group, as an index into `labels`.
    of: Vec<usize>,
    others: Option<usize>,
}

impl PositionGroups {
    /// Labels keep the year rule of the moment they are built. The TUI builds
    /// them on every positions refresh, so after midnight on 31 December they
    /// follow the new year from the next refresh.
    #[must_use]
    pub fn new(positions: &[PositionGroup]) -> Self {
        let mut groups: Vec<&PositionGroup> = positions.iter().collect();
        groups.sort_unstable();
        groups.dedup();
        let year = current_year();
        Self {
            labels: groups.iter().map(|group| group.label(year)).collect(),
            of: positions
                .iter()
                .map(|group| groups.partition_point(|other| *other < group))
                .collect(),
            others: groups.iter().position(|group| group.others),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.of.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.labels.len()
    }

    /// The group of the position at `index`, or `None` when nothing is grouped.
    #[must_use]
    pub fn of(&self, index: usize) -> Option<usize> {
        self.of.get(index).copied()
    }

    #[must_use]
    pub fn label(&self, group: usize) -> &str {
        &self.labels[group]
    }

    #[must_use]
    pub fn is_others(&self, group: usize) -> bool {
        self.others == Some(group)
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
    fn labels_name_the_underlying_and_its_expiry() {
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
                "FOCIT",
                "FOCIT25JULFUT",
                "BSE FOCUSED IT",
                "BSE FOCUSED IT - Jul 25",
            ),
            (
                "NFO",
                "NIFTYFPI",
                "NIFTYFPI25JULFUT",
                "NIFTY FPI 150",
                "NIFTY FPI 150 - Jul 25",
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
            let label = |grouping| PositionGroup::of(Some(&inst), grouping).label(2026);
            assert_eq!(label(PositionGrouping::Underlying), underlying, "{symbol}");
            assert_eq!(
                label(PositionGrouping::UnderlyingExpiry),
                with_expiry,
                "{symbol}"
            );
        }
        assert_eq!(
            PositionGroup::of(None, PositionGrouping::Underlying).label(2026),
            "Others"
        );
    }

    #[test]
    fn a_monthly_expiry_names_only_another_year() {
        let inst = instrument("NFO", "INFY", "INFY26JANFUT");
        let group = PositionGroup::of(Some(&inst), PositionGrouping::UnderlyingExpiry);
        assert_eq!(group.label(2025), "INFY - Jan 26");
        assert_eq!(group.label(2026), "INFY - Jan");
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
        assert_eq!(groups[0].label(2026), "NIFTY 50 - 17 Jul");
    }
}
