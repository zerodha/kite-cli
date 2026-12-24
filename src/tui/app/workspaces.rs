//! Making and changing custom workspaces.

use super::{App, Modal, ToastLevel, settings};
use crate::tui::format;
use crate::tui::palette::{PaneCmd, WORKSPACE_VERBS, WorkspaceCmd};
use crate::tui::ticket::{ConfirmState, PendingAction};
use crate::tui::workspace::{Custom, NAME_CELLS, PaneId, Preset, Slot, Template, WorkspaceId};

const PRESET_IS_FIXED: &str =
    "built-in workspaces keep their panes, :workspace new NAME copies one";

impl App {
    /// The custom workspace on screen.
    pub(in crate::tui::app) fn open_custom(&self) -> Option<(Slot, &Custom)> {
        match self.workspace {
            WorkspaceId::Preset(_) => None,
            WorkspaceId::Custom(slot) => Some((slot, self.workspaces.custom(slot)?)),
        }
    }

    /// The workspaces whose name starts with `query`.
    pub(in crate::tui::app) fn workspaces_named(&self, query: &str) -> Vec<WorkspaceId> {
        let lower = query.to_lowercase();
        let mut found: Vec<WorkspaceId> = crate::tui::palette::workspace_matches(query)
            .map(WorkspaceId::Preset)
            .chain(
                self.workspaces
                    .customs()
                    .filter(|(_, custom)| custom.name().to_lowercase().starts_with(&lower))
                    .map(|(slot, _)| WorkspaceId::Custom(slot)),
            )
            .collect();
        found.sort_by_key(|id| self.workspaces.title(*id).to_lowercase() != lower);
        found
    }

    /// Why a workspace cannot take this name. `keep` is the one being renamed.
    pub(in crate::tui::app) fn workspace_name_issue(
        &self,
        name: &str,
        keep: Option<Slot>,
    ) -> Option<String> {
        let first = name.split_whitespace().next().unwrap_or_default();
        if let Some(verb) = WORKSPACE_VERBS
            .into_iter()
            .find(|verb| verb.eq_ignore_ascii_case(first))
        {
            return Some(format!("a name cannot start with \"{verb}\""));
        }
        if format::display_width(name) > NAME_CELLS {
            return Some(format!("a name can be {NAME_CELLS} characters long"));
        }
        let taken = Preset::ALL.into_iter().any(|preset| {
            preset.title().eq_ignore_ascii_case(name)
                || preset.config_token().eq_ignore_ascii_case(name)
        }) || self.workspaces.customs().any(|(slot, custom)| {
            Some(slot) != keep && custom.name().to_lowercase() == name.to_lowercase()
        });
        taken.then(|| format!("there is already a workspace named {name}"))
    }

    pub(in crate::tui::app) fn exec_workspace(&mut self, cmd: WorkspaceCmd) {
        match cmd {
            WorkspaceCmd::Open { slot, .. } => self.switch_workspace(WorkspaceId::Custom(slot)),
            WorkspaceCmd::New { name, template } => self.new_workspace(&name, template),
            WorkspaceCmd::Rename(name) => {
                let WorkspaceId::Custom(slot) = self.workspace else {
                    self.toast(ToastLevel::Info, PRESET_IS_FIXED);
                    return;
                };
                if let Some(custom) = self.workspaces.custom_mut(slot) {
                    custom.rename(name.clone());
                }
                match self.save_layout(slot) {
                    Ok(()) => self.toast(ToastLevel::Success, format!("workspace: {name}")),
                    Err(err) => self.toast_error(format!("workspace renamed but not saved: {err}")),
                }
            }
            WorkspaceCmd::Delete => {
                let Some((slot, custom)) = self.open_custom() else {
                    self.toast(ToastLevel::Info, PRESET_IS_FIXED);
                    return;
                };
                let name = custom.name().to_string();
                let panes: Vec<&str> = custom.panes().iter().map(|pane| pane.title()).collect();
                let lines = vec![
                    ("Workspace".to_string(), name.clone()),
                    ("Panes".to_string(), panes.join(" · ")),
                ];
                self.modals
                    .push(Modal::Confirm(Box::new(ConfirmState::plain(
                        "Delete workspace".to_string(),
                        lines,
                        PendingAction::DeleteWorkspace { slot, name },
                    ))));
            }
        }
    }

