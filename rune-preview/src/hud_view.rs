//! Isolated native HUD control draft. Default view remains read-only. The optional
//! live gate is derived from the same ControlIntents/RenderControl as Dashboard.
//! Only explicit pointer callbacks request the shell-owned physical control route.
use crate::hud_native::{
    CARD_MARGIN, CARD_RADIUS, HUD_SUBTITLE_MIN_RESERVE, HudLayout, HudSubtitle, HudSubtitleKind, HudTier, resize_grips,
};
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, c, ca, icon, label, mix, mono};
use crate::{
    State, control_intents::ControlAction, engine_session::SessionMode,
    physical_control_render::RenderControl,
};
use dewpoint_core::{
    display_temp::DisplayTemperatureState,
    fields::{Family, OpState},
    scoring::LiveScore,
    snapshot::{ConnStatus, HeaterRawStatus, LiveTelemetry, Snapshot},
};
use rune::{El, Shape, TextStyle, col, el, row, text};
use std::time::Instant;
const GOLD: u32 = 0xffd36e;
const GREEN: u32 = 0x5fe6a0;
const RED: u32 = 0xff6b7d;
const PINK: u32 = 0xff8dc7;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Offline,
    Connecting,
    Error,
    Puffco,
    Simulator,
    CartaReadOnly,
}
/// Display-only classification of the secondary heater sensor. The primary
/// temperature remains independent, and only the shared device-control gate
/// may authorize a hardware action. A measured sensor is not itself readiness.
#[derive(Clone, Copy, Debug, PartialEq)]
enum HeaterReadout {
    Measured(f64),
    Unobserved,
    ProxyUnavailable,
    Unavailable,
    ReadFailed,
    Stale,
    Invalid,
}
impl HeaterReadout {
    fn from_live(family: Family, live: &LiveTelemetry) -> Self {
        if live.stale { return Self::Stale; }
        match &live.heater_raw_status {
            HeaterRawStatus::Unobserved => Self::Unobserved,
            HeaterRawStatus::Unavailable if live.heater_raw_f.is_some() => Self::Invalid,
            HeaterRawStatus::Unavailable if family == Family::Proxy => Self::ProxyUnavailable,
            HeaterRawStatus::Unavailable => Self::Unavailable,
            HeaterRawStatus::ReadFailed => Self::ReadFailed,
            HeaterRawStatus::Measured => live.heater_raw_f
                .filter(|v|v.is_finite()).map_or(Self::Invalid, Self::Measured),
        }
    }
    fn warning(self) -> Option<&'static str> {
        match self {
            Self::Measured(_) => None,
            Self::Unobserved => Some("Heater waiting"),
            Self::ProxyUnavailable | Self::Unavailable => Some("Heater N/A"),
            Self::ReadFailed => Some("Heater read failed"),
            Self::Stale => Some("Heater stale"),
            Self::Invalid => Some("Heater invalid"),
        }
    }
    fn detail(self) -> String {
        match self {
            Self::Measured(v) => format!("Secondary heater temperature: {v:.1}\u{00b0}F (device reading)."),
            Self::Unobserved => "Waiting for a verified secondary heater temperature reading.".into(),
            Self::ProxyUnavailable => "Proxy reported secondary heater temperature unavailable (device sentinel). Primary chamber temperature is monitored separately; control readiness is checked independently.".into(),
            Self::Unavailable => "Secondary heater temperature unavailable: the device reported no reading.".into(),
            Self::ReadFailed => "Secondary heater temperature unavailable: the latest read failed.".into(),
            Self::Stale => "Secondary heater temperature unavailable: device telemetry is stale.".into(),
            Self::Invalid => "Secondary heater temperature unavailable: measured value missing or invalid.".into(),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct HudModel<'a> {
    pub source: Source,
    pub name: Option<&'a str>,
    pub state: &'static str,
    pub state_color: u32,
    pub temp_f: Option<f64>, // exact accepted reading
    display_temp_f: Option<f64>, // presentation only
    heater_readout: Option<HeaterReadout>,
    pub target_f: Option<f64>,
    pub battery_pct: Option<f64>,
    pub charging: bool,
    carta_charge_status: Option<bool>,
    pub hot: bool,
    state_pending: bool,
    pub curve: bool,
    pub remaining_s: Option<f64>,
    pub progress: Option<f32>,
    pub profile: Option<&'a str>,
    pub score: Option<&'a LiveScore>,
    pub led: Option<u32>,
    pub opacity: f32,
}
fn valid(v: f64) -> Option<f64> {
    v.is_finite().then_some(v)
}
fn pos(v: f64) -> Option<f64> {
    valid(v).filter(|v| *v > 1.)
}
fn nonnegative(v: f64) -> Option<f64> {
    valid(v).filter(|v| *v >= 0.)
}
fn battery(v: f64) -> Option<f64> {
    valid(v).filter(|v| (0.0..=100.0).contains(v))
}
fn state_color(p: Palette, s: OpState) -> u32 {
    match s {
        OpState::Active | OpState::Heating => p.primary,
        OpState::Preheat | OpState::Fade => GOLD,
        OpState::Idle | OpState::TempSelect => p.secondary,
        OpState::Sleep | OpState::CoolDown => p.iris,
        OpState::Off => DIM,
        _ => MUTED,
    }
}
fn ratio(elapsed: f64, planned: f64) -> Option<f32> {
    Some((nonnegative(elapsed)? / pos(planned)?).clamp(0., 1.) as f32)
}
impl<'a> HudModel<'a> {
    #[cfg(test)]
    pub fn from_snapshot(
        p:Palette,s:&'a Snapshot,temp:&DisplayTemperatureState,now:Instant,
    )->Self { Self::from_snapshot_with_display(p,s,temp,now,None) }
    fn from_snapshot_with_display(
        p:Palette,s:&'a Snapshot,temp:&DisplayTemperatureState,now:Instant,
        observer:Option<&crate::display_observer::DisplayObserver>,
    )->Self {
        let op = s.settings.hud_opacity;
        let mut d = Self {
            source: Source::Offline,
            name: None,
            state: "Offline",
            state_color: DIM,
            temp_f: None,
            display_temp_f: None,
            heater_readout: None,
            target_f: None,
            battery_pct: None,
            charging: false,
            carta_charge_status: None,
            hot: false,
            state_pending: false,
            curve: false,
            remaining_s: None,
            progress: None,
            profile: None,
            score: None,
            led: None,
            opacity: if op.is_finite() {
                op.clamp(dewpoint_core::store::MIN_OPACITY, 1.0)
            } else {
                1.0
            },
        };
        if let Some(c) = s.carta.as_ref() {
            d.source = Source::CartaReadOnly;
            d.name = Some(&c.name);
            d.state = if !c.connected {
                "Offline"
            } else if c.stale {
                "CARTA stale"
            } else if c.sample.is_none() {
                "CARTA waiting"
            } else {
                "CARTA read-only"
            };
            d.state_color = if c.connected && !c.stale {
                p.secondary
            } else {
                DIM
            };
            if c.connected && !c.stale {
                if let Some(sample) = c.sample.as_ref() {
                    d.temp_f = sample.current_temp_f.and_then(|x| valid(x as f64));
                    d.display_temp_f=d.temp_f; // CARTA read-only sample remains exact.
                    d.battery_pct = sample.reported_battery_percent().map(f64::from);
                    d.carta_charge_status=sample.charging;
                    d.charging = sample.charging==Some(true);
                    // CARTA's reported setting and timer are not verified active session/target.
                }
            }
            return d;
        }
        match s.connection.status {
            ConnStatus::Disconnected => return d,
            ConnStatus::Connecting => {
                d.source = Source::Connecting;
                d.state = "Connecting";
                d.state_color = p.primary;
                return d;
            }
            ConnStatus::Error => {
                d.source = Source::Error;
                d.state = "Connection error";
                d.state_color = RED;
                return d;
            }
            ConnStatus::Connected => {}
        }
        let Some(device) = s.device.as_ref() else {
            d.source = Source::Connecting;
            d.state = "Connecting";
            d.state_color = p.primary;
            return d;
        };
        d.source = if device.is_demo {
            Source::Simulator
        } else {
            Source::Puffco
        };
        d.name = Some(&device.name);
        // Exact ID, sequence, age and connected gate. Never substitute raw live.temp_f.
        let accepted=temp.visible(!s.live.stale,s.live.temp_display_epoch,
            s.live.temp_display_sequence,now).filter(|t|t.temp_f.is_finite());
        d.temp_f=accepted.map(|t|t.temp_f);
        d.display_temp_f=accepted.map(|t|observer.map_or(t.temp_f,|o|o.presentation_for(t,now)));
        d.heater_readout=Some(HeaterReadout::from_live(device.family,&s.live));
        if s.live.stale {
            d.state = "Telemetry stale";
            d.state_color = GOLD;
            return d;
        }
        // A newly connected physical device may publish identity and an early
        // temperature/state pair before the first full telemetry observation.
        // Render only that pair if present, never cached/default session, heater
        // or battery values from an unobserved full snapshot.
        if d.source == Source::Puffco && s.live.updated_ms == 0 {
            d.state_pending = true;
            d.heater_readout = Some(HeaterReadout::Unobserved);
            if let Some(sample) = accepted {
                d.state = sample.state.label();
                d.state_color = state_color(p, sample.state);
                d.hot = sample.state.is_heating();
            } else {
                d.state = "Telemetry waiting";
                d.state_color = GOLD;
            }
            return d;
        }
        let state = accepted.map_or(s.live.state, |sample| sample.state);
        d.apply_session_state(p, s, state);
        // Puffco uses a zero-valued initial/fallback reading; without battery
        // provenance in LiveTelemetry an exact zero cannot be distinguished
        // from an unavailable reading. Positive sub-percent values are not that sentinel.
        d.battery_pct = battery(s.live.battery_pct).filter(|v| *v > 0.);
        d.charging = s.live.charging() && d.battery_pct.is_some();
        if s.lantern.active {
            let rgb = s.lantern.frame_rgb.unwrap_or(s.led.color);
            d.led = Some((rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32);
        }
        d
    }
    fn apply_session_state(&mut self, p:Palette, s:&'a Snapshot, state:OpState) {
        let d = self;
        d.state_pending = state != s.live.state;
        d.state = state.label();
        d.state_color = state_color(p, state);
        d.hot = state.is_heating()
            || s.live.heating
            || s.live.state.is_heating()
            || s.session.active
            || s.curve_run.is_some();
        d.curve = s.curve_run.is_some();
        let profile = s.active_slot.filter(|&slot| (slot as usize) < dewpoint_core::profile::SLOT_COUNT)
            .and_then(|slot| {
                let mut profiles = s.profiles.iter().filter(|p| p.slot == slot);
                let first = profiles.next()?;
                profiles.next().is_none().then_some(first)
            });
        d.profile = profile.map(|p| p.name.as_str());
        // The new operating state can be displayed at once, but session-specific
        // setpoint/time/score still belong to the previous committed snapshot.
        if d.state_pending {
            d.target_f = None;
            d.remaining_s = None;
            d.progress = None;
            d.score = None;
            return;
        }
        d.target_f = if d.hot {
            pos(s.live.target_f)
        } else {
            // The idle target comes from the uniquely identified active slot,
            // not a positional vector lookup or a previous session target.
            profile.and_then(|pr| pos(pr.temp_f))
        };
        if d.hot {
            if let Some(r) = &s.curve_run {
                d.remaining_s = nonnegative(r.remaining_s);
                d.progress = ratio(r.elapsed_s, r.duration_s);
            } else if s.session.active {
                let planned = pos(s.session.planned_s).or_else(|| pos(s.live.total_s));
                let elapsed = if s.session.elapsed_s > 0. {
                    nonnegative(s.session.elapsed_s)
                } else {
                    nonnegative(s.live.elapsed_s)
                };
                d.remaining_s = if s.session.remaining_s > 0. {
                    nonnegative(s.session.remaining_s)
                } else {
                    planned.zip(elapsed).map(|(p, e)| (p - e).max(0.))
                };
                d.progress = elapsed.zip(planned).and_then(|(e, p)| ratio(e, p));
            } else {
                // No session timer has been observed yet during warm-up: zero
                // is a raw fallback, not an actual countdown to completion.
                d.progress = ratio(s.live.elapsed_s, s.live.total_s);
                d.remaining_s = pos(s.live.total_s)
                    .and_then(|_| nonnegative(s.live.remaining_s))
                    .or_else(|| valid(s.live.remaining_s).filter(|v| *v > 0.));
            }
        }
        d.score = if s.session.active && s.settings.live_scoring {
            s.live_score.as_ref().filter(|sc| sc.total.is_finite() && (sc.scoring_version < 3 || !s.live.stale))
        } else {
            None
        };
    }
    pub fn source_label(&self) -> Option<&'static str> {
        match self.source {
            Source::Simulator => Some("SIM"),
            Source::CartaReadOnly => Some("READ ONLY"),
            _ => None,
        }
    }
    #[cfg(test)]
    pub fn shows_stop_boost(&self) -> bool {
        self.hot || self.curve
    }
    fn temp_label(&self) -> String {
        self.display_temp_f
            .map(|v| format!("{v:.0}"))
            .unwrap_or_else(|| "\u{2014}".into())
    }
    fn temp_color(&self, _p: Palette) -> u32 {
        if self.display_temp_f.is_some() { TEXT } else { MUTED }
    }
    fn battery_label(&self) -> Option<String> {
        self.battery_pct
            .map(|v| {
                if self.source==Source::CartaReadOnly && self.carta_charge_status.is_none() {
                    // Keep a valid level visible without asserting the charge state.
                    return format!("{v:.0}% · ?");
                }
                let status = if self.charging { "\u{26a1}" } else { "\u{25b1}" };
                if v > 0. && v < 1. { format!("{status} <1%") }
                else { format!("{status} {v:.0}%") }
            })
    }
    fn carta_short_status(&self)->&'static str {
        match self.state {
            "CARTA stale"=>"Stale",
            "CARTA waiting"=>"Waiting",
            "Offline"=>"Disconnected",
            _=>"Live status",
        }
    }
    fn status_label(&self) -> String {
        if self.state_pending {
            return self.state.to_string();
        }
        if self.hot {
            self.remaining_s
                .map(|v| {
                    let n = v.round() as u64;
                    format!("{}:{:02}", n / 60, n % 60)
                })
                .unwrap_or_else(|| self.state.to_string())
        } else {
            self.state.to_string()
        }
    }
}
fn capsule(txt: impl Into<String>, accent: u32, height: f32) -> El {
    el().h(height).min_h(height)
        .radius(height / 2.)
        .px(8.)
        .center()
        .fill(ca(0x080d18, 0.54))
        .linear_gradient(2.35,[(0.,ca(0xffffff,0.08)),(1.,ca(0xffffff,0.0))])
        .border(1., ca(0xffffff, 0.18))
        .child(label(txt, 10.5, 550., accent))
}
fn battery_capsule(d:&HudModel<'_>,accent:u32)->Option<El> {
    let value=d.battery_label()?;
    let capsule=capsule(value,accent,20.);
    if d.source==Source::CartaReadOnly {
        let detail=match d.carta_charge_status {
            Some(true)=>"Charging",
            Some(false)=>"Not charging",
            None=>"Charge status unavailable",
        };
        Some(capsule.key("hud-carta-battery").help(format!("Reported battery: {:.0}%. {detail}.",d.battery_pct.unwrap_or_default())))
    } else { Some(capsule) }
}
fn carta_hud_status(d:&HudModel<'_>,p:Palette)->El {
    col().grow(1.).min_w(0.).gap(1.)
        .child(label("READ ONLY",11.,650.,p.secondary))
        .child(label(d.carta_short_status(),10.5,550.,d.state_color)
            .key("hud-carta-state").role("status").min_w(0.).wrap())
}
fn dot(d: &HudModel<'_>, radius: f32) -> El {
    let color = d.led.unwrap_or(d.state_color);
    el().size(radius * 2., radius * 2.)
        .radius(radius)
        .fill(c(color))
}
fn temperature(p: Palette, d: &HudModel<'_>, size: f32, unit: f32) -> El {
    let mut detail = d.temp_f.map_or_else(|| "No fresh accepted primary temperature.".into(),
        |v|if d.source==Source::CartaReadOnly {format!("Latest accepted CARTA reading: {v} F.")}
            else {format!("Latest accepted primary sensor reading: {v} F. Display easing only.")});
    if let Some(heater)=d.heater_readout {
        detail.push(' ');
        detail.push_str(&heater.detail());
    }
    row()
        .key("hud-temperature-readout")
        .gap(3.)
        .center_y()
        .role("status")
        .label(d.temp_f.map_or_else(||"Temperature unavailable".into(),|v|format!("Measured temperature {v:.0} degrees Fahrenheit")))
        .help(detail)
        .child(mono(d.temp_label(), size, d.temp_color(p)))
        .child(label("\u{00b0}F", unit, 550., MUTED))
}
fn heater_warning(d: &HudModel<'_>, compact: bool) -> Option<El> {
    let heater = d.heater_readout?;
    let warning = heater.warning()?;
    let content = if compact {
        label(warning, 9.5, 600., GOLD)
    } else {
        capsule(warning, GOLD, 20.)
    };
    let detail = heater.detail();
    Some(content.key("hud-heater-readiness").role("status").label(detail.clone()).help(detail))
}
fn track(frac: Option<f32>, accent: u32, height: f32) -> El {
    let mut bar = row()
        .w_full()
        .h(height)
        .radius(height / 2.)
        .fill(ca(0xffffff, 0.09));
    if let Some(f) = frac {
        let f = f.clamp(0., 1.);
        if f > 0. {
            bar = bar.child(el().grow(f).h_full().radius(height / 2.).fill(c(accent)));
        }
        if f < 1. {
            bar = bar.child(el().grow(1. - f));
        }
    }
    bar
}
fn rail(p: Palette, d: &HudModel<'_>, width: f32) -> El {
    if d.hot {
        return track(
            d.progress,
            if d.curve { p.secondary } else { p.primary },
            5.,
        );
    }
    let mut r = el()
        .w_full()
        .h(5.)
        .center()
        .child(el().w_full().h(2.).radius(1.).fill(ca(0xffffff, 0.10)));
    if let Some(t) = d.target_f {
        let f = ((t - 400.) / 244.).clamp(0.015, 0.985) as f32;
        r = r.child(
            el().absolute((width * f - 1.8).max(0.), 0.7)
                .size(3.6, 3.6)
                .radius(1.8)
                .fill(c(p.secondary)),
        );
    }
    r
}
fn score_color(p: Palette, g: &str) -> u32 {
    match g {
        "S+" => p.primary,
        "S" => p.secondary,
        "A" => GREEN,
        "B" => p.iris,
        "C" => GOLD,
        "-" => MUTED,
        _ => RED,
    }
}
fn score_cluster(p: Palette, sc: &LiveScore, large: bool) -> El {
    if sc.scoring_version >= 3 {
        let tracking=crate::intelligence::measured_value(sc.measurement.filter(|_|sc.scoring_version==3).and_then(|q|q.target_tracking_pct),0,"%");
        let readable=if tracking=="Unavailable" { "—".into() } else {tracking};
        let reading=mono(readable,if large {26.}else{22.},p.secondary)
            .help("Observed target tracking: valid samples within ±10°F; not material or airflow.");
        return if large {col().gap(1.).child(label("TARGET TRACKING",9.,500.,DIM)).child(reading)}else{reading};
    }
    let g = score_color(p, &sc.grade);
    let n = mono(
        format!("{:.0}", sc.total.clamp(0., 100.)),
        if large { 26. } else { 22. },
        g,
    );
    let mut r = row().gap(5.).center_y().child(n).child(capsule(
        &sc.grade,
        g,
        if large { 20. } else { 18. },
    ));
    if large && sc.trend.is_finite() {
        r = r.child(label(
            if sc.trend > 0.05 {
                format!("\u{2191} {:.1}", sc.trend)
            } else if sc.trend < -0.05 {
                format!("\u{2193} {:.1}", sc.trend.abs())
            } else {
                "steady".into()
            },
            10.5,
            500.,
            if sc.trend > 0.05 {
                GREEN
            } else if sc.trend < -0.05 {
                RED
            } else {
                MUTED
            },
        ));
    }
    if large {
        col()
            .gap(1.)
            .child(label("THERMAL SCORE", 9., 500., DIM))
            .child(r)
    } else {
        r
    }
}
fn score_bars(p: Palette, sc: &LiveScore) -> El {
    let mut block = col().w(104.).gap(0.);
    if sc.scoring_version >= 3 {
        let Some(q)=sc.measurement.filter(|_|sc.scoring_version==3) else {
            return block.child(label("No telemetry",9.,500.,DIM));
        };
        for (key, detail, raw, color) in [
            ("TR","Target tracking (valid samples within ±10°F)",q.target_tracking_pct,p.primary),
            ("CV","Telemetry coverage (gaps excluded)",q.coverage_pct,p.secondary),
            ("EL","Observed time vs plan (not material completion)",q.planned_elapsed_pct,p.iris),
        ] {
            let f=raw.filter(|v|v.is_finite()&&(0.0..=100.).contains(v)).map(|v|(v/100.) as f32);
            block=block.child(row().w(104.).h(10.).gap(5.).center_y()
                .help(format!("{detail}: {}",crate::intelligence::measured_value(raw,0,"%")))
                .child(label(key,8.5,500.,DIM).w(17.)).child(track(f,color,3.)));
        }
        return block;
    }
    let v2 = sc.scoring_version == 2;
    let rows: &[(&str, &str, f64, f64, u32)] = if v2 {
        &[
            ("CN", if sc.draw_estimate.is_some() { "Legacy thermal event consistency" } else { "Thermal consistency" }, sc.consistency, 45., p.primary),
            ("TD", "Under-target temperature deficit (legacy)", sc.pull, 25., 0x67e4ae),
            ("ST", "Stability", sc.stability, 5., p.secondary),
            ("RG", "Legacy temperature range points", sc.extraction, 10., PINK),
            ("EL", "Legacy elapsed-time points", sc.completion, 10., p.iris),
            ("SM", "Smoothness", sc.smoothness, 5., GOLD),
        ]
    } else {
        &[
            ("ST", "Stability", sc.stability, 30., p.secondary),
            ("TR", "Target tracking", sc.precision, 30., p.primary),
            ("RG", "Legacy temperature range points", sc.extraction, 15., PINK),
            ("EL", "Legacy elapsed-time points", sc.completion, 15., p.iris),
            ("SM", "Smoothness", sc.smoothness, 10., GOLD),
        ]
    };
    let append = |name: &str, detail: &str, val: f64, max: f64, c: u32| {
        let f = valid(val).map(|v| (v / max).clamp(0., 1.) as f32);
        row()
            .w(104.)
            .h(8.)
            .gap(5.)
            .center_y()
            .help(format!(
                "{detail}: {}",
                if val.is_finite() {
                    format!("{val:.1} / {max:.0}")
                } else {
                    "\u{2014}".into()
                }
            ))
            .child(label(name, 8.5, 500., DIM).w(17.))
            .child(track(f, c, 3.))
    };
    for &(name, detail, val, max, c) in rows {
        block = block.child(append(name, detail, val, max, c));
    }
    if !v2 {
        if let Some(draw) = sc.draw_estimate {
            block = block.child(append(
                "DR",
                "Legacy inferred thermal event consistency",
                draw.consistency_pct,
                100.,
                p.secondary,
            ));
        }
    }
    block
}
fn device_tag(d: &HudModel<'_>, p: Palette) -> Option<El> {
    d.source_label().map(|s| capsule(s, p.secondary, 18.))
}
fn disabled_action(text: &str, glyph: &str, accent: u32, circular: bool, d: f32) -> El {
    let mut b = el()
        .radius(d / 2.)
        .h(d).min_h(d)
        .center()
        .fill(ca(0xffffff, 0.06))
        .border(1., ca(accent, 0.17))
        .role("button")
        .label(text)
        .disabled(true)
        .aria_disabled(true)
        .no_window_drag()
        .help("Read-only HUD; device commands unavailable here");
    if circular {
        b = b.w(d).child(icon(glyph, 15., MUTED, true));
    } else {
        b = b.px(12.).child(
            row()
                .gap(4.)
                .center_y()
                .child(icon(glyph, 12., MUTED, true))
                .child(label(text, 11.5, 600., MUTED)),
        );
    }
    b
}
/// Render-time eligibility only. Each enabled button carries the exact
/// shared RenderControl and State rechecks current identity/safety before dispatch.
#[derive(Clone, Debug)]
pub struct HudControls {
    expected: RenderControl,
    start: bool,
    stop: bool,
    boost: bool,
    prefer_stop: bool,
    start_reason: Option<String>,
}
impl HudControls {
    pub fn capture(
        mode: Option<SessionMode>,
        live_launch: bool,
        closed: bool,
        snap: &Snapshot,
        now_ms: u64,
        pending_nonstop: bool,
    ) -> Option<Self> {
        let expected = RenderControl::capture(mode, live_launch, closed, snap)?;
        let can = |intent| {
            expected.permits(
                mode,
                live_launch,
                closed,
                snap,
                now_ms,
                pending_nonstop,
                intent,
            )
        };
        let start_reason = expected
            .plan(mode, live_launch, closed, snap, now_ms, pending_nonstop, ControlAction::Start)
            .err()
            .map(|reason| reason.reason());
        let start = start_reason.is_none();
        let stop = can(ControlAction::Stop);
        let boost = can(ControlAction::Boost);
        // Do not rely on stale presentation `hot`: Stop is still available on
        // the verified device during stale/uncertain or pending-start states.
        let prefer_stop = snap.live.heating
            || snap.live.state.is_heating()
            || snap.session.active
            || snap.curve_run.is_some()
            || pending_nonstop
            || (!start && stop);
        Some(Self {
            expected,
            start,
            stop,
            boost,
            prefer_stop,
            start_reason,
        })
    }
    fn with_display_state(mut self, d: &HudModel<'_>) -> Self {
        if d.state_pending {
            self.start = false;
            self.boost = false;
            self.prefer_stop = self.stop;
            self.start_reason = Some("Waiting for the current device operation.".into());
        }
        self
    }
    pub fn permits(&self, intent: &ControlAction) -> bool {
        match intent {
            ControlAction::Start => self.start,
            ControlAction::Stop => self.stop,
            ControlAction::Boost => self.boost,
            _ => false,
        }
    }
    pub fn primary_intent(&self) -> ControlAction {
        if self.prefer_stop {
            ControlAction::Stop
        } else {
            ControlAction::Start
        }
    }
}
fn live_action(
    text: &str,
    glyph: &str,
    accent: u32,
    circular: bool,
    d: f32,
    controls: Option<&HudControls>,
    intent: ControlAction,
) -> El {
    let Some(bound) = controls.filter(|c| c.permits(&intent)) else {
        return disabled_action(text, glyph, accent, circular, d);
    };
    let key = match intent {
        ControlAction::Start => "hud-live-start",
        ControlAction::Stop => "hud-live-stop",
        ControlAction::Boost => "hud-live-boost",
        _ => return disabled_action(text, glyph, accent, circular, d),
    };
    let expected = bound.expected.clone();
    let primary = matches!(intent, ControlAction::Start | ControlAction::Stop);
    let ink = if primary { crate::bound_pages::dashboard::button_ink(accent) } else { TEXT };
    let mut b = el()
        .key(key)
        .radius(d / 2.)
        .h(d).min_h(d)
        .center()
        .fill(if primary { c(accent) } else { ca(0x0d1421, 0.82) })
        .linear_gradient(2.35,[
            (0.,ca(0xffffff,if primary{0.12}else{0.15})),
            (0.65,ca(0xffffff,0.00)),
            (1.,ca(0x000000,0.05)),
        ])
        .border(1., if primary { ca(accent,0.42) } else { ca(0xffffff,0.24) })
        .role("button")
        .label(text)
        .focusable(true)
        .no_window_drag()
        .cursor(rune::Cursor::Pointer)
        .focus_ring(2., 1., c(accent))
        .hover_brightness(1.10)
        .press_scale(0.96)
        .help(match intent {
            ControlAction::Stop => match &bound.start_reason {
                Some(reason) if !bound.boost => format!("Stop heating. {reason}"),
                _ => "Stop heating on the currently verified device".into(),
            },
            ControlAction::Start => String::from("Start the verified active profile"),
            _ => String::from("Boost the verified current session"),
        })
        .on_press(move |s: &mut State| {
            s.request_physical_control(expected.clone(), intent.clone())
        });
    if circular {
        b = b.w(d).child(icon(glyph, 15., ink, true));
    } else {
        b = b.px(12.).child(
            row()
                .gap(4.)
                .center_y()
                .child(icon(glyph, 12., ink, true))
                .child(label(text, 11.5, 650., ink)),
        );
    }
    b
}
fn primary_action(
    d: &HudModel<'_>,
    p: Palette,
    circular: bool,
    size: f32,
    gate: Option<&HudControls>,
) -> El {
    let stopping = d.hot || d.curve || d.state_pending || gate.is_some_and(|g| g.primary_intent() == ControlAction::Stop);
    live_action(
        if stopping {
            if d.curve { "Stop Curve" } else { "Stop" }
        } else {
            "Start"
        },
        if stopping { "\u{E46C}" } else { "\u{E3D0}" },
        if stopping { RED } else { p.primary },
        circular,
        size,
        gate,
        if stopping {
            ControlAction::Stop
        } else {
            ControlAction::Start
        },
    )
}
fn controls(p: Palette, d: &HudModel<'_>, layout: HudLayout, gate: Option<&HudControls>) -> El {
    if d.source == Source::CartaReadOnly {
        return row()
            .center_y()
            .child(capsule("Read-only telemetry", p.secondary, 24.));
    }
    let mut row = row()
        .gap(8.)
        .center_y()
        .no_window_drag()
        .child(primary_action(d, p, false, 26., gate));
    if (d.hot || d.curve) && !d.state_pending {
        row = row.child(live_action(
            "Boost",
            "\u{E2DE}",
            p.iris,
            false,
            26.,
            gate,
            ControlAction::Boost,
        ));
    }
    if layout.show_quick_chips && d.hot && !d.state_pending {
        row = row
            .child(disabled_action(
                "\u{2212}10\u{00b0}F",
                "\u{E32A}",
                p.secondary,
                false,
                24.,
            ))
            .child(disabled_action(
                "+10\u{00b0}F",
                "\u{E3D4}",
                p.secondary,
                false,
                24.,
            ));
    }
    row
}
fn full(
    prefs: Option<&crate::experience::Experience>,
    p: Palette,
    d: &HudModel<'_>,
    layout: HudLayout,
    width: f32,
    height: f32,
    gate: Option<&HudControls>,
) -> El {
    let mut header = row()
        .w_full()
        .h(22.)
        .gap(8.)
        .center_y()
        .child(dot(d, 4.))
        .child(label(d.state, 12., 650., TEXT).role("status"));
    if let Some(tag) = device_tag(d, p) {
        header = header.child(tag);
    }
    if d.curve {
        header = header.child(capsule("CURVE", p.secondary, 20.));
    }
    if let Some(warning)=heater_warning(d,false) {
        header=header.child(warning);
    }
    // Profile/device may be long: constrain and omit if room scarce.
    let show_name = width >= if d.heater_readout.is_some_and(|h|h.warning().is_some()) { 680. } else { 560. };
    if show_name {
        if let Some(name) = d.profile.or(d.name) {
            header = header.child(label(
                name.chars().take(20).collect::<String>(),
                11.5,
                500.,
                TEXT,
            ));
        }
    }
    header = header.child(el().grow(1.));
    if d.hot {
        header = header.child(capsule(d.status_label(), TEXT, 20.));
    }
    if let Some(b)=battery_capsule(d,if d.charging {p.primary}else{MUTED}) {
        header=header.child(b);
    }
    let option=|name:&str| prefs.map_or(0,|x|x.setting(name));
    use crate::appearance_controls::PreferenceRange;
    let temp_px=prefs.map_or(34,|x|PreferenceRange::TEMP.value(x));
    let score_pct=prefs.map_or(100,|x|PreferenceRange::SCORE.value(x));
    let temperature=temperature(p,d,temp_px as f32,14.);
    let mut score=row().gap(8.).center_y();
    if let Some(sc)=d.score.filter(|_| option("hide")==0){
        if layout.score_bars && option("bars")==0 { score=score.child(score_bars(p,sc)); }
        score=score.child(score_cluster(p,sc,score_pct>90).scale(score_pct as f32/100.));
    }
    let mut main=row().w_full().center_y().gap(14.);
    if option("hud_order")==1{
        main=main.child(score).child(el().grow(1.)).child(temperature);
    }else{
        main=main.child(temperature);
        if d.score.is_none() || width>=600. {
            if let Some(t)=d.target_f{
                main=main.child(col().key("hud-target-setpoint").gap(2.)
                    .child(label("Target",10.5,550.,MUTED))
                    .child(mono(format!("{t:.0}\u{00b0}F"),13.,p.secondary).key("hud-target-value")));
            }
        }
        main=main.child(el().grow(1.)).child(score);
    }
    // Exact original horizontal/vertical inner padding and source row heights; font shaping
    // differences can still alter intrinsic height, so native capture remains the promotion gate.
    let inner_h = (height - 2. * CARD_MARGIN - 18.).max(0.);
    let gap = ((inner_h - (22. + 40. + 5. + 26.)) / 3.).clamp(5., 16.);
    col()
        .w_full()
        .h_full()
        .px(16.)
        .py(9.)
        .gap(gap)
        .center_y()
        .child(header.window_drag_only())
        .child(main.window_drag_only())
        .child(rail(p, d, (width - 2. * CARD_MARGIN - 32.).max(0.)))
        .child(controls(p, d, layout, gate))
}
fn compact(
    p: Palette,
    d: &HudModel<'_>,
    layout: HudLayout,
    width: f32,
    height: f32,
    gate: Option<&HudControls>,
) -> El {
    let bsize = (height - 2. * CARD_MARGIN - 16. - 4.).clamp(24., 30.);
    let mut band = row()
        .grow(1.)
        .gap(9.)
        .center_y()
        .window_drag_only()
        .child(dot(d, 4.))
        .child(temperature(p, d, 28., 12.5));
    if d.source == Source::CartaReadOnly {
        band=band.child(carta_hud_status(d,p));
        if layout.compact_battery {
            if let Some(b)=battery_capsule(d,MUTED) {band=band.child(b);}
        }
        return row()
            .w_full()
            .h_full()
            .px(12.)
            .py(8.)
            .center_y()
            .child(band);
    }
    if let Some(tag) = device_tag(d, p) {
        band = band.child(tag);
    }
    if width >= 460. && d.score.is_none() {
        if let Some(t) = d.target_f {
            band = band.child(
                row()
                    .gap(4.)
                    .center_y()
                    .child(label("SET", 9., 500., DIM))
                    .child(mono(format!("{t:.0}\u{00b0}F"), 12.5, p.secondary)),
            );
        }
    }
    let state = label(d.status_label(), 12., 600., d.state_color)
        .key("hud-compact-state").min_w(0.).truncate();
    let mut status = col().grow(1.).min_w(0.).gap(2.).child(state);
    if let Some(warning)=heater_warning(d,true) {
        status=status.child(warning);
    }
    if d.hot && !d.state_pending && height >= 84. {
        if let Some(progress) = d.progress {
            status = status.child(track(Some(progress), if d.curve {p.secondary} else {p.primary}, 3.)
                .key("hud-compact-progress").help("Progress calculated from observed elapsed and planned duration."));
        }
    }
    band = band.child(status);
    if width >= 490. {
        if let Some(sc) = d.score {
            band = band.child(score_cluster(p, sc, false));
        }
    }
    let crowded = d.hot || d.state_pending || d.heater_readout.is_some_and(|h| h.warning().is_some());
    if layout.compact_battery && d.score.is_none() && (!crowded || width >= 540.) {
        if let Some(b) = d.battery_label() {
            band = band.child(capsule(b, MUTED, 20.));
        }
    }
    let mut r = row()
        .w_full()
        .h_full()
        .px(10.)
        .py(6.)
        .gap(5.)
        .center_y()
        .child(band)
        .child(primary_action(d, p, true, bsize, gate));
    if (d.hot || d.curve) && !d.state_pending {
        r = r.child(live_action(
            "Boost",
            "\u{E2DE}",
            p.iris,
            true,
            bsize,
            gate,
            ControlAction::Boost,
        ));
    }
    r
}
fn tiny(
    p: Palette,
    d: &HudModel<'_>,
    layout: HudLayout,
    width: f32,
    height: f32,
    gate: Option<&HudControls>,
) -> El {
    let bsize = (height - 2. * CARD_MARGIN - 16. - 4.).clamp(28., 36.);
    let mut band = row()
        .grow(1.)
        .gap(9.)
        .center_y()
        .window_drag_only()
        .child(dot(d, 4.5))
        .child(temperature(p, d, 24., 11.));
    let mut status=if d.source==Source::CartaReadOnly {carta_hud_status(d,p)} else {
        col().grow(1.).gap(2.).child(label(d.status_label().chars().take(17).collect::<String>(),12.5,600.,d.state_color))
    };
    if d.source == Source::Simulator {
        status = status.child(label("SIM", 9., 600., p.secondary));
    } else if layout.tiny_sublabel && d.hot {
        status = status.child(label(
            if d.curve { "CURVE" } else { d.state },
            9.,
            500.,
            DIM,
        ));
    }
    if let Some(warning)=heater_warning(d,true) {
        status=status.child(warning);
    }
    band = band.child(status);
    if width >= 345. {
        if let Some(sc) = d.score {
            band = band.child(capsule(&sc.grade, score_color(p, &sc.grade), 19.));
        }
    }
    let mut r = row()
        .w_full()
        .h_full()
        .px(11.)
        .py(6.)
        .gap(6.)
        .center_y()
        .child(band);
    if d.source != Source::CartaReadOnly {
        r = r.child(primary_action(d, p, true, bsize, gate));
    }
    r
}
fn micro(p: Palette, d: &HudModel<'_>, width: f32, height: f32) -> El {
    let avail = (width - 2. * CARD_MARGIN - 24. - 16.).max(0.);
    let h = (height - 2. * CARD_MARGIN - 12.).max(0.);
    let mut content = row()
        .w_full()
        .h_full()
        .px(12.)
        .py(6.)
        .gap(7.)
        .center_y()
        .window_drag_only();
    if avail < 18. || h < 8. {
        return content;
    }
    let r = (h * 0.10).clamp(2.5, 5.);
    // Prioritize the source marker before any numeric reading at very small widths.
    if let Some(tag) = d.source_label() {
        if avail < 100. {
            return content.child(dot(d, r)).child(if d.source==Source::CartaReadOnly {
                label(tag,8.,600.,DIM).role("status").label(format!("CARTA monitor only: {}",d.carta_short_status()))
            } else {label(tag,8.,600.,DIM)});
        }
    }
    let size = (h * 0.66).clamp(13., 28.).min(avail * 0.42).max(10.);
    content = content
        .child(dot(d, r))
        .child(temperature(p, d, size, (size * 0.42).max(7.5)));
    // Never present a simulator or CARTA value as anonymous real data, even in Micro.
    if let Some(tag) = d.source_label() {
        content = content.child(if d.source==Source::CartaReadOnly {
            label(tag,8.,500.,DIM).role("status").label(format!("CARTA monitor only: {}",d.carta_short_status()))
        } else {label(tag,8.,500.,DIM)});
    }
    content
}
/// Native HUD: reserve a dedicated caption area below the original telemetry
/// only once the native window reports that the expansion is complete.
#[cfg(test)]
pub fn view_with_hud_glass(
    p: Palette, s:&Snapshot, temp:&DisplayTemperatureState, size:(f32,f32),
    now:Instant, gate:Option<&HudControls>, subtitle:Option<&HudSubtitle>,
    glass: crate::glass_surface_candidate::HudGlass, expansion:Option<(f32,f32)>,
    observer:Option<&crate::display_observer::DisplayObserver>,
) -> El {
    configured(None,p,s,temp,size,now,gate,subtitle,glass,expansion,observer)
}
/// A completion card is ephemeral UI for the currently connected Puffco,
/// not a substitute for connection or telemetry status. The cached display
/// string alone contains no identity, so recheck the current result's serial.
fn adaptive_summary<'a>(prefs: Option<&'a crate::experience::Experience>,
    s: &Snapshot, d: &HudModel<'_>, gate: Option<&HudControls>) -> Option<&'a str> {
    if d.source != Source::Puffco || s.live.stale || s.live.updated_ms == 0
        || s.live.heating || d.hot || d.state_pending
        || gate.is_some_and(|g| g.primary_intent() == ControlAction::Stop)
    { return None; }
    let device = s.device.as_ref()?;
    let result = s.last_result.as_ref()?;
    if device.serial.trim().is_empty() || device.serial != result.device_serial
        || device.family != result.family || result.id.trim().is_empty()
    { return None; }
    let cached = prefs?.summary.as_deref()?;
    let current = format!("{}  \u{00b7}  {:.1} points  \u{00b7}  +{} XP", result.grade(), result.total(), result.xp());
    (cached == current.as_str()).then_some(cached)
}

