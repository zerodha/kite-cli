use super::{Settings, read_document, save_deep_settings_at, set_paths};
use crate::tui::workspace::{Custom, Slot, Tree};
use std::path::Path;

/// One entry for each number key, so a layout keeps its key when another is
/// deleted.
const KEY: &str = "custom_workspaces";

impl Settings {
    pub fn custom_workspaces(&self) -> Vec<(Slot, Custom)> {
        Slot::ALL
            .into_iter()
            .filter_map(|slot| {
                let saved = self.custom_workspaces.as_ref()?.get(slot.key())?;
                let tree = Tree::from_json(saved.get("layout")?)?;
                let name: String = saved
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                let name = match name.trim() {
                    "" => format!("Custom {}", slot.key()),
                    name => name.to_string(),
                };
                Some((slot, Custom::new(name, tree)))
            })
            .collect()
    }
}

fn saved_form(custom: &Custom) -> serde_json::Value {
    serde_json::json!({ "name": custom.name(), "layout": custom.tree().to_json() })
}

/// Saves a new workspace. It never replaces one that is already in the file:
/// another window may have made it, or a newer version whose panes this build
/// cannot show.
pub fn create_custom_workspace(path: &Path, slot: Slot, custom: &Custom) -> Result<(), String> {
    let mut document = read_document(path)?;
    if !document[KEY][slot.key()].is_null() {
        return Err(format!(
            "{} already holds another workspace {}; restart kite tui to load it",
            path.display(),
            slot.key()
        ));
    }
    set_paths(
        &mut document,
        vec![(&[KEY, slot.key()], saved_form(custom))],
    );
    crate::util::save_json_atomic(path, &document)
}

pub fn save_custom_workspace(path: &Path, slot: Slot, custom: &Custom) -> Result<(), String> {
    save_deep_settings_at(path, vec![(&[KEY, slot.key()], saved_form(custom))])
}

pub fn delete_custom_workspace(path: &Path, slot: Slot) -> Result<(), String> {
    let mut document = read_document(path)?;
    if let Some(saved) = document[KEY].as_object_mut() {
        saved.remove(slot.key());
    }
    crate::util::save_json_atomic(path, &document)
}
