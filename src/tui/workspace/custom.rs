//! Workspaces the user builds. They sit after the presets, on the keys the
//! presets leave free.

use super::tree::{Extent, Node};
use super::{Divider, PaneId};
use crate::tui::format;
use crate::tui::split::Axis;

/// The place of a custom workspace. It keeps its key when another is deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot(u8);

impl Slot {
    pub const COUNT: usize = 3;
    pub const ALL: [Slot; Self::COUNT] = [Slot(0), Slot(1), Slot(2)];

    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    /// The number key that opens it, which also names it in `tui.json`.
    pub fn key(self) -> &'static str {
        ["7", "8", "9"][self.index()]
    }

    pub fn from_key(key: &str) -> Option<Slot> {
        Self::ALL.into_iter().find(|slot| slot.key() == key)
    }
}

/// A share is out of this many.
pub const WHOLE: u16 = 10_000;
pub const HALF: u16 = WHOLE / 2;
const SHARE_MIN: u16 = WHOLE / 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tree {
    Pane(PaneId),
    Split {
        axis: Axis,
        /// What the first child takes of the split.
        share: u16,
        children: Box<[Tree; 2]>,
    },
}

impl Tree {
    pub fn split(axis: Axis, share: u16, first: Tree, second: Tree) -> Tree {
        Tree::Split {
            axis,
            share: clamp_share(share),
            children: Box::new([first, second]),
        }
    }

    pub fn panes(&self) -> Vec<PaneId> {
        match self {
            Tree::Pane(pane) => vec![*pane],
            Tree::Split { children, .. } => children.iter().flat_map(Tree::panes).collect(),
        }
    }

    fn leaf_mut(&mut self, pane: PaneId) -> Option<&mut Tree> {
        match self {
            Tree::Pane(found) if *found == pane => Some(self),
            Tree::Pane(_) => None,
            Tree::Split { children, .. } => {
                children.iter_mut().find_map(|child| child.leaf_mut(pane))
            }
        }
    }

    /// Puts `pane` after `at`, in half of its space. A pane that is already
    /// in the tree moves.
    pub fn insert(&mut self, at: PaneId, axis: Axis, pane: PaneId) -> bool {
        if at == pane || self.leaf_mut(at).is_none() {
            return false;
        }
        self.remove(pane);
        let Some(leaf) = self.leaf_mut(at) else {
            return false;
        };
        *leaf = Tree::split(axis, HALF, Tree::Pane(at), Tree::Pane(pane));
        true
    }

    /// Shows `pane` where `at` was. A pane that is already in the tree swaps
    /// places with it.
    pub fn replace(&mut self, at: PaneId, pane: PaneId) -> bool {
        if at == pane || self.leaf_mut(at).is_none() {
            return false;
        }
        self.rename_leaves(&|leaf| match leaf {
            leaf if leaf == at => pane,
            leaf if leaf == pane => at,
            leaf => leaf,
        });
        true
    }

    fn rename_leaves(&mut self, name: &impl Fn(PaneId) -> PaneId) {
        match self {
            Tree::Pane(pane) => *pane = name(*pane),
            Tree::Split { children, .. } => {
                for child in children.iter_mut() {
                    child.rename_leaves(name);
                }
            }
        }
    }

    /// Gives a pane's space to its neighbour. The last pane stays.
    pub fn remove(&mut self, pane: PaneId) -> bool {
        let Tree::Split { children, .. } = self else {
            return false;
        };
        for at in 0..2 {
            if children[at] == Tree::Pane(pane) {
                let kept = std::mem::replace(&mut children[1 - at], Tree::Pane(pane));
                *self = kept;
                return true;
            }
        }
        children.iter_mut().any(|child| child.remove(pane))
    }

    /// The share of the split numbered `node`, counting from the root and
    /// first child first.
    fn share_mut(&mut self, node: &mut usize) -> Option<&mut u16> {
        let Tree::Split {
            share, children, ..
        } = self
        else {
            return None;
        };
        if *node == 0 {
            return Some(share);
        }
        *node -= 1;
        children.iter_mut().find_map(|child| child.share_mut(node))
    }

