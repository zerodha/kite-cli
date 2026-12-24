use super::custom::{Custom, Slot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneId {
    OverviewPositions,
    OverviewHoldings,
    OverviewIndices,
    OverviewMovers,
    TradingWatch,
    TradingChart,
    TradingDepth,
    TradingOrders,
    PortfolioPositions,
    PortfolioHoldings,
    PortfolioFunds,
    PortfolioMf,
    DerivativesChain,
    DerivativesChart,
    DerivativesLeg,
    OrdersBook,
    OrdersGtt,
    OrdersAlerts,
    InvestBids,
}

impl PaneId {
    pub const ALL: [PaneId; 19] = [
        PaneId::TradingWatch,
        PaneId::TradingChart,
        PaneId::TradingDepth,
        PaneId::TradingOrders,
        PaneId::OrdersBook,
        PaneId::OrdersGtt,
        PaneId::OrdersAlerts,
        PaneId::PortfolioPositions,
        PaneId::PortfolioHoldings,
        PaneId::PortfolioFunds,
        PaneId::PortfolioMf,
        PaneId::DerivativesChain,
        PaneId::DerivativesChart,
        PaneId::DerivativesLeg,
        PaneId::OverviewIndices,
        PaneId::OverviewMovers,
        PaneId::OverviewPositions,
        PaneId::OverviewHoldings,
        PaneId::InvestBids,
    ];

    pub fn from_token(token: &str) -> Option<PaneId> {
        Self::ALL
            .into_iter()
            .find(|pane| pane.config_token() == token)
    }

    pub fn config_token(self) -> &'static str {
        match self {
            PaneId::OverviewPositions => "overview.positions",
            PaneId::OverviewHoldings => "overview.holdings",
            PaneId::OverviewIndices => "overview.indices",
            PaneId::OverviewMovers => "overview.movers",
            PaneId::TradingWatch => "trading.watch",
            PaneId::TradingChart => "trading.chart",
            PaneId::TradingDepth => "trading.depth",
            PaneId::TradingOrders => "trading.orders",
            PaneId::PortfolioPositions => "portfolio.positions",
            PaneId::PortfolioHoldings => "portfolio.holdings",
            PaneId::PortfolioFunds => "portfolio.funds",
            PaneId::PortfolioMf => "portfolio.mf",
            PaneId::DerivativesChain => "derivatives.chain",
            PaneId::DerivativesChart => "derivatives.chart",
            PaneId::DerivativesLeg => "derivatives.leg",
            PaneId::OrdersBook => "orders.orders",
            PaneId::OrdersGtt => "orders.gtt",
            PaneId::OrdersAlerts => "orders.alerts",
            PaneId::InvestBids => "invest.bids",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            PaneId::OverviewPositions | PaneId::PortfolioPositions => "Positions",
            PaneId::OverviewHoldings | PaneId::PortfolioHoldings => "Holdings",
            PaneId::OverviewIndices => "Indices",
            PaneId::OverviewMovers => "Movers",
            PaneId::TradingWatch => "Watch",
            PaneId::TradingChart | PaneId::DerivativesChart => "Chart",
            PaneId::DerivativesLeg => "Leg chart",
            PaneId::TradingDepth => "Depth",
            PaneId::TradingOrders => "Open orders",
            PaneId::OrdersBook => "Orders",
            PaneId::PortfolioFunds => "Funds",
            PaneId::DerivativesChain => "Chain",
            PaneId::OrdersGtt => "GTT",
            PaneId::OrdersAlerts => "Alerts",
            PaneId::PortfolioMf => "MF",
            PaneId::InvestBids => "Bids",
        }
    }

    /// A name that tells apart the panes whose titles are the same.
    pub fn full_name(self) -> &'static str {
        match self {
            PaneId::OverviewPositions => "Positions snapshot",
            PaneId::OverviewHoldings => "Holdings snapshot",
            PaneId::DerivativesChart => "Underlying chart",
            PaneId::DerivativesChain => "Option chain",
            _ => self.title(),
        }
    }

    /// The least width and height at which the pane is usable.
    pub fn minimum(self) -> (u16, u16) {
        match self {
            PaneId::TradingWatch => (32, 6),
            PaneId::TradingChart | PaneId::DerivativesChart | PaneId::DerivativesLeg => (40, 10),
            PaneId::TradingDepth => (28, 10),
            PaneId::DerivativesChain => (64, 10),
            PaneId::PortfolioFunds => (40, 8),
            PaneId::OverviewIndices | PaneId::OverviewMovers => (24, 4),
            PaneId::OverviewPositions
            | PaneId::OverviewHoldings
            | PaneId::TradingOrders
            | PaneId::PortfolioPositions
            | PaneId::PortfolioHoldings
            | PaneId::PortfolioMf
            | PaneId::OrdersBook
            | PaneId::OrdersGtt
            | PaneId::OrdersAlerts => (40, 6),
            // Its section tabs take three rows.
            PaneId::InvestBids => (40, 9),
        }
    }

    /// The panes that are a chart following another pane.
    pub const CHARTS: [PaneId; 3] = [
        PaneId::TradingChart,
        PaneId::DerivativesChart,
        PaneId::DerivativesLeg,
    ];

    pub fn is_chart(self) -> bool {
        Self::CHARTS.contains(&self)
    }

    pub fn preset(self) -> Preset {
        match self {
            PaneId::OverviewPositions
            | PaneId::OverviewHoldings
            | PaneId::OverviewIndices
            | PaneId::OverviewMovers => Preset::Overview,
            PaneId::TradingWatch
            | PaneId::TradingChart
            | PaneId::TradingDepth
            | PaneId::TradingOrders => Preset::Trading,
            PaneId::PortfolioPositions
            | PaneId::PortfolioMf
            | PaneId::PortfolioHoldings
            | PaneId::PortfolioFunds => Preset::Portfolio,
            PaneId::DerivativesChain | PaneId::DerivativesChart | PaneId::DerivativesLeg => {
                Preset::Derivatives
            }
            PaneId::OrdersBook | PaneId::OrdersGtt | PaneId::OrdersAlerts => Preset::Orders,
            PaneId::InvestBids => Preset::Invest,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    Kpi,
    Account,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Overview,
    Trading,
    Portfolio,
    Derivatives,
    Orders,
    Invest,
}

impl Preset {
    pub const ALL: [Preset; 6] = [
        Preset::Overview,
        Preset::Trading,
        Preset::Portfolio,
        Preset::Derivatives,
        Preset::Orders,
        Preset::Invest,
    ];

    pub const COUNT: usize = Self::ALL.len();

    fn index(self) -> usize {
        self as usize
    }

    pub fn title(self) -> &'static str {
        match self {
            Preset::Overview => "Overview",
            Preset::Trading => "Trading",
            Preset::Portfolio => "Portfolio",
            Preset::Derivatives => "Option Chain",
            Preset::Orders => "Orders",
            Preset::Invest => "IPO & Bids",
        }
    }

    #[cfg(test)]
    pub fn key(self) -> char {
        let at = Self::ALL
            .iter()
            .position(|preset| *preset == self)
            .unwrap_or(0);
        char::from(b'1' + u8::try_from(at).expect("bounded TUI value fits u8"))
    }

    pub fn from_key(key: char) -> Option<Preset> {
        let at = key.to_digit(10)?.checked_sub(1)?;
        Self::ALL.get(at as usize).copied()
    }

    pub fn config_token(self) -> &'static str {
        match self {
            Preset::Overview => "overview",
            Preset::Trading => "trading",
            Preset::Portfolio => "portfolio",
            Preset::Derivatives => "derivatives",
            Preset::Orders => "orders",
            Preset::Invest => "invest",
        }
    }

    pub fn from_config_token(token: &str) -> Option<Preset> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.config_token() == token)
    }

    pub fn panes(self) -> &'static [PaneId] {
        match self {
            Preset::Overview => &[
                PaneId::OverviewPositions,
                PaneId::OverviewHoldings,
                PaneId::OverviewIndices,
                PaneId::OverviewMovers,
            ],
            Preset::Trading => &[
                PaneId::TradingWatch,
                PaneId::TradingChart,
                PaneId::TradingDepth,
                PaneId::TradingOrders,
            ],
            Preset::Portfolio => &[
                PaneId::PortfolioPositions,
                PaneId::PortfolioMf,
                PaneId::PortfolioHoldings,
                PaneId::PortfolioFunds,
            ],
            Preset::Derivatives => &[
                PaneId::DerivativesChain,
                PaneId::DerivativesChart,
                PaneId::DerivativesLeg,
            ],
            Preset::Orders => &[PaneId::OrdersBook, PaneId::OrdersGtt, PaneId::OrdersAlerts],
            Preset::Invest => &[PaneId::InvestBids],
        }
    }

    pub fn default_focus(self) -> PaneId {
        match self {
            Preset::Overview => PaneId::OverviewPositions,
            Preset::Trading => PaneId::TradingWatch,
            Preset::Portfolio => PaneId::PortfolioPositions,
            Preset::Derivatives => PaneId::DerivativesChain,
            Preset::Orders => PaneId::OrdersBook,
            Preset::Invest => PaneId::InvestBids,
        }
    }
}

