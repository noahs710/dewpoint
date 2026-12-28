//! Isolated integration support for the active Lantern page. The shell owns the
//! editor in State; call finish once per actual bridge ActionEvidence.
use super::receipt::Expected;
use crate::{
    State,
    core_bridge::{ActionEvidence, ActionId, ActionOutcome},
    engine_session::SessionMode,
    lantern_view_model::LanternViewModel,
    live_device_control_candidate as gate,
};
use dewpoint_core::{
    engine::PhysicalDeviceScope, led_show::LedShow, snapshot::Snapshot, store::LedSchedule,
};
use rune::TextEdit;

#[derive(Debug, Clone, Copy)]
pub enum Field {
    Name,
    Description,
}
#[derive(Debug)]
struct Pending {
    id: ActionId,
    expected: Expected,
}
#[derive(Debug)]
pub struct StudioEditor {
    pub name: TextEdit,
    pub description: TextEdit,
    pub generation: u64,
    pending: Option<Pending>,
    pub delete_confirm: Option<LedShow>,
    pub note: Option<String>,
    pub unverified: bool,
}
impl Default for StudioEditor {
    fn default() -> Self {
        Self {
            name: TextEdit::new(""),
            description: TextEdit::new(""),
            generation: 1,
            pending: None,
            delete_confirm: None,
            note: None,
            unverified: false,
        }
    }
}
impl StudioEditor {
    pub fn locked(&self) -> bool {
        self.pending.is_some() || self.unverified
    }
    pub fn reset_show(&mut self, m: &LanternViewModel) {
        if let Some(d) = m.show() {
            self.name = TextEdit::new(d.name.clone());
            self.description = TextEdit::new(d.description.clone());
        } else {
            self.name = TextEdit::new("");
            self.description = TextEdit::new("");
        }
        if let Some(next) = self.generation.checked_add(1) {
            self.generation = next;
        } else {
            self.unverified = true;
        }
        self.delete_confirm = None;
    }
    pub fn accepts_text(&self, m: &LanternViewModel) -> bool {
        m.show()
            .is_some_and(|d| d.name == self.name.text && d.description == self.description.text)
            && !self.locked()
    }
    pub fn finish(
        &mut self,
        item: &ActionEvidence,
        current: &Snapshot,
        m: &mut LanternViewModel,
    ) -> Option<String> {
        if self.pending.as_ref().is_none_or(|p| p.id != item.result.id) {
            return None;
        }
        let p = self.pending.take().unwrap();
        let confirmed = matches!(item.result.outcome, Ok(ActionOutcome::EngineAccepted))
            && item
                .snapshot_after_ack
                .as_deref()
                .is_some_and(|after| p.expected.confirmed(after, current));
        let note = if confirmed {
            if p.expected.closes_show() {
                m.discard_show();
                self.reset_show(m);
            }
            "Lighting change confirmed by the device.".into()
        } else {
            self.unverified = true;
            match &item.result.outcome {
                Err(e) => format!("Lighting change was not confirmed: {e}. Restore the controls before trying again."),
                _ => "Lighting change was accepted, but the device state could not be confirmed. Restore the controls before trying again.".into(),
            }
        };
        self.note = Some(note.clone());
        Some(note)
    }
}
#[derive(Clone, Debug)]
pub enum Intent {
    Save(LedShow),
    Delete(LedShow),
    Schedule(LedSchedule),
    AutoSession { before: bool, on: bool },
}
fn context<'a>(s: &State, snapshot: &'a Snapshot) -> gate::Context<'a> {
    let owner = match s.bridge.owned_mode() {
        None => gate::Owner::Preview,
        Some(SessionMode::SimulatorOnly) => gate::Owner::SimulatorOnly,
        Some(SessionMode::CallerOwnedStore) if s.live_launch => gate::Owner::ExplicitLive,
        _ => gate::Owner::StoreNotAuthorized,
    };
    gate::Context {
        owner,
        closed: s.bridge.is_closed(),
        pending: s.bridge.pending_count(),
        snapshot,
    }
}
pub fn render_key(
    snapshot: &Snapshot,
    simulator_enabled: bool,
    live_key: Option<&gate::ControlKey>,
) -> Option<gate::ControlKey> {
    if let Some(key) = live_key {
        return Some(key.clone());
    }
    if !simulator_enabled {
        return None;
    }
    gate::capture(gate::Context {
        owner: gate::Owner::SimulatorOnly,
        closed: false,
        pending: 0,
        snapshot,
    })
    .ok()
}
impl State {
    pub(crate) fn request_lantern_studio(&mut self, expected: &gate::ControlKey, intent: Intent) {
        if self.lantern_editor.locked() {
            return;
        }
        let snap = self.bridge.snapshot();
        let outcome = (|| -> Result<(), String> {
            gate::recheck(expected, context(self, &snap))
                .map_err(|e| format!("Lighting scope changed: {e:?}"))?;
            let op = match intent {
                Intent::Save(displayed) => {
                    if self.lantern_model.show() != Some(&displayed)
                        || !self.lantern_editor.accepts_text(&self.lantern_model)
                    {
                        return Err("Show draft changed or text incomplete".into());
                    }
                    self.lantern_model.request_save_show(&snap)
                }
                Intent::Delete(displayed) => {
                    if self.lantern_model.show().is_some()
                        || self.lantern_editor.delete_confirm.as_ref() != Some(&displayed)
                        || !snap.led.shows.iter().any(|x| x == &displayed)
                    {
                        return Err("Displayed show changed; reconfirm deletion".into());
                    }
                    LanternViewModel::request_delete_show(&snap, &displayed.id)
                }
                Intent::Schedule(displayed) => {
                    if self.lantern_model.schedule() != &displayed {
                        return Err("Schedule draft changed".into());
                    }
                    self.lantern_model.request_schedule(&snap)
                }
                Intent::AutoSession { before, on } => {
                    if snap.led.auto_session_led != before || on == before {
                        return Err("Session lighting preference changed".into());
                    }
                    Ok(LanternViewModel::request_auto_session_led(on))
                }
            }
            .map_err(|e| format!("Lighting draft unavailable: {e:?}"))?;
            let receipt = Expected::new(&op, &snap).ok_or("Unsupported lighting preference")?;
            gate::authorize(expected, context(self, &self.bridge.snapshot()), &op)
                .map_err(|e| format!("Lighting scope changed: {e:?}"))?;
            let id = if expected.physical() {
                let scope = PhysicalDeviceScope::from_snapshot(&snap)
                    .ok_or("Physical identity not verified")?;
                self.bridge.dispatch_scoped(scope, op)
            } else {
                if !self.can_simulator_device_control() {
                    return Err("Temporary simulator owner unavailable".into());
                }
                self.bridge.dispatch(op)
            }
            .map_err(|e| e.to_string())?;
            self.lantern_editor.pending = Some(Pending {
                id,
                expected: receipt,
            });
            self.lantern_editor.note = Some("Sending the change and waiting for the device…".into());
            self.action_note = None;
            self.last_action = None;
            self.last_tracked = None;
            self.refresh();
            Ok(())
        })();
        if let Err(e) = outcome {
            self.action_note = Some(e);
        }
    }
    pub(crate) fn lantern_text_access(
        &mut self,
        generation: u64,
        field: Field,
    ) -> Option<&mut TextEdit> {
        if self.lantern_editor.locked()
            || self.lantern_editor.generation != generation
            || self.lantern_model.show().is_none()
        {
            return None;
        }
        Some(match field {
            Field::Name => &mut self.lantern_editor.name,
            Field::Description => &mut self.lantern_editor.description,
        })
    }
    pub(crate) fn lantern_text_changed(&mut self, generation: u64, field: Field) {
        if self.lantern_text_access(generation, field).is_none() {
            return;
        }
        let text = match field {
            Field::Name => self.lantern_editor.name.text.clone(),
            Field::Description => self.lantern_editor.description.text.clone(),
        };
        let _ = self.lantern_model.edit_show(|d| match field {
            Field::Name => d.name = text,
            Field::Description => d.description = text,
        });
    }
}