    pub fn set_ratio(&mut self, mut node: usize, ratio: f32) {
        if let Some(share) = self.share_mut(&mut node)
            && let Some(want) = share_of(f64::from(ratio))
        {
            *share = want;
        }
    }

    /// Gives both sides of every split the same space. False when they had it.
    pub fn even_out(&mut self) -> bool {
        let Tree::Split {
            share, children, ..
        } = self
        else {
            return false;
        };
        let mut changed = *share != HALF;
        *share = HALF;
        for child in children.iter_mut() {
            changed |= child.even_out();
        }
        changed
    }

    /// The least width and height that show every pane at a usable size.
    pub fn minimum(&self) -> (u16, u16) {
        match self {
            Tree::Pane(pane) => pane.minimum(),
            Tree::Split { axis, children, .. } => {
                let (one, two) = (children[0].minimum(), children[1].minimum());
                match axis {
                    Axis::Horizontal => (one.0 + two.0, one.1.max(two.1)),
                    Axis::Vertical => (one.0.max(two.0), one.1 + two.1),
                }
            }
        }
    }

    pub(super) fn node(&self, slot: Slot) -> Node {
        self.numbered(slot, &mut 0)
    }

    fn numbered(&self, slot: Slot, next: &mut u8) -> Node {
        match self {
            Tree::Pane(pane) => Node::Leaf(*pane),
            Tree::Split {
                axis,
                share,
                children,
            } => {
                let node = *next;
                *next += 1;
                let (one, two) = (children[0].minimum(), children[1].minimum());
                Node::Split {
                    split: Some(Divider::Custom {
                        slot,
                        node,
                        axis: *axis,
                    }),
                    axis: *axis,
                    first: Extent::Ratio {
                        bps: *share,
                        minimums: match axis {
                            Axis::Horizontal => (one.0, two.0),
                            Axis::Vertical => (one.1, two.1),
                        },
                    },
                    children: (
                        Box::new(children[0].numbered(slot, next)),
                        Box::new(children[1].numbered(slot, next)),
                    ),
                }
            }
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Tree::Pane(pane) => serde_json::json!(pane.config_token()),
            Tree::Split {
                axis,
                share,
                children,
            } => serde_json::json!({
                "split": axis_token(*axis),
                "ratio": f64::from(*share) / f64::from(WHOLE),
                "panes": [children[0].to_json(), children[1].to_json()],
            }),
        }
    }

    /// Reads a saved tree. A pane this build does not know, or a second copy
    /// of one, leaves its space to its neighbour.
    pub fn from_json(value: &serde_json::Value) -> Option<Tree> {
        Self::read(value, &mut Vec::new())
    }

    fn read(value: &serde_json::Value, seen: &mut Vec<PaneId>) -> Option<Tree> {
        if let Some(token) = value.as_str() {
            let pane = PaneId::from_token(token).filter(|pane| !seen.contains(pane))?;
            seen.push(pane);
            return Some(Tree::Pane(pane));
        }
        let panes = value.get("panes")?.as_array()?;
        let mut children = panes
            .iter()
            .take(2)
            .filter_map(|pane| Self::read(pane, seen));
        let (Some(first), second) = (children.next(), children.next()) else {
            return None;
        };
        let Some(second) = second else {
            return Some(first);
        };
        let axis = match value.get("split").and_then(serde_json::Value::as_str) {
            Some("below") => Axis::Vertical,
            _ => Axis::Horizontal,
        };
        let share = value
            .get("ratio")
            .and_then(serde_json::Value::as_f64)
            .and_then(share_of)
            .unwrap_or(HALF);
        Some(Tree::split(axis, share, first, second))
    }
}

fn axis_token(axis: Axis) -> &'static str {
    match axis {
        Axis::Horizontal => "right",
        Axis::Vertical => "below",
    }
}

fn clamp_share(share: u16) -> u16 {
    share.clamp(SHARE_MIN, WHOLE - SHARE_MIN)
}

pub(super) fn share_of(ratio: f64) -> Option<u16> {
    if !ratio.is_finite() {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a ratio clamped to 0..=1 is a share that fits u16"
    )]
    let share = (ratio.clamp(0.0, 1.0) * f64::from(WHOLE)).round() as u16;
    Some(clamp_share(share))
}