pub fn focus_next(order: &[PaneId], current: PaneId, delta: isize) -> PaneId {
    let Some(at) = order.iter().position(|pane| *pane == current) else {
        return current;
    };
    let len = order.len().cast_signed();
    let next = (at.cast_signed() + delta).rem_euclid(len);
    order[usize::try_from(next).expect("remainder is nonnegative")]
}

/// A workspace on screen: one of the presets, or one the user built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceId {
    Preset(Preset),
    Custom(Slot),
}

impl From<Preset> for WorkspaceId {
    fn from(preset: Preset) -> Self {
        WorkspaceId::Preset(preset)
    }
}

impl PartialEq<Preset> for WorkspaceId {
    fn eq(&self, preset: &Preset) -> bool {
        *self == WorkspaceId::Preset(*preset)
    }
}

impl WorkspaceId {
    const COUNT: usize = Preset::COUNT + Slot::COUNT;

    fn index(self) -> usize {
        match self {
            WorkspaceId::Preset(preset) => preset.index(),
            WorkspaceId::Custom(slot) => Preset::COUNT + slot.index(),
        }
    }

    pub fn key(self) -> char {
        char::from(b'1' + u8::try_from(self.index()).expect("bounded TUI value fits u8"))
    }

    pub fn from_key(key: char) -> Option<WorkspaceId> {
        Preset::from_key(key)
            .map(WorkspaceId::Preset)
            .or_else(|| Slot::from_key(key.encode_utf8(&mut [0; 4])).map(WorkspaceId::Custom))
    }

