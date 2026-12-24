use super::workspace::forget_workspace;
use super::{Settings, read_document, set_paths};
use crate::tui::workspace::{Custom, Slot};
use serde_json::Value;
use std::path::Path;

/// One entry for each number key, so a layout keeps its key when another is
/// deleted.
const KEY: &str = "custom_workspaces";

impl Settings {
    /// The saved workspaces, with nothing for one that cannot be read.
    pub fn custom_workspaces(&self) -> Vec<(Slot, Option<Custom>)> {
        Slot::ALL
            .into_iter()
            .filter_map(|slot| {
                let saved = self.custom_workspaces.as_ref()?.get(slot.key())?;
                (!saved.is_null()).then(|| (slot, Custom::from_saved(slot, saved)))
            })
            .collect()
    }
}

fn entry(document: &Value, slot: Slot) -> &Value {
    let saved = document.get(KEY).and_then(|all| all.get(slot.key()));
    saved.unwrap_or(&Value::Null)
}

/// Another window may have changed the entry since this one read it, and its
/// work must not be lost.
fn changed_elsewhere(slot: Slot) -> String {
    let key = slot.key();
    format!("another window changed workspace {key}, restart kite tui to load it")
}

/// Writes a workspace and returns the entry it wrote.
pub fn save_custom_workspace(path: &Path, slot: Slot, custom: &Custom) -> Result<Value, String> {
    let written = custom.to_saved()?;
    let mut document = read_document(path)?;
    if entry(&document, slot) != custom.saved() {
        return Err(changed_elsewhere(slot));
    }
    set_paths(&mut document, vec![(&[KEY, slot.key()], written.clone())]);
    crate::util::save_json_atomic(path, &document)?;
    Ok(written)
}

/// Deletes a workspace, and what every account remembers of it: the next one
/// on this key is another workspace.
pub fn delete_custom_workspace(path: &Path, slot: Slot, custom: &Custom) -> Result<(), String> {
    let mut document = read_document(path)?;
    let found = entry(&document, slot);
    if !found.is_null() && found != custom.saved() {
        return Err(changed_elsewhere(slot));
    }
    if let Some(saved) = document.get_mut(KEY).and_then(Value::as_object_mut) {
        saved.remove(slot.key());
    }
    forget_workspace(&mut document, slot.key());
    crate::util::save_json_atomic(path, &document)
}