pub fn configured(prefs:Option<&crate::experience::Experience>,
    p: Palette, s:&Snapshot, temp:&DisplayTemperatureState, size:(f32,f32),
    now:Instant, gate:Option<&HudControls>, subtitle:Option<&HudSubtitle>,
    glass: crate::glass_surface_candidate::HudGlass, expansion:Option<(f32,f32)>,
    observer:Option<&crate::display_observer::DisplayObserver>,
) -> El {
    let p=crate::studio::hud(p,s,prefs);
    let (w, h) = size;
    let (base_h, reserve) = subtitle
        .and(expansion)
        .filter(|(base,reserve)| *base >= crate::hud_native::MIN_SIZE.1 && *reserve >= HUD_SUBTITLE_MIN_RESERVE
            && h + 1. >= *base + *reserve)
        .map_or((h,0.), |(base,reserve)| (base,reserve));
    let d = HudModel::from_snapshot_with_display(p,s,temp,now,observer);
    // Even a mistakenly retained live gate cannot make demo/CARTA/offline
    // presentation interactive. State additionally rechecks exact identity.
    let gate = gate.filter(|_| d.source == Source::Puffco);
    let gated_controls = gate.filter(|_| d.state_pending).cloned()
        .map(|g| g.with_display_state(&d));
    let gate = gated_controls.as_ref().or(gate);
    if !w.is_finite() || !h.is_finite() || w < 48. || h < 36. {
        return el().key("hud-too-small");
    }
    let layout = HudLayout::from_size(w, base_h);
    let pearl = p.pearl();
    let base = mix(p.bottom, p.tint, 0.035);
    // One glass plane gives the floating HUD a functional hierarchy. Retain
    // exact preset opacity and the optional native leaf rather than stacking
    // numerous decorative overlays on top of the telemetry.
    let rim_tint = mix(p.tint, d.led.unwrap_or(p.tint), 0.25);
    let rim_strength = 0.14 + 0.14 * glass.light();
    let content = if d.source == Source::Offline {
        col()
            .w_full()
            .h_full()
            .center()
            .px(8.)
            .child(label(
                if matches!(layout.tier,HudTier::Micro) {"Offline"} else {"Offline, please connect"},
                match layout.tier { HudTier::Micro => 12., HudTier::Tiny => 18., _ => 24. },
                700., DIM).min_w(0.).truncate())
    } else {
        match layout.tier {
            HudTier::Full if prefs.is_some_and(|x|x.setting("mini")==1) => compact(p,&d,layout,w,base_h,gate),
            HudTier::Full if prefs.is_some_and(|x|x.setting("adaptive")==1) && !s.live.heating && !d.hot && !d.state_pending && !gate.is_some_and(|g|g.primary_intent() == ControlAction::Stop) => {
                if let Some(summary)=adaptive_summary(prefs,s,&d,gate){
                    col().w_full().h_full().center().child(label("SESSION COMPLETE",11.,600.,p.primary)).child(label(summary,18.,600.,TEXT))
                }else{compact(p,&d,layout,w,base_h,gate)}
            }
            HudTier::Full => full(prefs,p, &d, layout, w, base_h, gate),
            HudTier::Compact => compact(p, &d, layout, w, base_h, gate),
            HudTier::Tiny => tiny(p, &d, layout, w, base_h, gate),
            HudTier::Micro => micro(p, &d, w, base_h),
        }
    };
    let cw = w - 2. * CARD_MARGIN;
    let ch = h - 2. * CARD_MARGIN;
    let native_leaf=crate::glass_surface_candidate::native_hud_leaf(glass,base,(cw,ch),CARD_RADIUS,d.opacity);
    let mut card = el()
        .key("hud-card")
        .window_drag_only()
        .absolute(CARD_MARGIN, CARD_MARGIN)
        .size(cw, ch)
        .radius(CARD_RADIUS)
        .fill(if native_leaf.is_some() {rune::Color::TRANSPARENT} else {ca(base,glass.alpha()*d.opacity)})
        .border_linear_gradient(
            1., 2.25,
            [
                (0., ca(pearl, (0.20 + 0.30 * glass.light()) * d.opacity)),
                (0.30, ca(pearl, 0.13 * d.opacity)),
                (0.66, ca(rim_tint, 0.08 * d.opacity)),
                (1., ca(rim_tint, rim_strength * d.opacity)),
            ],
        )
        .box_shadow(rune::Shadow {
            inset: true,
            y: 1.0,
            blur: 2.0,
            color: ca(pearl, (0.09 + 0.18 * glass.light()) * d.opacity),
            ..Default::default()
        })
        .shadow(2., 8., ca(0x010208, 0.26 * d.opacity))
        .shadow_outside();
    if let Some(leaf)=native_leaf { card=card.child(leaf); }
    if let Some(led) = d.led {
        card = card.child(
            el().absolute(0., 0.)
                .w_full()
                .h_full()
                .radius(CARD_RADIUS)
                .fill(ca(led, 0.045 * d.opacity)),
        );
    }
    card = card.child(
        el().absolute(1., 1.)
            .size((cw - 2.).max(1.), (ch * 0.35).clamp(10., 64.))
            .radius((CARD_RADIUS - 3.).max(1.))
            .gradient(ca(pearl, (0.035 + 0.075 * glass.light()) * d.opacity), rune::Color::TRANSPARENT),
    );
    let mut hint = Shape::new();
    for i in 0..3 {
        let off = 9. + i as f32 * 3.5;
        if cw > off + 10. && ch > off + 10. {
            hint = hint.stroke(
                vec![[cw - 4., ch - off], [cw - off, ch - 4.]],
                1.2,
                ca(0xffffff, 0.18 * d.opacity.max(0.55)),
            );
        }
    }
    card = card
        .child(
            el().absolute(0., 0.)
                .size(cw, ch)
                .shape(hint.view_box(cw, ch)),
        )
        .child(content.key("hud-telemetry").absolute(0.,0.).size(cw, (base_h - 2.*CARD_MARGIN).max(1.)));
    if reserve > 0. {
        if let Some(layer) = subtitle.and_then(|s| subtitle_layer(p, s, cw, base_h-2.*CARD_MARGIN, reserve, prefs)) {
            card = card.child(layer);
        }
    }
    let mut root = el()
        .key("dewpoint-hud-view")
        .w_full()
        .h_full()
        .child(
            el().absolute(3., 3.)
                .size(w - 6., h - 6.)
                .radius(24.)
                .fill(ca(0, 10. / 255. * d.opacity)),
        )
        .child(
            el().absolute(5., 5.)
                .size(w - 10., h - 10.)
                .radius(23.)
                .fill(ca(0, 18. / 255. * d.opacity)),
        )
        .child(card);
    for (i, grip) in resize_grips(w, h).into_iter().enumerate() {
        let [x, y, r, b] = grip.bounds;
        root = root.child(
            el().key(format!("hud-grip-{i}"))
                .absolute(x, y)
                .size(r - x, b - y)
                .window_resize(grip.edge),
        );
    }
    root
}
fn subtitle_layer(
    p:Palette, subtitle:&HudSubtitle, cw:f32, top:f32, reserved:f32,
    prefs: Option<&crate::experience::Experience>,
) -> Option<El> {
    let inset=8.;
    if cw-2.*inset<40. || reserved<HUD_SUBTITLE_MIN_RESERVE { return None; }
    if subtitle.kind!=HudSubtitleKind::Coach && prefs.is_some_and(|x| x.setting("a11y_captions") == 1) { return None; }
    let large = prefs.is_some_and(|x| x.setting("a11y_large") == 1 || x.setting("type_size") == 2);
    let compact = prefs.is_some_and(|x| x.setting("type_size") == 1 && x.setting("a11y_large") == 0);
    let title_px = if large { 11.0 } else if compact { 8.5 } else { 10.0 };
    let body_px = if large { 14.8 } else if compact { 11.4 } else { 12.5 };
    let body_lh = if large { 20.0 } else if compact { 15.5 } else { 17.0 };
    let (accent, title, reply, notice)=match (subtitle.kind, subtitle.partial) {
        (HudSubtitleKind::Heard, true) => (mix(p.primary, p.secondary, 0.50), "HEARD", false, false),
        (HudSubtitleKind::Heard, false) => (p.primary, "HEARD", false, false),
        (HudSubtitleKind::VoiceResult, _) => (p.secondary, "VOICE RESULT", true, false),
        (HudSubtitleKind::AiReply, _) => (p.iris, "AI RESPONSE", true, false),
        (HudSubtitleKind::AiTranscript, _) => (mix(p.primary, GOLD, 0.30),"TRANSCRIPT / NOT A COMMAND", false, true),
        (HudSubtitleKind::Coach, _) => (p.primary, "VOICE COACH", true, false),
    };
    let raw=if subtitle.partial { format!("{}...",subtitle.text) } else { subtitle.text.clone() };
    let ink=TEXT;
    let wash=if reply {0.10} else if notice {0.06} else {0.04};
    let base=mix(mix(0x080d18,accent,wash),accent,if reply {0.05} else if notice {0.03} else {0.0});
    let fill_alpha=if reply {0.95} else if notice {0.92} else if subtitle.partial {0.85} else {0.88};
    let title_color=mix(accent,0xffffff,if reply {0.26} else {0.12});
    let body_color=if subtitle.partial {mix(ink,accent,0.10)} else if reply {mix(ink,accent,0.04)} else {ink};
    let card_h=(reserved-3.).max(1.);
    let rail_h=(card_h-14.).max(4.);
    let rail_w=if reply {3.} else if notice {2.25} else {2.5};
    let border_alpha=if reply {0.40} else if notice {0.32} else {0.24};
    // The reserve is measured from the telemetry bottom. Keep the title at the
    // top edge (no redundant top padding) while using layered dark glass,
    // accent rail and a clear title/body hierarchy for captions and responses.
    Some(col().key("hud-subtitle")
        .absolute(inset,top).size(cw-2.*inset,card_h)
        .radius(12.).px(10.).pt(0.).pb(5.).gap(2.).no_window_drag()
        .fill(ca(base,fill_alpha))
        .border(1., ca(accent,border_alpha))
        .shadow(2., 7., ca(0x01030a, 0.20))
        .role("status").label(raw.clone())
        .child(el().key("hud-subtitle-rail").absolute(0.,7.).size(rail_w,rail_h)
            .radius(rail_w/2.).fill(ca(accent,if reply {0.95} else if notice {0.72} else {0.80})))
        .child(row().key("hud-subtitle-title-row").w_full().gap(5.).center_y()
            .child(el().key("hud-subtitle-dot").size(5.,5.).radius(2.5)
                .fill(ca(accent,if subtitle.partial {0.95} else {0.78})))
            .child(text(title).font(TextStyle::new(title_px,650.).tracking(0.45))
                .color(c(title_color)).key("hud-subtitle-title")))
        // If display bounds constrain growth, keep the newest words visible
        // and let the user scroll back through the preceding transcript.
        .child(col().key("hud-subtitle-viewport").w_full().grow(1.).min_h(0.)
            .scroll(rune::ScrollSpec::stick_bottom())
            .child(text(raw).reveal_graphemes(if prefs.is_some_and(|x|x.setting("a11y_motion")==1){0.}else{0.08}).font(TextStyle::new(body_px,500.).lh(body_lh).tracking(0.05))
                .color(c(body_color)).key("hud-subtitle-text")
                .w_full().wrap_anywhere().min_w(0.)))
        .mount_whole().transition(rune::Transition::asymmetric(
            rune::Transition::offset(0., 3.), rune::Transition::none(),
        )))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::THEMES;
    use dewpoint_core::snapshot::{CartaPreviewInfo, CartaStatusView, DeviceInfo};
    fn physical_fixture() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("hud-fixture-transport".into());
        s.device = Some(DeviceInfo {
            serial: "hud-fixture-serial".into(),
            family: dewpoint_core::fields::Family::Peak,
            chamber: dewpoint_core::fields::ChamberType::Xl,
            is_demo: false,
            ..Default::default()
        });
        s.live.temp_display_epoch = Some(11);
        s.live.updated_ms = 10_000;
        s.live.state = OpState::Idle;
        s.live.temp_f = 75.;
        s.live.heater_raw_f = Some(75.);
        s.live.heater_raw_status = HeaterRawStatus::Measured;
        s.live.battery_pct = 50.;
        s.active_slot = Some(0);
        s
    }
    #[test]
    fn secondary_heater_readout_keeps_missing_failed_unobserved_and_stale_distinct() {
        let mut s=physical_fixture();
        s.device.as_mut().unwrap().family=dewpoint_core::fields::Family::Proxy;
        let now=Instant::now();
        let readout=|s:&Snapshot| HudModel::from_snapshot(THEMES[0],s,&Default::default(),now).heater_readout;
        let d=HudModel::from_snapshot(THEMES[0],&s,&Default::default(),now);
        assert_eq!(d.heater_readout,Some(HeaterReadout::Measured(75.)));
        assert_eq!(d.heater_readout.unwrap().warning(),None);
        s.live.heater_raw_f=None;
        s.live.heater_raw_status=HeaterRawStatus::Unavailable;
        let d=HudModel::from_snapshot(THEMES[0],&s,&Default::default(),now);
        assert_eq!(d.heater_readout,Some(HeaterReadout::ProxyUnavailable));
        assert_eq!(d.state,OpState::Idle.label());
        assert!(!d.hot);
        assert!(!d.heater_readout.unwrap().detail().contains("0\u{00b0}F"));
        s.device.as_mut().unwrap().family=Family::Peak;
        assert_eq!(readout(&s),Some(HeaterReadout::Unavailable));
        s.device.as_mut().unwrap().family=Family::Proxy;
        s.live.heater_raw_f=Some(75.);
        assert_eq!(readout(&s),Some(HeaterReadout::Invalid));
        s.live.heater_raw_f=None;
        s.live.heater_raw_status=HeaterRawStatus::ReadFailed;
        assert_eq!(readout(&s),Some(HeaterReadout::ReadFailed));
        s.live.heater_raw_status=HeaterRawStatus::Unobserved;
        s.live.heater_raw_f=Some(0.0); // legacy serialized placeholder, no provenance
        assert_eq!(readout(&s),Some(HeaterReadout::Unobserved));
        s.live.heater_raw_status=HeaterRawStatus::Measured;
        s.live.heater_raw_f=Some(f64::NAN);
        assert_eq!(readout(&s),Some(HeaterReadout::Invalid));
        s.live.heater_raw_f=None;
        assert_eq!(readout(&s),Some(HeaterReadout::Invalid));
        s.live.heater_raw_f=Some(77.);
        s.live.stale=true;
        assert_eq!(readout(&s),Some(HeaterReadout::Stale));
        s.connection.status=ConnStatus::Disconnected;
        assert_eq!(readout(&s),None);
    }

    #[test]
    fn proxy_heater_unavailable_is_visible_without_replacing_the_idle_state_at_all_normal_sizes() {
        use crate::glass_surface_candidate::HudGlass;
        fn view(_: &(),cx:&mut rune::Cx<()>)->El {
            let mut s=physical_fixture();
            s.device.as_mut().unwrap().family=dewpoint_core::fields::Family::Proxy;
            s.live.heater_raw_status=HeaterRawStatus::Unavailable;
            s.live.heater_raw_f=None;
            s.live.target_f=480.;
            view_with_hud_glass(THEMES[0],&s,&Default::default(),cx.window_size(),
                Instant::now(),None,None,HudGlass::CLEAR,None,None)
        }
        for size in [(300.,72.),(470.,88.),(640.,190.)] {
            let mut rt=rune::Runtime::new((),view,size,rune::Env::new(true,1.));
            rt.frame(0.);
            let elements=rt.elements();
            let warning=elements.iter().find(|e|e.key.as_deref()==Some("hud-heater-readiness")).unwrap();
            assert_eq!(warning.label.as_deref(),Some("Proxy reported secondary heater temperature unavailable (device sentinel). Primary chamber temperature is monitored separately; control readiness is checked independently."));
            assert!(warning.visible[2]+1.>=warning.rect[2] && warning.visible[3]+1.>=warning.rect[3],
                "{size:?}: heater status clipped: {:?} / {:?}",warning.rect,warning.visible);
            assert!(elements.iter().any(|e|e.text.as_deref().is_some_and(|t|t=="Heater N/A")));
            assert!(elements.iter().any(|e|e.text.as_deref().is_some_and(|t|t.eq_ignore_ascii_case("Idle"))));
            assert!(!elements.iter().any(|e|e.text.as_deref().is_some_and(|t|t=="0" || t=="0\u{00b0}F")));
        }
    }

    #[test]
    fn live_hud_gate_is_shared_and_stop_survives_stale_or_pending() {
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut s = physical_fixture();
        let gate = HudControls::capture(mode, true, false, &s, 10_000, false).unwrap();
        assert!(gate.permits(&ControlAction::Start));
        assert!(gate.permits(&ControlAction::Stop));
        assert!(!gate.permits(&ControlAction::Boost));
        assert_eq!(gate.primary_intent(), ControlAction::Start);
        let pending = HudControls::capture(mode, true, false, &s, 10_000, true).unwrap();
        assert_eq!(pending.primary_intent(), ControlAction::Stop);
        assert!(pending.permits(&ControlAction::Stop));
        assert!(!pending.permits(&ControlAction::Start));
        s.live.stale = true;
        let stale = HudControls::capture(mode, true, false, &s, 14_001, false).unwrap();
        assert_eq!(stale.primary_intent(), ControlAction::Stop);
        assert!(stale.permits(&ControlAction::Stop));
        assert!(!stale.permits(&ControlAction::Boost));
    }
    #[test]
    fn early_state_transition_does_not_mix_old_session_fields_or_enable_nonstop_actions() {
        let p = THEMES[0];
        let mode = Some(SessionMode::CallerOwnedStore);
        let now = Instant::now();
        let mut s = physical_fixture();
        let mut d = HudModel::from_snapshot(p, &s, &Default::default(), now);
        // Fast warmup pair arrived but the full snapshot is still idle.
        d.apply_session_state(p, &s, OpState::Preheat);
        assert!(d.state_pending && d.hot);
        assert_eq!(d.state, OpState::Preheat.label());
        assert_eq!(d.status_label(), OpState::Preheat.label());
        assert!(d.target_f.is_none() && d.remaining_s.is_none() && d.progress.is_none() && d.score.is_none());
        let gate = HudControls::capture(mode, true, false, &s, 10_000, false).unwrap();
        assert!(gate.permits(&ControlAction::Start));
        let gate = gate.with_display_state(&d);
        assert!(gate.permits(&ControlAction::Stop));
        assert!(!gate.permits(&ControlAction::Start));
        assert!(!gate.permits(&ControlAction::Boost));
        assert_eq!(gate.primary_intent(), ControlAction::Stop);
        // Fast stop pair arrived but the full snapshot still describes old heating.
        s.live.state = OpState::Active;
        s.live.heating = true;
        s.session.active = true;
        s.session.started_at = Some("old-session".into());
        s.live.target_f = 480.;
        s.live.total_s = 60.;
        s.live.elapsed_s = 10.;
        s.live.remaining_s = 50.;
        let mut d = HudModel::from_snapshot(p, &s, &Default::default(), now);
        assert!(d.progress.is_some() && d.remaining_s.is_some());
        let gate = HudControls::capture(mode, true, false, &s, 10_000, false).unwrap();
        assert!(gate.permits(&ControlAction::Boost));
        d.apply_session_state(p, &s, OpState::Idle);
        assert!(d.state_pending);
        assert_eq!(d.status_label(), OpState::Idle.label());
        assert!(d.target_f.is_none() && d.remaining_s.is_none() && d.progress.is_none());
        let gate = gate.with_display_state(&d);
        assert!(gate.permits(&ControlAction::Stop));
        assert!(!gate.permits(&ControlAction::Boost));
    }
    #[test]
    fn hud_gate_denies_default_demo_carta_and_unsupported_tuning() {
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut s = physical_fixture();
        assert!(HudControls::capture(None, false, false, &s, 10_000, false).is_none());
        assert!(HudControls::capture(mode, false, false, &s, 10_000, false).is_none());
        assert!(HudControls::capture(mode, true, true, &s, 10_000, false).is_none());
        s.live.state = OpState::Active;
        s.live.heating = true;
        s.session.active = true;
        s.session.started_at = Some("hud-fixture-session".into());
        s.live.target_f = 480.;
        s.live.total_s = 50.;
        s.live.elapsed_s = 10.;
        let hot = HudControls::capture(mode, true, false, &s, 10_000, false).unwrap();
        assert_eq!(hot.primary_intent(), ControlAction::Stop);
        assert!(hot.permits(&ControlAction::Boost));
        assert!(!hot.permits(&ControlAction::AdjustTemp(
            crate::control_intents::Step::Plus
        )));
        s.device.as_mut().unwrap().is_demo = true;
        assert!(
            HudControls::capture(
                Some(SessionMode::SimulatorOnly),
                true,
                false,
                &s,
                10_000,
                false
            )
            .is_none()
        );
        s.carta = Some(CartaPreviewInfo {
            name: "CARTA fixture".into(),
            model_hint: None,
            connected: true,
            stale: false,
            sample: None,
        });
        assert!(HudControls::capture(mode, true, false, &s, 10_000, false).is_none());
    }
    #[test]
    fn disconnected_and_stale_never_fabricate_live_values() {
        let mut s = Snapshot::default();
        s.live.temp_f = 555.;
        s.live.heating = true;
        s.session.active = true;
        s.live_score = Some(LiveScore::default());
        let t = DisplayTemperatureState::default();
        let now = Instant::now();
        let p = THEMES[0];
        let d = HudModel::from_snapshot(p, &s, &t, now);
        assert_eq!(d.source, Source::Offline);
        assert_eq!(d.temp_f, None);
        assert!(!d.hot && d.score.is_none());
        s.connection.status = ConnStatus::Connected;
        s.device = Some(DeviceInfo::default());
        s.live.stale = true;
        let d = HudModel::from_snapshot(p, &s, &t, now);
        assert_eq!(d.state, "Telemetry stale");
        assert!(!d.hot);
        assert!(d.score.is_none());
        assert_eq!(d.temp_f, None);
    }
    #[test]
    fn connected_physical_hud_waits_for_full_observation_without_inventing_status() {
        let mut s=physical_fixture();
        s.live.updated_ms=0;
        s.live.state=OpState::Active;
        s.live.heating=true;
        s.live.target_f=500.;
        s.live.battery_pct=80.;
        s.live.remaining_s=50.;
        s.session.active=true;
        s.live_score=Some(LiveScore::default());
        let d=HudModel::from_snapshot(THEMES[0],&s,&Default::default(),Instant::now());
        assert_eq!(d.state,"Telemetry waiting");
        assert!(d.state_pending);
        assert_eq!(d.heater_readout,Some(HeaterReadout::Unobserved));
        assert!(d.temp_f.is_none() && d.target_f.is_none() && d.remaining_s.is_none()
            && d.battery_pct.is_none() && d.progress.is_none() && d.score.is_none());
    }
    #[test]
    fn unknown_heating_timer_shows_state_until_countdown_is_observed() {
        let mut s=physical_fixture();
        s.live.state=OpState::Preheat;
        s.live.heating=true;
        let d=HudModel::from_snapshot(THEMES[0],&s,&Default::default(),Instant::now());
        assert_eq!(d.status_label(),OpState::Preheat.label());
        assert!(d.remaining_s.is_none() && d.progress.is_none());
        s.live.state=OpState::Active;
        s.live.total_s=60.;
        s.live.elapsed_s=60.;
        let d=HudModel::from_snapshot(THEMES[0],&s,&Default::default(),Instant::now());
        assert_eq!(d.status_label(),"0:00");
        assert_eq!(d.progress,Some(1.));
    }
    #[test]
    fn simulator_label_and_actual_score_only_from_snapshot() {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.device = Some(DeviceInfo {
            is_demo: true,
            ..Default::default()
        });
        s.session.active = true;
        s.session.planned_s = 45.;
        s.session.elapsed_s = 15.;
        s.settings.live_scoring = true;
        s.live_score = Some(LiveScore {
            total: 82.5,
            grade: "A".into(),
            ..Default::default()
        });
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert_eq!(d.source, Source::Simulator);
        assert_eq!(d.source_label(), Some("SIM"));
        assert_eq!(d.temp_f, None);
        assert_eq!(d.progress, Some(1. / 3.));
        assert_eq!(d.score.unwrap().total, 82.5);
    }
    #[test]
    fn carta_read_only_does_not_adopt_puffco_state_or_reported_target() {
        let mut s = Snapshot::default();
        s.live.heating = true;
        s.live.target_f = 555.;
        s.session.active = true;
        s.carta = Some(CartaPreviewInfo {
            name: "Fixture CARTA".into(),
            model_hint: None,
            connected: true,
            stale: false,
            sample: Some(CartaStatusView {
                current_temp_f: Some(88.),
                reported_setting_f: Some(500.),
                battery_percent: Some(77),
                charging: Some(false),
                atomizer_present: true,
                remaining_s: 30,
                preset: None,
                selection: dewpoint_core::snapshot::CartaSelection::Manual,
                age_ms: 0,
            }),
        });
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert_eq!(d.temp_f, Some(88.));
        assert_eq!(d.battery_pct, Some(77.));
        assert_eq!(d.target_f, None);
        assert_eq!(d.remaining_s, None);
        assert!(!d.hot);
        assert_eq!(d.source_label(), Some("READ ONLY"));
        for (level, expected) in [(Some(0), Some(0.)), (Some(100), Some(100.)), (None, None), (Some(101), None), (Some(255), None)] {
            s.carta.as_mut().unwrap().sample.as_mut().unwrap().battery_percent = level;
            let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
            assert_eq!(d.battery_pct, expected);
            assert_eq!(d.temp_f, Some(88.));
            assert_eq!(d.battery_label().is_some(), expected.is_some());
        }
        s.carta.as_mut().unwrap().stale = true;
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert_eq!(d.temp_f, None);
        assert_eq!(d.battery_pct, None);
    }
    #[test]
    fn compact_carta_hud_distinguishes_link_status_without_offering_controls() {
        fn render(s:&Snapshot,cx:&mut rune::Cx<Snapshot>)->El {
            view_with_hud_glass(THEMES[0],s,&Default::default(),cx.window_size(),Instant::now(),None,None,
                crate::glass_surface_candidate::HudGlass::CLEAR,None,None)
        }
        for (connected,stale,has_sample,expected) in [(true,false,true,"Live status"),(true,false,false,"Waiting"),
            (true,true,true,"Stale"),(false,true,true,"Disconnected")] {
            let mut snap=crate::synthetic_fixture();
            let carta=snap.carta.as_mut().unwrap();carta.connected=connected;carta.stale=stale;
            if !has_sample {carta.sample=None;}
            if let Some(v)=carta.sample.as_mut(){v.charging=None;}
            for size in [(300.,72.),(390.,84.),(470.,88.)] {
                let mut rt=rune::Runtime::new(snap.clone(),render,size,rune::Env::new(true,1.));rt.frame(0.);
                let els=rt.elements();
                let status=els.iter().find(|e|e.key.as_deref()==Some("hud-carta-state")).unwrap();
                assert_eq!(status.text.as_deref(),Some(expected),"{size:?}");
                assert_eq!(status.role,"status");
                assert!(status.visible[2]+1.>=status.rect[2] && status.visible[3]+1.>=status.rect[3],"{size:?} {status:?}");
                assert!(els.iter().any(|e|e.text.as_deref()==Some("READ ONLY")));
                assert!(!els.iter().any(|e|e.key.as_deref().is_some_and(|k|matches!(k,"hud-live-start"|"hud-live-stop"|"hud-live-boost"))));
                let model=HudModel::from_snapshot(THEMES[0],&snap,&Default::default(),Instant::now());
                if connected&&!stale&&has_sample {
                    assert_eq!(model.battery_pct,Some(73.));assert!(!model.charging);
                    assert!(model.battery_label().unwrap().contains('?'));
                } else {assert!(model.battery_pct.is_none()&&model.temp_f.is_none());}
            }
        }
    }
    #[test]
    fn idle_hides_stop_and_boost_buttons() {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.device = Some(DeviceInfo::default());
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert!(!d.shows_stop_boost());
    }
    #[test]
    fn compact_active_hud_keeps_countdown_progress_and_stop_inside_hud() {
        fn view(timed: &bool,cx:&mut rune::Cx<bool>)->El {
            let mut s=physical_fixture();
            s.live.heating=true;
            s.live.state=OpState::Active;
            s.live.target_f=480.;
            if *timed {
                s.live.total_s=60.;
                s.live.elapsed_s=15.;
                s.live.remaining_s=45.;
            }
            let gate=HudControls::capture(Some(SessionMode::CallerOwnedStore),true,false,&s,10_000,false);
            view_with_hud_glass(THEMES[0],&s,&Default::default(),cx.window_size(),
                Instant::now(),gate.as_ref(),None,crate::glass_surface_candidate::HudGlass::CLEAR,None,None)
        }
        for size in [(390.,84.),(470.,88.),(540.,100.)] {
            for timed in [false,true] {
                let mut rt=rune::Runtime::new(timed,view,size,rune::Env::new(true,1.25));
                rt.frame(0.);
                let elements=rt.elements();
                let get=|key:&str| elements.iter().find(|e|!e.exiting && e.key.as_deref()==Some(key));
                let status=get("hud-compact-state").expect("state is visible");
                let action=get("hud-live-stop").expect("Stop is available for verified heating");
                assert_eq!(status.text.as_deref(),Some(if timed {"0:45"} else {OpState::Active.label()}));
                assert!(status.rect[2]>15. && status.rect[0]+status.rect[2]<=action.rect[0]+1.,"{size:?}: {:?} {:?}",status.rect,action.rect);
                assert!(action.rect[0]+action.rect[2]<=size.0-CARD_MARGIN+1.,"{size:?}: {:?}",action.rect);
                assert!(get("hud-live-start").is_none());
                // Stop stays the populated, explicitly labelled prominent action
                // even when session timing is unavailable.
                assert_eq!(action.label.as_deref(),Some("Stop"));
                assert!(action.fill.a > 0.95);
                assert_eq!(get("hud-compact-progress").is_some(),timed);
                if let Some(progress)=get("hud-compact-progress") {
                    assert!(progress.rect[2]>15. && progress.rect[3]>=2.,"{size:?}: {:?}",progress.rect);
                    assert!(progress.rect[0]+progress.rect[2]<=action.rect[0]+1.);
                }
            }
        }
    }
    #[test]
    fn refine_161_hud_middle_press_over_start_only_requests_close() {
        fn fixture(_: &crate::State, cx: &mut rune::Cx<crate::State>) -> El {
            let snapshot = physical_fixture();
            let gate = HudControls::capture(Some(SessionMode::CallerOwnedStore), true, false, &snapshot, 10_000, false);
            view_with_hud_glass(THEMES[0], &snapshot, &Default::default(), cx.window_size(),
                Instant::now(), gate.as_ref(), None, crate::glass_surface_candidate::HudGlass::CLEAR, None, None)
                .on_middle_press(crate::close_floating_hud)
        }
        let mut rt = rune::Runtime::new(crate::State::default(), fixture, (470.,88.), rune::Env::new(true,1.));
        rt.frame(0.);
        let (x,y) = rt.find("hud-live-start").unwrap();
        rt.button_down(x,y,rune::PointerButton::Middle);
        rt.button_up(x,y,rune::PointerButton::Middle);
        rt.frame(0.1);
        assert!(rt.take_user_close_request());
        assert_eq!(rt.state.bridge.pending_count(),0);
    }

    #[test]
    fn hud_glass_and_caption_use_real_separate_drawn_regions() {
        use crate::glass_surface_candidate::HudGlass;
        struct Fixture { glass:HudGlass, subtitle:Option<HudSubtitle> }
        fn fixture(f:&Fixture,cx:&mut rune::Cx<Fixture>) -> El {
            let snapshot=physical_fixture();
            let gate=HudControls::capture(Some(SessionMode::CallerOwnedStore),true,false,&snapshot,10_000,false);
            view_with_hud_glass(THEMES[0],&snapshot,&Default::default(),cx.window_size(),
                Instant::now(),gate.as_ref(),f.subtitle.as_ref(),f.glass,
                f.subtitle.as_ref().map(|sub|(88.,crate::hud_native::subtitle_space(470.,sub))),None)
        }
        let caption=HudSubtitle { kind:HudSubtitleKind::AiReply,text:"A detailed but bounded fixture response.".into(),partial:false };
        let reserve=crate::hud_native::subtitle_space(470.,&caption);
        let mut rt=rune::Runtime::new(Fixture { glass:HudGlass::CLEAR,subtitle:Some(caption) },
            fixture,(470.,88.+reserve),rune::Env::new(true,1.));
        rt.frame(0.);
        let elements=rt.elements();
        let get=|key:&str|elements.iter().find(|e|!e.exiting && e.key.as_deref()==Some(key)).expect(key);
        let tel=get("hud-telemetry");
        let sub=get("hud-subtitle");
        assert!(sub.rect[1]>=tel.rect[1]+tel.rect[3], "caption overlaps telemetry: {:?} {:?}",sub.rect,tel.rect);
        assert!(sub.rect[1]+sub.rect[3]<=88.+reserve, "caption clipped: {:?}",sub.rect);
        assert!(elements.iter().any(|e|e.key.as_deref()==Some("hud-live-start")));
        assert!(!elements.iter().any(|e|matches!(e.key.as_deref(),Some("hud-live-stop"|"hud-live-boost"))));
        let clear_alpha=get("hud-card").fill.a;
        assert!(clear_alpha<0.2);
        drop(elements);
        // Rune interpolates paint across frames; a zero-time second frame
        // still reports the earlier fill. Exercise the same immediate update
        // as the live appearance slider and advance the presentation clock.
        rt.update(|s,tx| { s.glass=HudGlass::MICA; tx.instant(); });
        rt.frame(0.25);
        rt.frame(0.5);
        let mica_alpha=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("hud-card")).unwrap().fill.a;
        assert!((clear_alpha-0.14).abs()<0.01 && (mica_alpha-0.64).abs()<0.01 &&
            mica_alpha>clear_alpha+0.25, "unexpected presented alpha: clear={clear_alpha}, mica={mica_alpha}");
    }

    #[test]
    fn adaptive_hud_yields_to_active_telemetry(){
        fn view(active:&bool,cx:&mut rune::Cx<bool>)->El{
            let mut s=physical_fixture();
            s.session.active=*active;
            s.live.target_f=500.;
            let mut x=crate::experience::Experience::default();
            x.prefs=serde_json::json!({"":{"adaptive":1}});
            let mut result = dewpoint_core::session::SessionRecord::new("fixture-result", "start", "end");
            result.device_serial = s.device.as_ref().unwrap().serial.clone();
            result.score = Some(dewpoint_core::scoring::ScoreBreakdown {
                total: 98.4, grade: "S+".into(), xp: 98, ..Default::default()
            });
            x.summary = Some(format!("{}  \u{00b7}  {:.1} points  \u{00b7}  +{} XP", result.grade(), result.total(), result.xp()));
            s.last_result = Some(result);
            configured(Some(&x),THEMES[0],&s,&Default::default(),cx.window_size(),Instant::now(),None,None,crate::glass_surface_candidate::HudGlass::CLEAR,None,None)
        }
        for active in [false,true]{
            let mut rt=rune::Runtime::new(active,view,(640.,240.),rune::Env::new(true,1.));
            rt.frame(0.);
            let elements=rt.elements();
            assert_eq!(elements.iter().any(|e|e.text.as_deref()==Some("SESSION COMPLETE")),!active);
            let observed_target=elements.iter().find(|e|e.key.as_deref()==Some("hud-target-value"));
            assert_eq!(observed_target.is_some(),active);
            if active {
                let value=observed_target.expect("active telemetry takes priority over completed-session summary");
                assert_eq!(value.text.as_deref(),Some("500\u{00b0}F"));
                assert!(value.visible[2]>0.&&value.visible[3]>0.,"active target must be visible");
                assert!(elements.iter().any(|e|e.text.as_deref()==Some("Target")));
            }
        }
    }
    #[test]
    fn adaptive_summary_rejects_stale_or_wrong_device_results() {
        let mut s = physical_fixture();
        let mut x = crate::experience::Experience::default();
        let mut result = dewpoint_core::session::SessionRecord::new("fixture-result", "start", "end");
        result.device_serial = s.device.as_ref().unwrap().serial.clone();
        x.summary = Some(format!("{}  \u{00b7}  {:.1} points  \u{00b7}  +{} XP", result.grade(), result.total(), result.xp()));
        s.last_result = Some(result);
        let show = |s: &Snapshot, x: &crate::experience::Experience| {
            let d = HudModel::from_snapshot(THEMES[0], s, &Default::default(), Instant::now());
            adaptive_summary(Some(x), s, &d, None).is_some()
        };
        assert!(show(&s, &x));
        let mut wrong = s.clone();
        wrong.device.as_mut().unwrap().serial = "new-device".into();
        assert!(!show(&wrong, &x));
        let mut wrong = s.clone();
        wrong.device.as_mut().unwrap().family = Family::Proxy;
        assert!(!show(&wrong, &x));
        for status in [ConnStatus::Disconnected, ConnStatus::Connecting, ConnStatus::Error] {
            let mut off = s.clone();
            off.connection.status = status;
            assert!(!show(&off, &x));
        }
        let mut stale = s.clone();
        stale.live.stale = true;
        assert!(!show(&stale, &x));
        stale.live.stale = false;
        stale.live.updated_ms = 0;
        assert!(!show(&stale, &x));
        let mut demo = s.clone();
        demo.device.as_mut().unwrap().is_demo = true;
        assert!(!show(&demo, &x));
        let mut carta = s.clone();
        carta.carta = Some(CartaPreviewInfo { name: "CARTA".into(), model_hint: None, connected: true, stale: false, sample: None });
        assert!(!show(&carta, &x));
        let mut missing = s.clone();
        missing.last_result = None;
        assert!(!show(&missing, &x));
        x.summary = Some("old cached result".into());
        assert!(!show(&s, &x));
    }
    #[test]
    fn idle_hud_resolves_active_profile_by_unique_slot_and_hides_ambiguous_target() {
        let mut s = physical_fixture();
        s.profiles[0].name = "Slot zero".into();
        s.profiles[0].temp_f = 481.;
        s.profiles[1].name = "Slot one".into();
        s.profiles[1].temp_f = 506.;
        s.profiles.swap(0, 1);
        s.live.target_f = 506.; // old positional or session target must not override actual idle slot
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert_eq!(d.profile, Some("Slot zero"));
        assert_eq!(d.target_f, Some(481.));
        s.profiles[0].slot = 0;
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert_eq!(d.profile, None);
        assert_eq!(d.target_f, None);
        s.active_slot = Some(4);
        s.profiles[0].slot = 4;
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert_eq!(d.profile, None);
        assert_eq!(d.target_f, None);
    }
    #[test]
    fn puffco_unknown_zero_battery_stays_unavailable_but_subpercent_is_visible() {
        let mut s = physical_fixture();
        s.live.battery_pct = 0.;
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert!(d.battery_pct.is_none());
        s.live.battery_pct = 0.25;
        let d = HudModel::from_snapshot(THEMES[0], &s, &Default::default(), Instant::now());
        assert_eq!(d.battery_pct, Some(0.25));
        assert!(d.battery_label().unwrap().contains("<1%"));
    }
    #[test]
    fn live_score_v2_breakdown_fits_full_hud_at_minimum_score_height() {
        use crate::glass_surface_candidate::HudGlass;
        const WIDTH: f32 = 480.;
        const HEIGHT: f32 = 200.;
        fn view(_: &(), cx: &mut rune::Cx<()>) -> El {
            let mut s = physical_fixture();
            s.session.active = true;
            s.settings.live_scoring = true;
            s.live_score = Some(LiveScore {
                total: 96.6,
                grade: "S+".into(),
                xp: 97,
                consistency: 45.,
                pull: 21.6,
                stability: 5.,
                extraction: 10.,
                completion: 10.,
                smoothness: 5.,
                scoring_version: 2,
                ..Default::default()
            });
            view_with_hud_glass(THEMES[0], &s, &Default::default(), cx.window_size(),
                Instant::now(), None, None, HudGlass::CLEAR, None, None)
        }
        let mut rt = rune::Runtime::new((), view, (WIDTH, HEIGHT), rune::Env::new(true, 1.));
        rt.frame(0.);
        let elements = rt.elements();
        let tele = elements.iter().find(|e| e.key.as_deref() == Some("hud-telemetry")).expect("telemetry");
        let bottom = tele.rect[1] + tele.rect[3];
        for tag in ["CN", "TD", "ST", "RG", "EL", "SM"] {
            let row = elements.iter().find(|e| e.text.as_deref() == Some(tag)).unwrap_or_else(|| panic!("missing score bar {tag}"));
            assert!(row.rect[0] >= tele.rect[0], "bar {tag} outside left: {:?} vs {:?}", row.rect, tele.rect);
            assert!(row.rect[0] + row.rect[2] <= tele.rect[0] + tele.rect[2] + 0.5, "bar {tag} outside right: {:?} vs {:?}", row.rect, tele.rect);
            assert!(row.rect[1] >= tele.rect[1] && row.rect[1] + row.rect[3] <= bottom + 0.5, "bar {tag} clipped: {:?} vs {:?}", row.rect, tele.rect);
        }
    }

    #[cfg(all(target_os="windows",feature="native-hud-material"))]
    #[test]
    fn optional_native_material_is_one_rounded_leaf_with_exact_fallback_alpha() {
        use crate::glass_surface_candidate::HudGlass;
        fn view(glass:&HudGlass,cx:&mut rune::Cx<HudGlass>)->El {
            let mut s=physical_fixture();
            s.settings.hud_opacity=0.35;
            view_with_hud_glass(THEMES[0],&s,&Default::default(),cx.window_size(),
                Instant::now(),None,None,*glass,None,None)
        }
        let requested=HudGlass {native_blur_requested:true,..HudGlass::CLEAR};
        let mut rt=rune::Runtime::new(requested,view,(470.,88.),rune::Env::new(true,1.));
        rt.set_transparent(true);
        rt.frame(0.);
        assert_eq!(rt.clear_color(),[0.;4]);
        let draws=rt.system_materials();
        assert_eq!(draws.len(),1);
        assert_eq!(draws[0].rect,[CARD_MARGIN,CARD_MARGIN,458.,76.]);
        assert_eq!(draws[0].radius,CARD_RADIUS);
        assert!((draws[0].opacity-0.35).abs()<0.001);
        assert!(rt.instances().iter().any(|i|i.rect==draws[0].rect && (i.fill[3]-0.14*0.35).abs()<0.001),
            "headless native unavailability must keep exact authored glass fallback");
        let telemetry=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("hud-telemetry")).unwrap();
        assert_eq!(telemetry.opacity,1.);
        rt.update(|s,tx| {s.native_blur_requested=false;tx.instant();});
        rt.frame(0.25);rt.frame(0.5);
        assert!(rt.system_materials().is_empty());
    }

    #[test]
    fn local_transcript_caption_draws_unverified_header_and_text() {
        struct Fixture;
        fn view(_: &Fixture,cx:&mut rune::Cx<Fixture>)->El {
            let sub=HudSubtitle {kind:HudSubtitleKind::AiTranscript,text:"Dewpoint, start session.".into(),partial:false};
            let reserve=crate::hud_native::subtitle_space(470.,&sub);
            view_with_hud_glass(THEMES[0],&Snapshot::default(),&Default::default(),cx.window_size(),
                Instant::now(),None,Some(&sub),crate::glass_surface_candidate::HudGlass::CLEAR,
                Some((88.,reserve)),None)
        }
        let sub=HudSubtitle {kind:HudSubtitleKind::AiTranscript,text:"Dewpoint, start session.".into(),partial:false};
        let reserve=crate::hud_native::subtitle_space(470.,&sub);
        let mut rt=rune::Runtime::new(Fixture,view,(470.,88.+reserve),rune::Env::new(true,1.));
        rt.frame(0.);
        let text=rt.elements().into_iter().filter_map(|e|e.text).collect::<Vec<_>>().join(" ");
        assert!(text.contains("TRANSCRIPT / NOT A COMMAND"),"{text}");
        assert!(text.contains("Dewpoint, start session."),"{text}");
        assert!(rt.find("hud-live-start").is_none());
    }

    #[test]
    fn voice_route_review_result_is_visibly_distinct_from_heard_transcription() {
        use crate::glass_surface_candidate::HudGlass;
        const MESSAGE:&str="Voice recognized: Start session. Not executed; use the control in Control Deck to confirm manually.";
        fn view(_: &(),cx:&mut rune::Cx<()>)->El {
            let sub=HudSubtitle {kind:HudSubtitleKind::VoiceResult,text:MESSAGE.into(),partial:false};
            let reserve=crate::hud_native::subtitle_space(470.,&sub);
            view_with_hud_glass(THEMES[0],&Snapshot::default(),&Default::default(),cx.window_size(),
                Instant::now(),None,Some(&sub),HudGlass::CLEAR,Some((88.,reserve)),None)
        }
        let sub=HudSubtitle {kind:HudSubtitleKind::VoiceResult,text:MESSAGE.into(),partial:false};
        let reserve=crate::hud_native::subtitle_space(470.,&sub);
        let mut rt=rune::Runtime::new((),view,(470.,88.+reserve),rune::Env::new(true,1.));
        rt.frame(0.);
        let elements=rt.elements();
        let title=elements.iter().find(|e|e.key.as_deref()==Some("hud-subtitle-title")).unwrap();
        let text=elements.iter().find(|e|e.key.as_deref()==Some("hud-subtitle-text")).unwrap();
        assert_eq!(title.text.as_deref(),Some("VOICE RESULT"));
        assert_eq!(text.text.as_deref(),Some(MESSAGE));
        assert!(text.visible[3]+1.>=text.text_size.unwrap()[1],"voice result clipped: {:?} {:?}",text.rect,text.visible);
        assert!(rt.find("hud-live-start").is_none());
    }

    #[test]
    fn hud_temperature_and_setpoint_draw_exact_unicode_at_all_tiers() {
        fn view(_: &(), cx: &mut rune::Cx<()>) -> El {
            let mut snapshot=physical_fixture();
            snapshot.live.target_f=480.;
            snapshot.live.heating=true;
            snapshot.live.state=OpState::Heating;
            view_with_hud_glass(THEMES[0],&snapshot,&Default::default(),cx.window_size(),
                Instant::now(),None,None,crate::glass_surface_candidate::HudGlass::CLEAR,None,None)
        }
        for size in [(260.,65.),(350.,76.),(470.,88.),(640.,190.)] {
            let mut rt=rune::Runtime::new((),view,size,rune::Env::new(true,1.));
            rt.frame(0.);
            let text=rt.elements().into_iter().filter_map(|e|e.text).collect::<Vec<_>>();
            assert!(text.iter().any(|t|t=="\u{00b0}F"),"{size:?}: {text:?}");
            let temperature=rt.elements().into_iter()
                .find(|e|e.key.as_deref()==Some("hud-temperature-readout")).expect("temperature readout");
            assert_eq!(temperature.label.as_deref(),Some("Temperature unavailable"));
            assert!(text.iter().any(|t|t=="\u{2014}"),"{size:?}: {text:?}");
            if size.0>=460. {
                assert!(text.iter().any(|t|t=="480\u{00b0}F"),"{size:?}: {text:?}");
            }
            if size.0>=620. {
                assert!(text.iter().any(|t|t=="\u{2212}10\u{00b0}F"),"{size:?}: {text:?}");
                assert!(text.iter().any(|t|t=="+10\u{00b0}F"),"{size:?}: {text:?}");
            }
            assert!(!text.iter().any(|t|t.contains('\u{00c2}') || t.contains('\u{fffd}')
                || t.contains("\u{00e2}\u{20ac}")),"mojibake in {text:?}");
        }
    }

    #[test]
    fn heard_caption_text_is_fully_visible_not_merely_inside_the_card() {
        use crate::glass_surface_candidate::HudGlass;
        struct Fixture { base_h:f32, reserve:f32, subtitle:HudSubtitle }
        fn view(f:&Fixture,cx:&mut rune::Cx<Fixture>)->El {
            let snapshot=physical_fixture();
            view_with_hud_glass(THEMES[0],&snapshot,&Default::default(),cx.window_size(),
                Instant::now(),None,Some(&f.subtitle),HudGlass::CLEAR,
                Some((f.base_h,f.reserve)),None)
        }
        for (width,base_h) in [(300.,72.),(470.,88.),(640.,190.)] {
            for (raw,partial) in [
                ("Heard a short phrase.".to_string(),false),
                ("A multi-line transcript with punctuation, longer words, and final text to keep visible.".to_string(),true),
                ("W".repeat(120),true),
                ("\u{6f22}".repeat(120),false),
            ] {
                for scale in [1.,1.25] {
                    let subtitle=HudSubtitle {kind:HudSubtitleKind::Heard,text:raw.clone(),partial};
                    let reserve=crate::hud_native::subtitle_space(width,&subtitle);
                    let mut rt=rune::Runtime::new(Fixture {base_h,reserve,subtitle},view,
                        (width,base_h+reserve),rune::Env::new(true,scale));
                    rt.frame(0.);
                    let elements=rt.elements();
                    let get=|key:&str| elements.iter().find(|e|!e.exiting && e.key.as_deref()==Some(key)).expect(key);
                    let telemetry=get("hud-telemetry");
                    let card=get("hud-subtitle");
                    let title=get("hud-subtitle-title");
                    let viewport=get("hud-subtitle-viewport");
                    let body=get("hud-subtitle-text");
                    let expected=if partial {format!("{raw}...")} else {raw.clone()};
                    assert_eq!(body.text.as_deref(),Some(expected.as_str()));
                    let info=format!("{width}x{base_h}+{reserve} scale {scale}, {} chars; title {:?}; viewport {:?}; body {:?} visible {:?}, text_size {:?}",
                        raw.chars().count(),title.rect,viewport.rect,body.rect,body.visible,body.text_size);
                    assert!(card.rect[1]>=telemetry.rect[1]+telemetry.rect[3]-1.,"{info}");
                    // Border contributes at most one point; the old six-point
                    // top padding unnecessarily consumed the text viewport.
                    assert!(title.rect[1]-card.rect[1]<=2.,"{info}");
                    let text_height=body.text_size.expect("laid-out caption text")[1];
                    assert!(viewport.rect[3]+1.>=text_height,"caption viewport too short: {info}");
                    assert!(body.visible[3]+1.>=text_height,"caption text clipped: {info}");
                    assert!(body.rect[1]+text_height<=card.rect[1]+card.rect[3]+1.,"caption overflows card: {info}");
                }
            }
        }
    }

    #[test]
    fn coach_caption_is_reply_styled_distinct_and_fits_all_widths() {
        use crate::glass_surface_candidate::HudGlass;
        struct Fixture { base_h:f32, reserve:f32, subtitle:HudSubtitle }
        fn view(f:&Fixture,cx:&mut rune::Cx<Fixture>)->El {
            let snapshot=physical_fixture();
            view_with_hud_glass(THEMES[0],&snapshot,&Default::default(),cx.window_size(),
                Instant::now(),None,Some(&f.subtitle),HudGlass::CLEAR,
                Some((f.base_h,f.reserve)),None)
        }
        for (width,base_h) in [(300.,72.),(470.,88.),(640.,190.)] {
            for scale in [1.,1.25] {
                let subtitle=HudSubtitle{kind:HudSubtitleKind::Coach,text:"Keep the inhale slow and steady.".into(),partial:false};
                let reserve=crate::hud_native::subtitle_space(width,&subtitle);
                let mut rt=rune::Runtime::new(Fixture{base_h,reserve,subtitle},view,
                    (width,base_h+reserve),rune::Env::new(true,scale));
                rt.frame(0.);
                let elements=rt.elements();
                let get=|key:&str| elements.iter().find(|e|!e.exiting && e.key.as_deref()==Some(key)).expect(key);
                let telemetry=get("hud-telemetry");
                let card=get("hud-subtitle");
                let title=get("hud-subtitle-title");
                let viewport=get("hud-subtitle-viewport");
                let body=get("hud-subtitle-text");
                assert_eq!(title.text.as_deref(),Some("VOICE COACH"));
                assert_eq!(body.text.as_deref(),Some("Keep the inhale slow and steady."));
                assert!(card.rect[1]>=telemetry.rect[1]+telemetry.rect[3]-1.);
                assert!(title.rect[1]-card.rect[1]<=2.);
                let text_height=body.text_size.expect("laid-out coach text")[1];
                assert!(viewport.rect[3]+1.>=text_height);
                assert!(body.visible[3]+1.>=text_height);
                assert!(body.rect[1]+text_height<=card.rect[1]+card.rect[3]+1.);
                assert!(card.rect[0]+card.rect[2]<=width+0.5);
            }
        }
        let render=|subtitle:HudSubtitle| {
            let reserve=crate::hud_native::subtitle_space(470.,&subtitle);
            let mut rt=rune::Runtime::new(
                Fixture{base_h:88.,reserve,subtitle},
                view,(470.,88.+reserve),rune::Env::new(true,1.));
            rt.frame(0.);
            let els=rt.elements();
            let card=els.iter().find(|e|e.key.as_deref()==Some("hud-subtitle")).unwrap();
            let title=els.iter().find(|e|e.key.as_deref()==Some("hud-subtitle-title")).unwrap();
            let rail=els.iter().find(|e|e.key.as_deref()==Some("hud-subtitle-rail")).unwrap();
            (card.fill, (rail.fill.r,rail.fill.g,rail.fill.b), title.text.clone().unwrap_or_default())
        };
        let heard=render(HudSubtitle{kind:HudSubtitleKind::Heard,text:"Heard line".into(),partial:false});
        let partial=render(HudSubtitle{kind:HudSubtitleKind::Heard,text:"Partial words".into(),partial:true});
        let result=render(HudSubtitle{kind:HudSubtitleKind::VoiceResult,text:"Result".into(),partial:false});
        let reply=render(HudSubtitle{kind:HudSubtitleKind::AiReply,text:"Reply".into(),partial:false});
        let transcript=render(HudSubtitle{kind:HudSubtitleKind::AiTranscript,text:"Transcript".into(),partial:false});
        let coach=render(HudSubtitle{kind:HudSubtitleKind::Coach,text:"Coach".into(),partial:false});
        assert_eq!(heard.2,"HEARD");
        assert_eq!(partial.2,"HEARD");
        assert_eq!(result.2,"VOICE RESULT");
        assert_eq!(reply.2,"AI RESPONSE");
        assert!(transcript.2.contains("TRANSCRIPT"));
        assert_eq!(coach.2,"VOICE COACH");
        assert!(coach.0.a>heard.0.a+0.05,"coach reply emphasis");
        assert!(reply.0.a>heard.0.a+0.05,"AI reply emphasis");
        assert_ne!(result.1,reply.1,"voice result and AI reply accents differ");
        assert_ne!(partial.1,heard.1,"partial heard styling differs");
    }

}