    pub fn config_token(self) -> &'static str {
        match self {
            WorkspaceId::Preset(preset) => preset.config_token(),
            WorkspaceId::Custom(slot) => slot.key(),
        }
    }

    pub fn from_config_token(token: &str) -> Option<WorkspaceId> {
        Preset::from_config_token(token)
            .map(WorkspaceId::Preset)
            .or_else(|| Slot::from_key(token).map(WorkspaceId::Custom))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Workspaces {
    focused: [Option<PaneId>; WorkspaceId::COUNT],
    maximized: [Option<PaneId>; WorkspaceId::COUNT],
    custom: [Option<Custom>; Slot::COUNT],
    /// Slots whose saved workspace cannot be read, so nothing may replace it.
    unreadable: [bool; Slot::COUNT],
}

impl Workspaces {
    pub fn custom(&self, slot: Slot) -> Option<&Custom> {
        self.custom[slot.index()].as_ref()
    }

    pub fn custom_mut(&mut self, slot: Slot) -> Option<&mut Custom> {
        self.custom[slot.index()].as_mut()
    }

    pub fn set_custom(&mut self, slot: Slot, custom: Custom) {
        self.forget_custom(slot);
        self.custom[slot.index()] = Some(custom);
    }

    pub fn forget_custom(&mut self, slot: Slot) {
        let at = WorkspaceId::Custom(slot).index();
        self.focused[at] = None;
        self.maximized[at] = None;
        self.custom[slot.index()] = None;
    }

    pub fn free_slot(&self) -> Option<Slot> {
        Slot::ALL
            .into_iter()
            .find(|slot| self.custom(*slot).is_none() && !self.is_unreadable(*slot))
    }

    pub fn is_unreadable(&self, slot: Slot) -> bool {
        self.unreadable[slot.index()]
    }

    pub fn load(&mut self, saved: Vec<(Slot, Option<Custom>)>) {
        for (slot, custom) in saved {
            match custom {
                Some(custom) => self.set_custom(slot, custom),
                None => self.unreadable[slot.index()] = true,
            }
        }
    }

    pub fn customs(&self) -> impl Iterator<Item = (Slot, &Custom)> {
        Slot::ALL
            .into_iter()
            .filter_map(|slot| Some((slot, self.custom(slot)?)))
    }

    /// Every workspace there is, in strip order.
    pub fn ids(&self) -> Vec<WorkspaceId> {
        Preset::ALL
            .into_iter()
            .map(WorkspaceId::Preset)
            .chain(self.customs().map(|(slot, _)| WorkspaceId::Custom(slot)))
            .collect()
    }

    pub fn exists(&self, id: WorkspaceId) -> bool {
        match id {
            WorkspaceId::Preset(_) => true,
            WorkspaceId::Custom(slot) => self.custom(slot).is_some(),
        }
    }

    pub fn cycle(&self, id: WorkspaceId, delta: isize) -> WorkspaceId {
        let ids = self.ids();
        let at = ids.iter().position(|other| *other == id).unwrap_or(0);
        ids[(at.cast_signed() + delta).rem_euclid(ids.len().cast_signed()) as usize]
    }

    pub fn title(&self, id: WorkspaceId) -> &str {
        match id {
            WorkspaceId::Preset(preset) => preset.title(),
            WorkspaceId::Custom(slot) => self.custom(slot).map_or("", Custom::name),
        }
    }

    /// The panes of a workspace, in `Tab` order.
    pub fn panes(&self, id: impl Into<WorkspaceId>) -> &[PaneId] {
        match id.into() {
            WorkspaceId::Preset(preset) => preset.panes(),
            WorkspaceId::Custom(slot) => self.custom(slot).map_or(&[], Custom::panes),
        }
    }

    pub fn contains(&self, id: impl Into<WorkspaceId>, pane: PaneId) -> bool {
        self.panes(id).contains(&pane)
    }

    pub fn focused(&self, id: impl Into<WorkspaceId>) -> PaneId {
        let id = id.into();
        self.focused[id.index()]
            .filter(|pane| self.contains(id, *pane))
            .unwrap_or_else(|| match id {
                WorkspaceId::Preset(preset) => preset.default_focus(),
                WorkspaceId::Custom(_) => self
                    .panes(id)
                    .first()
                    .copied()
                    .unwrap_or(PaneId::TradingWatch),
            })
    }

    pub fn focus(&mut self, id: impl Into<WorkspaceId>, pane: PaneId) -> bool {
        let id = id.into();
        if !self.contains(id, pane) || self.focused[id.index()] == Some(pane) {
            return false;
        }
        self.focused[id.index()] = Some(pane);
        true
    }

    pub fn restore(
        &mut self,
        id: impl Into<WorkspaceId>,
        focused: Option<PaneId>,
        maximized: Option<PaneId>,
    ) {
        let id = id.into();
        let focused = focused.filter(|pane| self.contains(id, *pane));
        let maximized = maximized.filter(|pane| self.contains(id, *pane));
        // Keys act on the focused pane, so it must be the one on screen.
        self.focused[id.index()] = maximized.or(focused);
        self.maximized[id.index()] = maximized;
    }

    pub fn maximized(&self, id: impl Into<WorkspaceId>) -> Option<PaneId> {
        let id = id.into();
        self.maximized[id.index()].filter(|pane| self.contains(id, *pane))
    }

    pub fn toggle_maximize(&mut self, id: impl Into<WorkspaceId>, pane: PaneId) -> Option<PaneId> {
        let id = id.into();
        if !self.contains(id, pane) {
            return self.maximized[id.index()];
        }
        let next = if self.maximized[id.index()] == Some(pane) {
            None
        } else {
            self.focused[id.index()] = Some(pane);
            Some(pane)
        };
        self.maximized[id.index()] = next;
        next
    }

    pub fn clear_maximize(&mut self, id: impl Into<WorkspaceId>) -> bool {
        self.maximized[id.into().index()].take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::super::custom::{Custom, Slot, Template};
    use super::{PaneId, Preset, WorkspaceId, Workspaces, focus_next};

    #[test]
    fn every_registry_entry_has_a_distinct_slot_name_and_token() {
        let mut tokens: Vec<&str> = Preset::ALL.into_iter().map(Preset::config_token).collect();
        tokens.sort_unstable();
        tokens.dedup();
        assert_eq!(
            tokens.len(),
            Preset::COUNT,
            "two entries share a config key"
        );

        assert_eq!(
            Preset::ALL,
            [
                Preset::Overview,
                Preset::Trading,
                Preset::Portfolio,
                Preset::Derivatives,
                Preset::Orders,
                Preset::Invest,
            ]
        );
    }

    #[test]
    fn the_number_keys_follow_the_strip() {
        for (at, preset) in Preset::ALL.into_iter().enumerate() {
            let key = char::from_digit(
                u32::try_from(at).expect("bounded TUI value fits u32") + 1,
                10,
            )
            .unwrap();
            assert_eq!(preset.key(), key);
            assert_eq!(Preset::from_key(key), Some(preset));
        }
        for key in ['0', '7', '8', '9', 'a'] {
            assert_eq!(Preset::from_key(key), None, "{key} selects nothing");
        }
    }

    #[test]
    fn every_pane_has_one_workspace_and_a_distinct_token() {
        let panes: Vec<PaneId> = Preset::ALL
            .into_iter()
            .flat_map(Preset::panes)
            .copied()
            .collect();
        let mut tokens: Vec<&str> = panes.iter().map(|pane| pane.config_token()).collect();
        tokens.sort_unstable();
        tokens.dedup();
        assert_eq!(tokens.len(), panes.len(), "two panes share a config key");
        assert_eq!(panes.len(), PaneId::ALL.len(), "a pane cannot be picked");
        for pane in panes {
            let preset = pane.preset();
            assert!(preset.panes().contains(&pane), "{pane:?}");
            assert_eq!(PaneId::from_token(pane.config_token()), Some(pane));
        }
    }

    fn with_custom(slot: Slot) -> Workspaces {
        let mut workspaces = Workspaces::default();
        let tree = Template::Simple.tree().expect("Simple has a layout");
        workspaces.set_custom(slot, Custom::new("Mine".into(), tree));
        workspaces
    }

    #[test]
    fn cycling_walks_the_strip_in_both_directions_and_wraps() {
        let workspaces = Workspaces::default();
        let cycle = |from: Preset, delta| workspaces.cycle(from.into(), delta);
        assert_eq!(cycle(Preset::Overview, 1), Preset::Trading);
        assert_eq!(cycle(Preset::Overview, -1), Preset::Invest);
        assert_eq!(cycle(Preset::Invest, 1), Preset::Overview);
        assert_eq!(cycle(Preset::Derivatives, 1), Preset::Orders);
        assert_eq!(
            cycle(Preset::Trading, Preset::COUNT.cast_signed()),
            Preset::Trading
        );

        let last = Slot::ALL[2];
        let workspaces = with_custom(last);
        let custom = WorkspaceId::Custom(last);
        assert_eq!(workspaces.cycle(Preset::Invest.into(), 1), custom);
        assert_eq!(workspaces.cycle(custom, 1), Preset::Overview);
    }

    #[test]
    fn every_workspace_has_its_own_number_key_and_token() {
        let ids: Vec<WorkspaceId> = ('0'..='9').filter_map(WorkspaceId::from_key).collect();
        assert_eq!(ids.len(), WorkspaceId::COUNT);
        for (at, id) in ids.into_iter().enumerate() {
            assert_eq!(id.index(), at);
            assert_eq!(WorkspaceId::from_key(id.key()), Some(id));
            assert_eq!(WorkspaceId::from_config_token(id.config_token()), Some(id));
        }
    }

    #[test]
    fn a_custom_workspace_forgets_the_focus_of_a_pane_it_lost() {
        let slot = Slot::ALL[1];
        let mut workspaces = with_custom(slot);
        let id = WorkspaceId::Custom(slot);
        assert_eq!(workspaces.focused(id), PaneId::TradingWatch);
        workspaces.toggle_maximize(id, PaneId::TradingChart);
        workspaces
            .custom_mut(slot)
            .unwrap()
            .edit(|tree| tree.remove(PaneId::TradingChart));
        assert_eq!(workspaces.focused(id), PaneId::TradingWatch);
        assert_eq!(workspaces.maximized(id), None);
    }

    #[test]
    fn every_pane_a_preset_draws_can_take_its_focus() {
        for preset in Preset::ALL {
            let panes = preset.panes();
            assert!(!panes.is_empty(), "{preset:?} defines no pane");
            assert!(panes.contains(&preset.default_focus()));
        }
    }

    #[test]
    fn the_overview_cycles_all_four_of_its_panes() {
        assert_eq!(
            Preset::Overview.panes(),
            [
                PaneId::OverviewPositions,
                PaneId::OverviewHoldings,
                PaneId::OverviewIndices,
                PaneId::OverviewMovers,
            ]
        );
    }

    #[test]
    fn focus_walks_the_cycle_order_in_both_directions_and_wraps() {
        let order = Preset::Overview.panes();
        assert_eq!(
            focus_next(order, PaneId::OverviewPositions, 1),
            PaneId::OverviewHoldings
        );
        assert_eq!(
            focus_next(order, PaneId::OverviewMovers, 1),
            PaneId::OverviewPositions
        );
        assert_eq!(
            focus_next(order, PaneId::OverviewPositions, -1),
            PaneId::OverviewMovers
        );
        assert_eq!(
            focus_next(order, PaneId::TradingWatch, 1),
            PaneId::TradingWatch
        );
        assert_eq!(
            focus_next(&[], PaneId::OverviewPositions, 1),
            PaneId::OverviewPositions
        );
    }

    #[test]
    fn each_workspace_remembers_its_own_focus() {
        let mut workspaces = Workspaces::default();
        assert_eq!(
            workspaces.focused(Preset::Overview),
            PaneId::OverviewPositions
        );
        workspaces.focus(
            Preset::Overview,
            focus_next(
                Preset::Overview.panes(),
                workspaces.focused(Preset::Overview),
                1,
            ),
        );
        assert_eq!(
            workspaces.focused(Preset::Overview),
            PaneId::OverviewHoldings
        );
        assert_eq!(workspaces.focused(Preset::Trading), PaneId::TradingWatch);
        assert_eq!(
            workspaces.focused(Preset::Overview),
            PaneId::OverviewHoldings
        );
    }

    #[test]
    fn a_pane_a_preset_does_not_define_cannot_take_its_focus() {
        let mut workspaces = Workspaces::default();
        workspaces.focus(Preset::Overview, PaneId::TradingWatch);
        assert_eq!(
            workspaces.focused(Preset::Overview),
            PaneId::OverviewPositions
        );
        workspaces.focus(Preset::Overview, PaneId::OverviewMovers);
        assert_eq!(workspaces.focused(Preset::Overview), PaneId::OverviewMovers);
    }
}