    fn new_workspace(&mut self, name: &str, template: Template) {
        let Some(slot) = self.workspaces.free_slot() else {
            self.toast_error("every workspace key is taken, delete a workspace first".to_string());
            return;
        };
        let focused = self.focused_pane();
        let tree = template
            .tree()
            .unwrap_or_else(|| self.workspaces.tree(self.workspace, &self.splits));
        let mut custom = Custom::new(name.to_string(), tree);
        if let Some(path) = self.settings_file() {
            match settings::save_custom_workspace(&path, slot, &custom) {
                Ok(entry) => custom.set_saved(entry),
                Err(err) => {
                    self.toast_error(format!("workspace not made: {err}"));
                    return;
                }
            }
        }
        self.workspaces.set_custom(slot, custom);
        let id = WorkspaceId::Custom(slot);
        self.switch_workspace(id);
        self.focus_pane(focused);
        self.toast(
            ToastLevel::Success,
            format!(
                "workspace {name} is on {} · Ctrl-K changes its panes",
                id.key()
            ),
        );
    }

    pub(in crate::tui::app) fn delete_workspace(&mut self, slot: Slot, name: &str) {
        if let Some(path) = self.settings_file()
            && let Some(custom) = self.workspaces.custom(slot)
            && let Err(err) = settings::delete_custom_workspace(&path, slot, custom)
        {
            self.toast_error(format!("workspace not deleted: {err}"));
            return;
        }
        // Forgotten first, so that leaving it does not save its focus again.
        self.workspaces.forget_custom(slot);
        if self.workspace == WorkspaceId::Custom(slot) {
            self.switch_workspace(Preset::Overview);
        }
        self.hit.borrow_mut().invalidate();
        self.toast(ToastLevel::Success, format!("workspace {name} deleted"));
    }

    pub(in crate::tui::app) fn exec_pane(&mut self, cmd: PaneCmd) {
        let WorkspaceId::Custom(slot) = self.workspace else {
            self.toast(ToastLevel::Info, PRESET_IS_FIXED);
            return;
        };
        // Closing a chart puts the focus back where it was before.
        let at = self.focused_pane();
        self.close_chart_panel();
        let order = self.workspaces.panes(self.workspace);
        let place = order.iter().position(|pane| *pane == at).unwrap_or(0);
        let Some(custom) = self.workspaces.custom_mut(slot) else {
            return;
        };
        let changed = custom.edit(|tree| match cmd {
            PaneCmd::Insert(axis, pane) => tree.insert(at, axis, pane),
            PaneCmd::Replace(pane) => tree.replace(at, pane),
            PaneCmd::Remove => tree.remove(at),
        });
        if !changed {
            self.toast(ToastLevel::Info, "a workspace keeps at least one pane");
            return;
        }
        let focus = match cmd {
            PaneCmd::Insert(_, pane) | PaneCmd::Replace(pane) => pane,
            PaneCmd::Remove => custom.panes()[place.min(custom.panes().len() - 1)],
        };
        let needs = custom.tree().minimum();
        self.workspaces.clear_maximize(self.workspace);
        self.workspaces.focus(self.workspace, focus);
        self.remember_workspace_focus();
        self.hit.borrow_mut().invalidate();
        self.load_workspace();
        match self.save_layout(slot) {
            Ok(()) => self.warn_of_a_small_body(needs),
            Err(err) => self.toast_error(format!("panes changed but not saved: {err}")),
        }
    }

    fn warn_of_a_small_body(&mut self, (width, height): (u16, u16)) {
        let body = self.workspace_body.get();
        if body.is_empty() || (body.width >= width && body.height >= height) {
            return;
        }
        // The header and the key hints take a row each.
        self.toast(
            ToastLevel::Info,
            format!(
                "these panes need a {width}x{} terminal, a smaller one shows only the focused pane",
                height + 2
            ),
        );
    }

