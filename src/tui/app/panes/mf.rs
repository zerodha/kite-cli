use super::super::{App, cmp_desc};
use crate::tui::data::{MfHolding, fund_display_name};
use crate::tui::pane_state::MfKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MfSort {
    #[default]
    Name,
    Value,
    Pnl,
    DayChange,
}

impl MfSort {
    pub const ALL: [Self; 4] = [Self::Name, Self::Value, Self::Pnl, Self::DayChange];

    pub(in crate::tui::app) fn next(self) -> Self {
        match self {
            MfSort::Name => MfSort::Value,
            MfSort::Value => MfSort::Pnl,
            MfSort::Pnl => MfSort::DayChange,
            MfSort::DayChange => MfSort::Name,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MfSort::Name => "name ▲",
            MfSort::Value => "value ▼",
            MfSort::Pnl => "P&L ▼",
            MfSort::DayChange => "day ▼",
        }
    }
}

pub(in crate::tui::app) fn mf_key(holding: &MfHolding) -> MfKey {
    MfKey {
        folio: holding.folio.clone(),
        symbol: holding.tradingsymbol.clone(),
    }
}

pub fn mf_order(holdings: &[MfHolding], mode: MfSort) -> Vec<usize> {
    let mut order: Vec<usize> = (0..holdings.len()).collect();
    if mode == MfSort::Name {
        order.sort_by(|&a, &b| {
            fund_display_name(&holdings[a].tradingsymbol)
                .cmp(fund_display_name(&holdings[b].tradingsymbol))
        });
    } else {
        let key = |h: &MfHolding| -> f64 {
            match mode {
                MfSort::Value => crate::tui::data::mf_current(h),
                MfSort::Pnl => crate::tui::data::mf_pnl(h),
                MfSort::DayChange => h.day_change.unwrap_or(0.0) * h.quantity,
                MfSort::Name => f64::NEG_INFINITY,
            }
        };
        order.sort_by(|&a, &b| cmp_desc(key(&holdings[a]), key(&holdings[b])));
    }
    order
}

impl App {
    pub fn mf_display_order(&self) -> Vec<usize> {
        let Some(mf) = self.mf_holdings.as_deref() else {
            return Vec::new();
        };
        self.books
            .mf
            .cached_order(self.mf_gen, |sort| mf_order(mf, sort))
    }

    pub fn mf_display_row(&self, display: &[usize]) -> usize {
        let mf = self.mf_holdings.as_deref().unwrap_or_default();
        self.books
            .mf
            .display_row(display, |i| mf.get(i).map(mf_key))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::MfSort;
    use super::super::super::test_support::{
        H, W, char_key, press_at, region_of, render, test_app,
    };
    use super::super::super::ui;
    use super::mf_order;
    use crate::tui::app::Book;
    use crate::tui::data::MfHolding;
    use crate::tui::workspace::PaneId;

    fn mf(name: &str, qty: f64, nav: f64, day_change: f64) -> MfHolding {
        {
            let mut row = crate::tui::data::test_models::mf();
            row.tradingsymbol = name.into();
            row.quantity = qty;
            row.average_price = 100.0;
            row.last_price = nav;
            row.close_price = Some(100.0);
            row.day_change = Some(day_change);
            row.day_change_percentage = Some(0.0);
            row
        }
    }

    fn two_folios() -> Vec<MfHolding> {
        ["111", "222"]
            .map(|folio| {
                let mut row = mf("INF205K01NT8", 1.0, 110.0, 1.0);
                row.folio = Some(folio.into());
                row
            })
            .to_vec()
    }

    #[test]
    fn each_folio_of_a_scheme_can_be_selected() {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioMf);
        app.mf_holdings = Some(two_folios());
        app.on_key(char_key('j'));
        assert_eq!(app.pane_row(PaneId::PortfolioMf), 1);

        app.reconcile_book(Book::Mf);
        assert_eq!(app.pane_row(PaneId::PortfolioMf), 1, "a refresh keeps it");
        app.on_key(char_key('k'));
        assert_eq!(app.pane_row(PaneId::PortfolioMf), 0);
    }

    #[test]
    fn a_click_does_nothing_once_the_folios_changed_places() {
        let mut app = test_app();
        app.set_pane(PaneId::PortfolioMf);
        app.mf_holdings = Some(two_folios());
        render(&app, W, H);
        let rows = region_of(&app, |action| {
            matches!(
                action,
                ui::HitAction::Rows {
                    list: ui::HitList::Pane(PaneId::PortfolioMf),
                    ..
                }
            )
        });
        app.mf_holdings.as_mut().expect("funds").reverse();
        app.mf_gen += 1;
        press_at(&mut app, rows.rect.x + 2, rows.rect.y + 1);
        assert_eq!(app.pane_row(PaneId::PortfolioMf), 0);
    }

    #[test]
    fn mf_sort_name_ascends_by_display_name() {
        let ms = [
            mf("Zeta Fund - Direct Plan", 1.0, 110.0, 1.0),
            mf("Alpha Fund - Direct Plan", 1.0, 110.0, 1.0),
            mf("Mid Fund", 1.0, 110.0, 1.0),
        ];
        assert_eq!(mf_order(&ms, MfSort::Name), vec![1, 2, 0]);
    }

    #[test]
    fn mf_sort_value_pnl_and_day_descend() {
        let ms = [
            mf("A", 10.0, 105.0, 1.0),
            mf("B", 1.0, 300.0, 5.0),
            mf("C", 5.0, 102.0, 20.0),
        ];
        assert_eq!(mf_order(&ms, MfSort::Value), vec![0, 2, 1]);
        assert_eq!(mf_order(&ms, MfSort::Pnl), vec![1, 0, 2]);
        assert_eq!(mf_order(&ms, MfSort::DayChange), vec![2, 0, 1]);
    }
}
