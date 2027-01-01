use crate::{State, control_intents::MAX_TELEMETRY_AGE_MS, physical_control_render, settings_nav};
use dewpoint_core::{
    fields::OpState,
    snapshot::{ConnStatus, LiveTelemetry, Snapshot},
};

fn same_content(previous: &Snapshot, next: &Snapshot) -> bool {
    macro_rules! compare {
        ($($field:ident),+ $(,)?) => {{
            let Snapshot { live: _, carta: _, $($field),+ } = previous;
            $($field == &next.$field)&&+
        }};
    }
    compare!(
        app_version,
        connection,
        device,
        carta_generation,
        profiles,
        reset_target_f,
        active_slot,
        session,
        trace,
        live_score,
        last_result,
        celebrations,
        curve_run,
        curves,
        lantern,
        led,
        settings,
        sessions,
        achievements,
        level,
        stats,
        scan,
        activity,
        api,
        daily,
    )
}

fn same_idle_reading(old: &LiveTelemetry, new: &LiveTelemetry, controls: bool, show_sensors: bool) -> bool {
    let now = physical_control_render::now_ms();
    let refresh_interval = MAX_TELEMETRY_AGE_MS / 2;
    if !matches!(new.state, OpState::Idle | OpState::Sleep | OpState::Off)
        || new.heating
        || new.stale
        || old.updated_ms == 0
        || new.updated_ms < old.updated_ms
        || new.updated_ms > now
        || now - old.updated_ms >= refresh_interval
        || (controls && old.updated_ms / refresh_interval != new.updated_ms / refresh_interval)
        || !matches!((old.temp_display_sequence, new.temp_display_sequence),
            (Some(a), Some(b)) if a > 0 && b >= a)
        || new.temp_display_epoch.is_none_or(|epoch| epoch == 0)
        || old.temp_cadence.is_some() != new.temp_cadence.is_some()
    {
        return false;
    }
    let mut reading = old.clone();
    reading.updated_ms = new.updated_ms;
    reading.temp_display_sequence = new.temp_display_sequence;
    reading.temp_cadence.clone_from(&new.temp_cadence);
    if !show_sensors {
        if (1.0..=90.0).contains(&old.temp_f) && (1.0..=90.0).contains(&new.temp_f) {
            reading.temp_f = new.temp_f;
        }
        reading.batt_volt = new.batt_volt;
        reading.batt_curr = new.batt_curr;
        reading.batt_temp_c = new.batt_temp_c;
        reading.batt_cap = new.batt_cap;
    }
    reading == *new
}

impl State {
    pub(crate) fn idle_reading_only(&self, next: &Snapshot) -> bool {
        let previous = &self.last_snapshot;
        let settings = self.page == 6;
        if next.connection.status != ConnStatus::Connected
            || next.session.active
            || next.curve_run.is_some()
            || next.scan.scanning
            || (settings
                && (self.experience.section == Some(settings_nav::DIAGNOSTICS)
                    || self.experience.device_history_visible()))
        {
            return false;
        }
        let repeat = match (&previous.carta, &next.carta) {
            (None, None) if next.device.is_some() => {
                let control_surface = matches!(self.page, 0 | 1) || self.hud_lifecycle.wants_open();
                let forecast = settings
                    && self.experience.section == Some(0)
                    && self.experience.settings_expanded.contains("coach-details");
                same_idle_reading(
                    &previous.live,
                    &next.live,
                    self.live_launch && control_surface,
                    control_surface || forecast,
                )
            }
            (Some(old), Some(new))
                if self.page != 2
                    && !(settings && self.experience.section.is_none())
                    && new.connected
                    && !new.stale
                    && previous.live == next.live =>
            {
                let mut reading = old.clone();
                let (Some(a), Some(b)) = (&mut reading.sample, &new.sample) else {
                    return false;
                };
                a.age_ms = b.age_ms;
                reading == *new
            }
            _ => false,
        };
        repeat && same_content(previous, next)
    }
}