    pub(in crate::tui::app) fn save_layout(&mut self, slot: Slot) -> Result<(), String> {
        let path = self.settings_file();
        let (Some(path), Some(custom)) = (path, self.workspaces.custom_mut(slot)) else {
            return Ok(());
        };
        let entry = settings::save_custom_workspace(&path, slot, custom)?;
        custom.set_saved(entry);
        Ok(())
    }

    pub(in crate::tui::app) fn pane_on_screen(&self, pane: PaneId) -> bool {
        self.workspaces.contains(self.workspace, pane)
    }
}

#[cfg(test)]
mod tests {
    use super::super::navigation::tests::stocked;
    use super::super::test_support::{char_key, click, render, screen, test_app};
    use super::super::{App, KeyCode, KeyEvent, KeyModifiers, Modal, settings, ui};
    use crate::tui::split::Split;
    use crate::tui::workspace::{Custom, PaneId, Preset, Slot, Tree, WorkspaceId};
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use std::path::PathBuf;

    const MINE: WorkspaceId = WorkspaceId::Custom(Slot::ALL[0]);

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn command(app: &mut App, text: &str) {
        app.on_key(char_key(':'));
        for c in text.chars() {
            press(app, KeyCode::Char(c));
        }
        press(app, KeyCode::Enter);
    }

    fn panes(app: &App) -> &[PaneId] {
        app.workspaces.panes(app.workspace())
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kite-custom-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir.join("tui.json")
    }

    fn saved(path: &std::path::Path) -> settings::Settings {
        settings::from_json(&std::fs::read_to_string(path).expect("tui.json"))
    }

