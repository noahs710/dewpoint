//! Explicit local export: original full owned StoreData schema; no preview/user Store access
//! until the user's native save-dialog selection. Never silently overwrite an existing file.
use crate::State;
use std::{fs::OpenOptions, io::Write, path::Path};
fn write_fresh_json(path: &Path, data: &dewpoint_core::store::StoreData) -> Result<(), String> {
    if !path
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
    {
        return Err("Choose a new .json export path.".into());
    }
    let bytes = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
    // A pre-existing store, hard-link, or symlink cannot be overwritten by create_new.
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("Cannot create new export: {e}"))?;
    f.write_all(&bytes)
        .and_then(|_| f.sync_all())
        .map_err(|e| format!("Export write did not complete: {e}"))
}
impl State {
    pub(crate) fn request_history_export(&mut self, tx: &mut rune::Tx) {
        if !self.can_curve_persist() || self.bridge.is_closed() {
            return;
        }
        let mut opts = rune::FileDialogOptions::new()
            .filter("JSON", &["json"])
            .add_to_recent(false);
        opts.title = "Export full local data (includes history and private identifiers)".into();
        opts.file_name = Some("dewpoint-export.json".into());
        tx.save_file(opts, |state: &mut State, result, _| {
            let path = match result {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => {
                    state.action_note = Some(format!("Export dialog failed: {e}"));
                    return;
                }
            };
            if !state.can_curve_persist() || state.bridge.is_closed() {
                state.action_note = Some("Export owner changed; no file written.".into());
                return;
            }
            let Some(data) = state.bridge.owned_store_copy() else {
                state.action_note = Some("No owned Store available for export.".into());
                return;
            };
            state.action_note = Some(match write_fresh_json(&path, &data) {
                Ok(()) => format!("Exported data to {}", path.display()),
                Err(e) => e,
            });
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_schema_new_file_and_never_overwrite() {
        let store = dewpoint_core::store::Store::load_in_memory();
        let data = store.data.clone();
        let path = std::env::temp_dir().join(format!(
            "dewpoint-export-fixture-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_fresh_json(&path, &data).unwrap();
        let got = std::fs::read(&path).unwrap();
        assert_eq!(got, serde_json::to_vec_pretty(&data).unwrap());
        assert!(write_fresh_json(&path, &data).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), got);
        std::fs::remove_file(path).unwrap();
    }
}

impl State {
    pub(crate) fn select_history_record(&mut self, id: &str) {
        self.selected_session = Some(id.into());
        self.selected_session_detail = if self.can_curve_persist() {
            self.bridge.owned_session_detail(id)
        } else {
            None
        };
    }
    pub(crate) fn request_history_confirmation(&mut self, clear: bool) {
        if !self.can_curve_persist() {
            return;
        }
        if self.navigation.overlay != crate::navigation_model::Overlay::HistoryConfirm {
            self.history_actions.cancel();
        }
        let result = if clear {
            self.history_actions
                .request_clear(&self.bridge, self.live_launch)
        } else if let (Some(id), Some(displayed)) = (
            self.selected_session.as_deref(),
            self.selected_session_detail.as_ref(),
        ) {
            self.history_actions
                .request_delete(&self.bridge, self.live_launch, id, displayed)
        } else {
            return;
        };
        match result {
            Ok(_) => self.overlay(crate::navigation_model::Overlay::HistoryConfirm),
            Err(e) => self.action_note = Some(format!("History action unavailable: {e}")),
        }
    }
    fn confirm_history_action(&mut self, token: crate::history_scoped_actions::ConfirmationId) {
        if !self.can_curve_persist()
            || self.navigation.overlay != crate::navigation_model::Overlay::HistoryConfirm
        {
            return;
        }
        let confirmation = self.history_actions.confirmation();
        match self
            .history_actions
            .confirm(&mut self.bridge, self.live_launch, token)
        {
            Ok(id) => {
                if let Some(confirmation) = confirmation {
                    self.history_pending = Some((id, confirmation));
                }
                self.action_note = Some(
                    "History change submitted; waiting for actual core acknowledgment.".into(),
                );
                self.last_action = None;
                self.refresh();
            }
            Err(e) => self.action_note = Some(format!("History not changed: {e}")),
        }
        self.overlay(crate::navigation_model::Overlay::None);
    }
}
pub fn confirmation_view(p: crate::palette::Palette, s: &State) -> rune::El {
    use crate::{MUTED, TEXT, ca, label};
    use rune::{col, el, row};
    let Some(confirmation) = s.history_actions.confirmation() else {
        return col().child(label("No pending confirmation", 14., 600., MUTED));
    };
    let token = confirmation.token();
    let message = match confirmation {
        crate::history_scoped_actions::ConfirmationView::Record { title, .. } => {
            format!("Remove '{}' from active history?", title)
        }
        crate::history_scoped_actions::ConfirmationView::Clear {
            count,
            not_in_snapshot,
            ..
        } => format!(
            "Remove {} stored sessions ({} outside the visible history list) from active history?",
            count, not_in_snapshot
        ),
    };
    col()
        .w(520.)
        .padding(24.)
        .gap(12.)
        .radius(28.)
        .fill(ca(0x151627, 240. / 255.))
        .border(1., ca(0xffffff, 0.14))
        .child(label("Confirm history deletion", 21., 600., TEXT))
        .child(label(message, 13., 400., MUTED))
        .child(label("History recovery files, other backups and exports may retain copies. This is not secure erasure.", 13., 400., MUTED))
        .child(
            row()
                .gap(8.)
                .child(
                    el().key("history-confirm-delete")
                        .role("button")
                        .focusable(true)
                        .h(40.)
                        .px(16.)
                        .center()
                        .radius(10.)
                        .fill(ca(0xff6b7d, 0.22))
                        .on_press(move |s: &mut State| s.confirm_history_action(token))
                        .child(label("Remove from history", 13., 600., TEXT)),
                )
                .child(
                    el().key("history-cancel-delete")
                        .role("button")
                        .focusable(true)
                        .h(40.)
                        .px(14.)
                        .center()
                        .radius(10.)
                        .fill(ca(p.tint, 0.15))
                        .on_press(|s: &mut State| s.overlay(crate::navigation_model::Overlay::None))
                        .child(label("Cancel", 13., 600., TEXT)),
                ),
        )
}