/// The widest name: tabs share one line with the connection status.
pub const NAME_CELLS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Custom {
    name: String,
    tree: Tree,
    /// The tree's panes, in `Tab` order.
    panes: Vec<PaneId>,
    /// Its entry in `tui.json` as last read or written, null before that.
    saved: serde_json::Value,
}

/// Whether `Tree::from_json` leaves out part of a layout.
fn has_unknown_panes(layout: &serde_json::Value) -> bool {
    if let Some(token) = layout.as_str() {
        return PaneId::from_token(token).is_none();
    }
    match layout.get("panes").and_then(serde_json::Value::as_array) {
        Some(panes) => panes.len() > 2 || panes.iter().any(has_unknown_panes),
        None => true,
    }
}

fn readable_name(saved: &str) -> String {
    let mut name = String::new();
    for c in saved.trim().chars().filter(|c| !c.is_control()) {
        name.push(c);
        if format::display_width(&name) > NAME_CELLS {
            name.pop();
            break;
        }
    }
    name
}

impl Custom {
    pub fn new(name: String, tree: Tree) -> Self {
        let panes = tree.panes();
        Self {
            name,
            tree,
            panes,
            saved: serde_json::Value::Null,
        }
    }

    /// Reads an entry of `tui.json`, or nothing if it has no pane to show.
    pub fn from_saved(slot: Slot, saved: &serde_json::Value) -> Option<Self> {
        let tree = Tree::from_json(saved.get("layout")?)?;
        let name = saved.get("name").and_then(serde_json::Value::as_str);
        let name = match readable_name(name.unwrap_or_default()) {
            name if name.is_empty() => format!("Custom {}", slot.key()),
            name => name,
        };
        Some(Self {
            saved: saved.clone(),
            ..Self::new(name, tree)
        })
    }

    pub fn saved(&self) -> &serde_json::Value {
        &self.saved
    }

    pub fn set_saved(&mut self, entry: serde_json::Value) {
        self.saved = entry;
    }

    /// The entry to write. It keeps what a newer version saved: other fields,
    /// and a layout whose panes this version cannot all show.
    pub fn to_saved(&self) -> Result<serde_json::Value, String> {
        let mut entry = self.saved.as_object().cloned().unwrap_or_default();
        entry.insert("name".into(), self.name.clone().into());
        let layout = entry.get("layout");
        if layout.and_then(Tree::from_json).as_ref() != Some(&self.tree) {
            if layout.is_some_and(has_unknown_panes) {
                return Err("it has panes this version cannot show".to_string());
            }
            entry.insert("layout".into(), self.tree.to_json());
        }
        Ok(entry.into())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn rename(&mut self, name: String) {
        self.name = name;
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn panes(&self) -> &[PaneId] {
        &self.panes
    }

    /// Changes the layout. `change` says whether it did anything.
    pub fn edit(&mut self, change: impl FnOnce(&mut Tree) -> bool) -> bool {
        let changed = change(&mut self.tree);
        self.panes = self.tree.panes();
        changed
    }
}

/// What a new workspace starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Current,
    Trade,
    Invest,
    Scalper,
    Simple,
    Blank,
}

impl Template {
    pub const ALL: [Template; 6] = [
        Template::Current,
        Template::Trade,
        Template::Invest,
        Template::Scalper,
        Template::Simple,
        Template::Blank,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Template::Current => "Copy of this workspace",
            Template::Trade => "Trade",
            Template::Invest => "Invest",
            Template::Scalper => "Scalper",
            Template::Simple => "Simple",
            Template::Blank => "Blank",
        }
    }