    fn toast(app: &App) -> String {
        app.toasts
            .back()
            .map(|toast| toast.text.clone())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn a_workspace_is_made_changed_renamed_and_deleted_by_command() {
        let path = scratch("life");
        std::fs::write(
            &path,
            r#"{"theme":"dracula","splits":{"trading_root":0.45}}"#,
        )
        .unwrap();
        let mut app = stocked();
        app.account = "AB1234".into();
        app.settings_path = Some(path.clone());
        app.splits.set(Split::TradingRoot, 0.45);
        app.on_key(char_key('2'));

        command(&mut app, "workspace new Scalping");
        assert_eq!(app.workspace(), MINE);
        assert_eq!(panes(&app), Preset::Trading.panes(), "it starts as a copy");
        assert!(
            matches!(
                app.workspaces.custom(Slot::ALL[0]).unwrap().tree(),
                Tree::Split { share: 4_500, .. }
            ),
            "and keeps the divider where it was dragged"
        );

        command(&mut app, "pane below positions");
        assert_eq!(app.focused_pane(), PaneId::PortfolioPositions);
        assert_eq!(
            panes(&app)[..2],
            [PaneId::TradingWatch, PaneId::PortfolioPositions]
        );

        command(&mut app, "pane replace holdings");
        assert_eq!(app.focused_pane(), PaneId::PortfolioHoldings);
        assert!(!panes(&app).contains(&PaneId::PortfolioPositions));

        command(&mut app, "pane remove");
        assert_eq!(panes(&app), Preset::Trading.panes());

        command(&mut app, "workspace rename Fast");
        assert_eq!(app.workspaces.title(MINE), "Fast");

        let file = saved(&path);
        assert_eq!(file.custom_workspaces().len(), 1);
        assert_eq!(
            file.custom_workspaces()[0].1,
            app.workspaces.custom(Slot::ALL[0]).cloned()
        );
        assert_eq!(file.workspace_preferences("AB1234").active, Some(MINE));
        assert_eq!(file.theme(), settings::preset("dracula").unwrap());

        command(&mut app, "workspace delete");
        assert!(matches!(app.modals.last(), Some(Modal::Confirm(_))));
        render(&app, 120, 35);
        press(&mut app, KeyCode::Char('y'));
        assert!(app.modals.is_empty(), "{:?}", app.modals);
        assert_eq!(app.workspace(), Preset::Overview);
        assert!(!app.workspaces.exists(MINE));
        assert_eq!(saved(&path).custom_workspaces(), []);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_new_session_opens_where_the_last_one_left_off() {
        let raw = r#"{
            "custom_workspaces": {"8": {"name": "Mine", "layout":
                {"split": "right", "ratio": 0.4, "panes": ["trading.watch", "orders.gtt"]}}},
            "workspaces": {"version": 2, "accounts": {"AB1234": {
                "active": "8", "focused": {"8": "orders.gtt", "7": "orders.gtt"}}}}
        }"#;
        let file = settings::from_json(raw);
        let prefs = file.workspace_preferences("AB1234");
        let slot = Slot::ALL[1];
        assert_eq!(prefs.active, Some(WorkspaceId::Custom(slot)));
        let [(read, Some(custom))] = &file.custom_workspaces()[..] else {
            panic!("one workspace is saved");
        };
        assert_eq!((*read, custom.name()), (slot, "Mine"));
        assert_eq!(custom.panes(), [PaneId::TradingWatch, PaneId::OrdersGtt]);
    }

    #[tokio::test]
    async fn a_workspace_already_in_the_file_is_not_replaced_by_a_new_one() {
        let path = scratch("guard");
        let raw = r#"{"custom_workspaces":{"7":{"name":"Later","layout":"later.pane"}}}"#;
        std::fs::write(&path, raw).unwrap();
        let mut app = test_app();
        app.settings_path = Some(path.clone());
        command(&mut app, "workspace new Mine");
        assert_eq!(app.workspace(), Preset::Overview);
        assert!(toast(&app).contains("another window"), "{}", toast(&app));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);

        // One this version cannot show keeps its key.
        app.workspaces.load(saved(&path).custom_workspaces());
        app.on_key(char_key('7'));
        assert!(toast(&app).contains("cannot show"), "{}", toast(&app));
        command(&mut app, "workspace new Mine");
        assert_eq!(app.workspace(), WorkspaceId::Custom(Slot::ALL[1]));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("later.pane")
        );
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn a_name_must_be_free_short_and_not_a_command() {
        let mut app = test_app();
        command(&mut app, "workspace new Mine");
        assert_eq!(app.workspace(), MINE);
        for name in [
            "mine",
            "trading",
            "Option Chain",
            "derivatives",
            "delete all",
            "a name that is far too long",
        ] {
            assert!(app.workspace_name_issue(name, None).is_some(), "{name}");
            command(&mut app, &format!("workspace new {name}"));
            assert_eq!(app.workspaces.customs().count(), 1, "{name} was made");
            press(&mut app, KeyCode::Esc);
        }
        assert_eq!(app.workspace_name_issue("MINE", Some(Slot::ALL[0])), None);
    }

    #[tokio::test]
    async fn the_keys_stop_at_nine_and_deleting_one_leaves_the_others_in_place() {
        let mut app = test_app();
        app.on_key(char_key('7'));
        assert_eq!(app.workspace(), Preset::Overview);
        assert!(toast(&app).contains("workspace new"), "{}", toast(&app));
        for name in ["One", "Two", "Three", "Four"] {
            command(&mut app, &format!("workspace new {name}"));
            press(&mut app, KeyCode::Esc);
        }
        assert_eq!(app.workspaces.customs().count(), 3);
        app.delete_workspace(Slot::ALL[0], "One");
        app.on_key(char_key('8'));
        assert_eq!(app.workspaces.title(app.workspace()), "Two");
        command(&mut app, "workspace thr");
        assert_eq!(app.workspaces.title(app.workspace()), "Three");
    }

    #[tokio::test]
    async fn built_in_workspaces_cannot_be_changed() {
        let mut app = test_app();
        app.on_key(char_key('2'));
        let before = app.workspaces.clone();
        app.exec_pane(crate::tui::palette::PaneCmd::Remove);
        app.exec_workspace(crate::tui::palette::WorkspaceCmd::Rename("Mine".into()));
        app.exec_workspace(crate::tui::palette::WorkspaceCmd::Delete);
        assert_eq!(app.workspaces, before);
        assert!(app.modals.is_empty());
    }

    #[tokio::test]
    async fn jumping_to_a_pane_stays_when_the_workspace_has_it() {
        let mut app = stocked();
        command(&mut app, "workspace new Mine");
        command(&mut app, "pane right orders");
        assert_eq!(app.focused_pane(), PaneId::OrdersBook);
        command(&mut app, "pane right alerts");
        press(&mut app, KeyCode::Tab);
        app.on_key(char_key('A'));
        assert_eq!(
            (app.workspace(), app.focused_pane()),
            (MINE, PaneId::OrdersAlerts)
        );
        command(&mut app, "gtt");
        assert_eq!(app.workspace(), Preset::Orders);
    }

    #[tokio::test]
    async fn dragging_a_border_moves_and_saves_only_this_workspace() {
        let path = scratch("drag");
        let mut app = stocked();
        app.settings_path = Some(path.clone());
        app.on_key(char_key('2'));
        command(&mut app, "workspace new Mine");
        render(&app, 160, 45);
        let (strip, span) = app
            .hit
            .borrow()
            .regions
            .iter()
            .find_map(|region| match region.action {
                ui::HitAction::Divider { span, .. } if span.width == 160 => {
                    Some((region.rect, span))
                }
                _ => None,
            })
            .expect("the outer border can be dragged");
        let (column, row) = (span.x + span.width / 2 - 1, strip.y + 3);
        click(&mut app, 160, 45, strip.x, row);
        for kind in [
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            app.on_mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            });
        }
        let file = saved(&path);
        let half = |custom: &Custom| matches!(custom.tree(), Tree::Split { share: 5_000, .. });
        assert!(half(app.workspaces.custom(Slot::ALL[0]).unwrap()));
        assert!(half(file.custom_workspaces()[0].1.as_ref().unwrap()));
        assert!(app.splits.is_default(), "the presets keep their dividers");
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn every_pane_draws_and_takes_the_focus_in_a_custom_workspace() {
        for pane in PaneId::ALL {
            let mut app = stocked();
            app.workspaces
                .set_custom(Slot::ALL[0], Custom::new("Mine".into(), Tree::Pane(pane)));
            app.set_workspace(MINE);
            let alone = screen(&app, 120, 35);
            assert!(alone.contains(pane.title()), "{pane:?}:\n{alone}");
            assert_eq!((app.workspace(), app.focused_pane()), (MINE, pane));
            for key in ['j', 'k', 'z', 'z', 'r'] {
                app.on_key(char_key(key));
                screen(&app, 120, 35);
                assert_eq!((app.workspace(), app.focused_pane()), (MINE, pane));
            }
        }
    }

    #[tokio::test]
    async fn indices_draw_wherever_the_pane_is() {
        let mut app = stocked();
        app.set_watch_for_test(crate::tui::marketwatch::State::test_loaded(vec![
            crate::tui::marketwatch::WatchItem {
                exchange: "NSE".into(),
                tradingsymbol: "NIFTY BANK".into(),
                instrument_token: 260_105,
                segment: "INDICES".into(),
                ..Default::default()
            },
        ]));
        app.ticks.insert(
            260_105,
            super::super::test_support::ltp_tick(260_105, 56_789.45),
        );
        app.set_pane(PaneId::OverviewIndices);
        let zoomed = screen(&app, 120, 35);
        assert!(zoomed.contains("NIFTY BANK"), "{zoomed}");

        let tree = Tree::Pane(PaneId::OverviewIndices);
        app.workspaces
            .set_custom(Slot::ALL[0], Custom::new("Mine".into(), tree));
        app.set_workspace(MINE);
        let custom = screen(&app, 120, 35);
        assert!(custom.contains("NIFTY BANK"), "{custom}");
    }

    #[tokio::test]
    async fn a_chart_opened_from_a_book_closes_back_to_the_custom_workspace() {
        let mut app = stocked();
        command(&mut app, "workspace new Mine");
        command(&mut app, "pane right holdings");
        assert_eq!(app.focused_pane(), PaneId::PortfolioHoldings);
        app.on_key(char_key('c'));
        assert!(app.workspaces.maximized(MINE).is_some());
        app.on_key(char_key('c'));
        assert_eq!(app.workspaces.maximized(MINE), None);
        assert_eq!(app.focused_pane(), PaneId::PortfolioHoldings);
    }

    #[tokio::test]
    async fn pane_commands_act_on_the_pane_focused_beside_an_open_chart() {
        let mut app = stocked();
        command(&mut app, "workspace new Mine");
        command(&mut app, "pane right holdings");
        app.on_key(char_key('c'));
        app.on_key(char_key('z'));
        press(&mut app, KeyCode::Tab);
        let focused = app.focused_pane();
        assert_ne!(focused, PaneId::PortfolioHoldings);
        render(&app, 220, 55);
        command(&mut app, "pane remove");
        assert!(!panes(&app).contains(&focused), "{:?}", panes(&app));
        assert!(panes(&app).contains(&PaneId::PortfolioHoldings));
    }

    #[tokio::test]
    async fn evening_out_beside_a_chart_keeps_the_preset_dividers() {
        let mut app = stocked();
        app.splits.set(Split::TradingRoot, 0.45);
        command(&mut app, "workspace new Mine");
        command(&mut app, "pane right holdings");
        app.on_key(char_key('c'));
        assert!(app.chart_panel.is_some());
        app.on_key(char_key('='));
        assert_eq!(app.splits.get(Split::TradingRoot), Some(0.45));
    }

    #[tokio::test]
    async fn a_window_never_overwrites_what_another_one_saved() {
        let path = scratch("stale");
        let mut stale = stocked();
        stale.settings_path = Some(path.clone());
        command(&mut stale, "workspace new Old");
        command(&mut stale, "workspace delete");
        assert!(matches!(stale.modals.last(), Some(Modal::Confirm(_))));

        let slot = Slot::ALL[0];
        let old = saved(&path).custom_workspaces().remove(0).1.unwrap();
        settings::delete_custom_workspace(&path, slot, &old).unwrap();
        let other = Custom::new("Other".into(), Tree::Pane(PaneId::TradingWatch));
        settings::save_custom_workspace(&path, slot, &other).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();

        render(&stale, 150, 40);
        stale.on_key(char_key('y'));
        assert!(
            toast(&stale).contains("another window"),
            "{}",
            toast(&stale)
        );
        command(&mut stale, "workspace rename Mine");
        command(&mut stale, "pane remove");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn panes_of_a_newer_version_survive_a_rename_and_a_layout_change() {
        let path = scratch("newer");
        let raw = r#"{"custom_workspaces":{"7":{"name":"Old","color":"red","layout":
            {"split":"right","ratio":0.6,"panes":["trading.watch","future.pane"]}}}}"#;
        std::fs::write(&path, raw).unwrap();
        let mut app = stocked();
        app.settings_path = Some(path.clone());
        app.workspaces.load(saved(&path).custom_workspaces());
        app.on_key(char_key('7'));
        command(&mut app, "workspace rename Fresh");
        let renamed = std::fs::read_to_string(&path).unwrap();
        for kept in ["Fresh", "red", "future.pane"] {
            assert!(renamed.contains(kept), "{renamed}");
        }
        command(&mut app, "pane right holdings");
        assert!(toast(&app).contains("not saved"), "{}", toast(&app));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), renamed);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[tokio::test]
    async fn focus_rows_tell_a_snapshot_from_its_book() {
        let mut app = stocked();
        command(&mut app, "workspace new Mine");
        command(&mut app, "pane right holdings");
        app.on_key(char_key(':'));
        app.on_paste("Focus Hold");
        press(&mut app, KeyCode::Down);
        let selected = |app: &App| match app.modals.last() {
            Some(Modal::Palette(state)) => match state.selected_item() {
                Some(super::super::ExecItem::FocusPane(pane)) => Some(*pane),
                _ => None,
            },
            _ => None,
        };
        let chosen = selected(&app).expect("a focus row is selected");
        press(&mut app, KeyCode::Tab);
        assert_eq!(selected(&app), Some(chosen));
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.focused_pane(), chosen);
    }

    #[tokio::test]
    async fn an_exact_name_wins() {
        let mut app = stocked();
        command(&mut app, "workspace new Trad");
        app.on_key(char_key('1'));
        command(&mut app, "workspace Trad");
        assert_eq!(app.workspace(), MINE);

        app.on_key(char_key('2'));
        command(&mut app, "workspace new Work");
        command(&mut app, "pane right orders");
        assert_eq!(app.focused_pane(), PaneId::OrdersBook);
        press(&mut app, KeyCode::Tab);
        command(&mut app, "pane right orders");
        assert_eq!(app.focused_pane(), PaneId::OrdersBook);
        let before = panes(&app).to_vec();
        command(&mut app, "pane right orders");
        assert_eq!(panes(&app), before);
    }

    #[tokio::test]
    async fn pane_remove_takes_no_name() {
        let mut app = stocked();
        command(&mut app, "workspace new Mine");
        let before = panes(&app).to_vec();
        command(&mut app, "pane remove depth");
        assert_eq!(panes(&app), before);
        let text = screen(&app, 150, 40);
        assert!(text.contains("pane remove takes no name"), "{text}");
    }

    #[tokio::test]
    async fn a_long_saved_name_is_cut_to_what_a_tab_holds() {
        let long = "X".repeat(65_535);
        let raw = format!(
            r#"{{"custom_workspaces":{{"7":{{"name":"{long}","layout":"trading.watch"}}}}}}"#
        );
        let mut app = stocked();
        app.workspaces
            .load(settings::from_json(&raw).custom_workspaces());
        assert_eq!(app.workspaces.title(MINE), "X".repeat(20));
        render(&app, 140, 45);
    }

    #[tokio::test]
    async fn bids_at_its_smallest_shows_the_row_its_keys_act_on() {
        let mut app = test_app();
        app.instruments = Some(std::sync::Arc::new(
            crate::instruments::InstrumentStore::new(vec![
                super::super::test_support::master_inst("NSE", "NSE", "INFY", 408_065),
            ]),
        ));
        let tree = Tree::Pane(PaneId::InvestBids);
        app.workspaces
            .set_custom(Slot::ALL[0], Custom::new("Mine".into(), tree));
        app.set_workspace(MINE);
        app.bids_pane
            .set_section(crate::tui::bids::Section::Auctions);
        let mut row = crate::tui::data::test_models::auction();
        row.instrument_token = 408_065;
        row.tradingsymbol = "INFY".into();
        row.exchange = "NSE".into();
        app.auctions = Some(vec![row]);
        app.reconcile_bids();
        let (width, height) = PaneId::InvestBids.minimum();
        // The header and the key hints take a row each.
        let text = screen(&app, width, height + 2);
        assert!(text.contains("INFY"), "{text}");
    }

    #[tokio::test]
    async fn bracket_keys_reach_the_snapshots_from_a_custom_workspace() {
        let mut app = stocked();
        command(&mut app, "workspace new Mine");
        app.on_key(char_key(']'));
        assert_eq!(app.focused_pane(), PaneId::OverviewHoldings);
        app.on_key(char_key('['));
        assert_eq!(app.focused_pane(), PaneId::OverviewPositions);
        assert_eq!(app.workspace(), MINE);
    }

    #[tokio::test]
    async fn every_list_at_its_smallest_shows_the_row_its_keys_act_on() {
        for pane in [
            PaneId::TradingWatch,
            PaneId::TradingOrders,
            PaneId::OrdersBook,
            PaneId::OrdersGtt,
            PaneId::OrdersAlerts,
            PaneId::PortfolioPositions,
            PaneId::PortfolioHoldings,
            PaneId::OverviewPositions,
            PaneId::OverviewHoldings,
        ] {
            let mut app = stocked();
            app.gtts = Some(vec![crate::tui::data::test_models::gtt()]);
            app.alerts = Some(vec![crate::tui::data::test_models::alert()]);
            app.workspaces
                .set_custom(Slot::ALL[0], Custom::new("Mine".into(), Tree::Pane(pane)));
            app.set_workspace(MINE);
            let (width, height) = pane.minimum();
            // The header and the key hints take a row each.
            let text = screen(&app, width, height + 2);
            assert!(text.contains('▶'), "{pane:?}:\n{text}");
        }
    }
}