    /// The layout it starts with. `Current` has none of its own.
    pub fn tree(self) -> Option<Tree> {
        let pane = Tree::Pane;
        let right = |share, one, two| Tree::split(Axis::Horizontal, share, one, two);
        let below = |share, one, two| Tree::split(Axis::Vertical, share, one, two);
        Some(match self {
            Template::Current => return None,
            Template::Trade => right(
                3_000,
                pane(PaneId::TradingWatch),
                below(
                    6_000,
                    pane(PaneId::TradingChart),
                    right(
                        HALF,
                        pane(PaneId::PortfolioPositions),
                        pane(PaneId::OrdersBook),
                    ),
                ),
            ),
            Template::Invest => right(
                6_000,
                below(
                    6_000,
                    pane(PaneId::PortfolioHoldings),
                    pane(PaneId::PortfolioMf),
                ),
                below(
                    6_000,
                    pane(PaneId::TradingWatch),
                    pane(PaneId::PortfolioFunds),
                ),
            ),
            Template::Scalper => right(
                5_500,
                pane(PaneId::DerivativesChain),
                below(
                    4_500,
                    pane(PaneId::DerivativesLeg),
                    below(
                        HALF,
                        pane(PaneId::PortfolioPositions),
                        pane(PaneId::TradingOrders),
                    ),
                ),
            ),
            Template::Simple => right(
                3_500,
                pane(PaneId::TradingWatch),
                pane(PaneId::TradingChart),
            ),
            Template::Blank => pane(PaneId::TradingWatch),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Custom, HALF, PaneId, Slot, Template, Tree};
    use crate::tui::split::{Axis, SplitRatios};
    use crate::tui::workspace::{WorkspaceId, Workspaces};
    use proptest::prelude::*;
    use ratatui::layout::Rect;

    const WATCH: PaneId = PaneId::TradingWatch;
    const CHART: PaneId = PaneId::TradingChart;
    const DEPTH: PaneId = PaneId::TradingDepth;

    #[derive(Debug, Clone)]
    enum Edit {
        Insert(usize, Axis, usize),
        Replace(usize, usize),
        Remove(usize),
        Drag(usize, f32),
    }

    fn edit() -> impl Strategy<Value = Edit> {
        let pane = 0..PaneId::ALL.len();
        let axis = prop_oneof![Just(Axis::Horizontal), Just(Axis::Vertical)];
        prop_oneof![
            3 => (any::<usize>(), axis, pane.clone()).prop_map(|(at, axis, new)| Edit::Insert(at, axis, new)),
            1 => (any::<usize>(), pane).prop_map(|(at, new)| Edit::Replace(at, new)),
            1 => any::<usize>().prop_map(Edit::Remove),
            1 => (0..20usize, 0.0f32..=1.0).prop_map(|(node, ratio)| Edit::Drag(node, ratio)),
        ]
    }

    fn edited(edits: Vec<Edit>) -> Tree {
        let mut tree = Tree::Pane(WATCH);
        for edit in edits {
            let panes = tree.panes();
            let pick = |at: usize| panes[at % panes.len()];
            match edit {
                Edit::Insert(at, axis, new) => {
                    tree.insert(pick(at), axis, PaneId::ALL[new]);
                }
                Edit::Replace(at, new) => {
                    tree.replace(pick(at), PaneId::ALL[new]);
                }
                Edit::Remove(at) => {
                    tree.remove(pick(at));
                }
                Edit::Drag(node, ratio) => tree.set_ratio(node, ratio),
            }
        }
        tree
    }

    fn resolved(tree: &Tree, body: Rect) -> Vec<(PaneId, Rect)> {
        let mut workspaces = Workspaces::default();
        workspaces.set_custom(Slot::ALL[0], Custom::new("Mine".into(), tree.clone()));
        workspaces
            .resolve(
                WorkspaceId::Custom(Slot::ALL[0]),
                body,
                &SplitRatios::default(),
                None,
            )
            .panes()
            .iter()
            .map(|pane| (pane.id, pane.outer))
            .collect()
    }

    proptest! {
        #[test]
        fn any_run_of_edits_keeps_each_pane_once_and_survives_saving(
            edits in prop::collection::vec(edit(), 0..40),
        ) {
            let tree = edited(edits);
            let mut panes = tree.panes();
            prop_assert!(!panes.is_empty());
            let shown = panes.len();
            panes.sort_by_key(|pane| pane.config_token());
            panes.dedup();
            prop_assert_eq!(panes.len(), shown, "a pane is shown twice: {:?}", tree);
            prop_assert_eq!(Tree::from_json(&tree.to_json()), Some(tree));
        }

        #[test]
        fn a_body_with_room_shows_every_pane_at_its_minimum_and_leaves_no_gap(
            edits in prop::collection::vec(edit(), 0..12),
            (extra_w, extra_h) in (0u16..60, 0u16..30),
        ) {
            let tree = edited(edits);
            let (width, height) = tree.minimum();
            let body = Rect::new(3, 1, width + extra_w, height + extra_h);
            let drawn = resolved(&tree, body);
            prop_assert_eq!(drawn.len(), tree.panes().len());
            let mut area = 0;
            for (at, (pane, rect)) in drawn.iter().enumerate() {
                let (min_w, min_h) = pane.minimum();
                prop_assert!(rect.width >= min_w && rect.height >= min_h, "{pane:?} {rect:?}");
                prop_assert_eq!(rect.intersection(body), *rect);
                area += rect.area();
                for (_, other) in &drawn[at + 1..] {
                    prop_assert!(rect.intersection(*other).is_empty());
                }
            }
            prop_assert_eq!(area, body.area());
        }
    }

    #[test]
    fn adding_a_pane_splits_the_one_it_is_added_to() {
        let mut tree = Tree::Pane(WATCH);
        assert!(tree.insert(WATCH, Axis::Horizontal, CHART));
        assert!(tree.insert(CHART, Axis::Vertical, DEPTH));
        assert_eq!(tree.panes(), [WATCH, CHART, DEPTH]);

        assert!(tree.insert(WATCH, Axis::Vertical, CHART), "a pane can move");
        assert_eq!(tree.panes(), [WATCH, CHART, DEPTH]);
        let drawn = resolved(&tree, Rect::new(0, 0, 160, 45));
        assert_eq!(drawn[0].1.x, drawn[1].1.x, "the chart is now under Watch");
        assert_eq!(drawn[2].1.height, 45, "and Depth has its column");

        assert!(!tree.insert(WATCH, Axis::Vertical, WATCH));
        assert!(!tree.insert(PaneId::InvestBids, Axis::Vertical, CHART));
        assert_eq!(tree.panes(), [WATCH, CHART, DEPTH], "nothing was lost");
    }

    #[test]
    fn replacing_with_a_pane_on_screen_swaps_the_two() {
        let mut tree = Template::Simple.tree().unwrap();
        assert!(tree.replace(WATCH, CHART));
        assert_eq!(tree.panes(), [CHART, WATCH]);
        assert!(tree.replace(WATCH, DEPTH));
        assert_eq!(tree.panes(), [CHART, DEPTH]);
    }

    #[test]
    fn the_last_pane_cannot_be_removed() {
        let mut tree = Template::Simple.tree().unwrap();
        assert!(!tree.remove(DEPTH));
        assert!(tree.remove(WATCH));
        assert_eq!(tree, Tree::Pane(CHART));
        assert!(!tree.remove(CHART));
    }

    #[test]
    fn a_saved_layout_drops_only_what_this_build_cannot_show() {
        let read = |json| Tree::from_json(&json).map(|tree| tree.panes());
        assert_eq!(
            read(serde_json::json!({
                "split": "right", "ratio": 0.3, "panes": [
                    "trading.watch",
                    {"split": "below", "panes": ["later.pane", "trading.chart"]}
                ]
            })),
            Some(vec![WATCH, CHART])
        );
        assert_eq!(
            read(serde_json::json!({"panes": ["trading.watch", "trading.watch"]})),
            Some(vec![WATCH])
        );
        for unreadable in [
            serde_json::json!(null),
            serde_json::json!({"panes": []}),
            serde_json::json!("later.pane"),
        ] {
            assert_eq!(read(unreadable), None);
        }
    }

    #[test]
    fn evening_out_reports_whether_it_moved_a_divider() {
        let mut tree = Template::Trade.tree().unwrap();
        assert!(tree.even_out());
        assert!(!tree.even_out());
        tree.set_ratio(1, 0.75);
        let Tree::Split {
            children, share, ..
        } = &tree
        else {
            panic!("Trade is split");
        };
        assert_eq!(*share, HALF);
        assert!(matches!(children[1], Tree::Split { share: 7_500, .. }));
    }

    #[test]
    fn every_template_fits_a_120_by_35_terminal() {
        for template in Template::ALL {
            let Some(tree) = template.tree() else {
                continue;
            };
            let (width, height) = tree.minimum();
            assert!(
                width <= 120 && height <= 33,
                "{template:?} {width}x{height}"
            );
        }
    }
}
