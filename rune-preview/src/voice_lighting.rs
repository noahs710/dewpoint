//! Snapshot-bound, absolute voice lighting intents. Never uses the editor's
//! mutable drafts and never dispatches an operation by itself.
use crate::{control_intents::MAX_TELEMETRY_AGE_MS, lantern_view_model::LanternViewModel,
    live_device_control_candidate as gate};
use dewpoint_core::{codec::Rgb, engine::{Op, PhysicalDeviceScope}, fields::OpState,
    lantern::{LanternKind, LedParams}, snapshot::{LedCaps, PaletteInfo, Snapshot}};
use dewpoint_voice::VoiceCommand;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VoiceLightingBasis {
    device: PhysicalDeviceScope,
    key: gate::ControlKey,
    observed_ms: u64,
    selected_kind: Option<LanternKind>,
    selected_color: Rgb,
    output_kind: Option<LanternKind>,
    output_color: Rgb,
    params: LedParams,
    palettes: Vec<PaletteInfo>,
    caps: LedCaps,
    app_output: bool,
    device_output: bool,
    active_show: Option<String>,
    shows: Vec<(String, String)>,
    auto_session: bool,
    brightness: u8,
    stealth: bool,
    firmware_api: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LightingDenied {
    WrongOwner, Stale, Changed, Busy, Unavailable, UnverifiedCapabilities,
    InvalidSelection, InvalidBrightness, AlreadySelected, AlreadyOn, AlreadyOff,
    ActiveEffectNeedsReview, Unsupported, NoActiveShow, UnknownShow, UnknownPalette,
}
impl LightingDenied {
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::WrongOwner => "Voice lighting requires an explicit live device owner.",
            Self::Stale => "Waiting for fresh lighting/device readings.",
            Self::Changed => "Device or lighting changed since the voice request. Repeat it.",
            Self::Busy => "Wait for the device to be idle and any pending action to finish.",
            Self::Unavailable => "Lighting output is unavailable; review Mood Lights.",
            Self::UnverifiedCapabilities => "Lighting capability or brightness is unverified.",
            Self::InvalidSelection => "Choose an exact named effect from Mood Lights.",
            Self::InvalidBrightness => "Brightness is outside the device's supported raw range.",
            Self::NoActiveShow => "No LED show is currently running.",
            Self::UnknownShow => "Choose an exact show name from Mood Lights.",
            Self::UnknownPalette => "Choose an exact palette name from Mood Lights.",
            Self::AlreadySelected => "Effect is already selected.",
            Self::AlreadyOn => "Mood Lights are already on.",
            Self::AlreadyOff => "Mood Lights are already off.",
            Self::ActiveEffectNeedsReview => "An effect or show is already active. Select its replacement in Mood Lights.",
            Self::Unsupported => "This voice lighting command requires manual review.",
        }.into()
    }
}

fn fresh(s: &Snapshot, now_ms: u64) -> bool {
    !s.live.stale && s.live.updated_ms != 0 && now_ms.checked_sub(s.live.updated_ms)
        .is_some_and(|age| age <= MAX_TELEMETRY_AGE_MS)
}
fn is_idle(s: &Snapshot) -> bool {
    // Explicit voice automation is narrower than the ordinary light controls:
    // do not alter the output during physical temperature selection or sleep.
    s.live.state == OpState::Idle && !s.live.heating && !s.session.active
        && !s.session.curve_run && s.curve_run.is_none() && !s.scan.scanning
}

impl VoiceLightingBasis {
    /// Capture when the recognition event is accepted against the host's
    /// snapshot, not subsequently from whichever device happens to be visible.
    /// The caller must still validate event generation, age and live ownership.
    pub(crate) fn capture(s: &Snapshot, now_ms: u64) -> Option<Self> {
        if !fresh(s, now_ms) || !is_idle(s) { return None; }
        let d = s.device.as_ref()?;
        if d.brightness != s.led.brightness || d.stealth != s.led.stealth { return None; }
        let device = PhysicalDeviceScope::from_snapshot(s)?;
        let key = gate::capture(gate::Context {owner:gate::Owner::ExplicitLive,closed:false,pending:0,snapshot:s}).ok()?;
        Some(Self { device, key, observed_ms:s.live.updated_ms,
            selected_kind:s.led.kind, selected_color:s.led.color,
            output_kind:s.lantern.kind, output_color:s.lantern.color,
            params:s.led.params.clone(), palettes:s.led.palettes.clone(), caps:s.led.capabilities.clone(),
            app_output:s.lantern.active, device_output:s.live.lantern_on,
            active_show:s.led.active_show.clone(),
            shows:s.led.shows.iter().map(|show| (show.id.clone(), show.name.to_lowercase())).collect(),
            auto_session:s.led.auto_session_led,
            brightness:d.brightness, stealth:d.stealth,
            firmware_api:d.fw_api })
    }

    fn resolve_show(&self, requested: Option<&str>) -> Option<String> {
        match requested {
            None => self.active_show.clone().or_else(|| self.shows.first().map(|(id, _)| id.clone())),
            Some(name) => {
                let key = name.trim().to_lowercase();
                let spaced = key.replace('-', " ");
                let mut found = self.shows.iter().filter(|(id, label)| {
                    id.eq_ignore_ascii_case(&key) || id.eq_ignore_ascii_case(&spaced) || *label == key || *label == spaced
                });
                let first = found.next()?.0.clone();
                found.next().is_none().then_some(first)
            }
        }
    }

    fn resolve_palette(&self, requested: &str) -> Option<String> {
        let raw = requested.trim().to_lowercase();
        let key = match raw.as_str() {
            "fire" => "ember",
            "deep sea" | "deep-sea" | "deepsea" => "ocean",
            "monochrome" | "grey" | "gray" => "mono",
            _ => raw.as_str(),
        };
        let mut found = self.palettes.iter().filter(|p| {
            p.id.eq_ignore_ascii_case(key) || p.name.eq_ignore_ascii_case(key)
                || p.id.eq_ignore_ascii_case(&raw) || p.name.eq_ignore_ascii_case(&raw)
        });
        let first = found.next()?.id.clone();
        found.next().is_none().then_some(first)
    }

    /// Produce only one existing scoped absolute operation. No relative
    /// arithmetic, editor draft, fallback effect, percent inference or retry.
    /// The serialized core checks the same physical identity and idle state
    /// again. Device-scope admission is not a compare-and-swap of lighting
    /// fields: this plan intentionally avoids active-effect replacement and
    /// any read/modify/write delta; absolute On/Off retain their stated intent.
    pub(crate) fn plan(&self, command:&VoiceCommand, ctx:gate::Context<'_>, now_ms:u64)
        -> Result<(PhysicalDeviceScope,Op),LightingDenied>
    {
        use LightingDenied as D;
        if ctx.owner != gate::Owner::ExplicitLive || ctx.closed { return Err(D::WrongOwner); }
        if ctx.pending != 0 || !is_idle(ctx.snapshot) { return Err(D::Busy); }
        let s=ctx.snapshot;
        if !fresh(s,now_ms) || s.live.updated_ms < self.observed_ms { return Err(D::Stale); }
        if !self.device.matches_snapshot(s) { return Err(D::Changed); }
        // Compare all decision-relevant lighting state, but ignore the new
        // telemetry timestamp and evolving animation frame/progress.
        let mut current=Self::capture(s,now_ms).ok_or(D::Changed)?;
        current.observed_ms=self.observed_ms;
        if &current!=self { return Err(D::Changed); }
        let cap=LanternViewModel::actual_capabilities(s).ok_or(D::UnverifiedCapabilities)?;
        if cap.brightness_channels==0 { return Err(D::UnverifiedCapabilities); }
        let output_now=self.app_output || self.device_output || self.active_show.is_some();
        let mut model=LanternViewModel::new(s);
        let op=match command {
            VoiceCommand::LanternOn=>{
                if output_now { return Err(D::AlreadyOn); }
                if self.selected_kind.is_none() || self.selected_kind!=self.output_kind
                    || self.selected_color!=self.output_color || self.params!=self.params.normalized() {
                    return Err(D::Unavailable);
                }
                model.request_start(s).map_err(|_|D::Unavailable)?
            },
            VoiceCommand::LanternOff=>{
                if !output_now { return Err(D::AlreadyOff); }
                LanternViewModel::request_stop(s).map_err(|_|D::Unavailable)?
            },
            VoiceCommand::LanternSelect(id)=>{
                let kind=LanternKind::from_id(id).ok_or(D::InvalidSelection)?;
                if output_now { return Err(D::ActiveEffectNeedsReview); }
                if self.selected_kind==Some(kind) { return Err(D::AlreadySelected); }
                // Never use request_select's active-output start branch for an
                // implicit voice preference change. Only the inactive variant
                // is safe if a queued effect starts before actor admission.
                model.set_effect(id).map_err(|_|D::InvalidSelection)?;
                let selected=model.request_select(s).map_err(|_|D::Unavailable)?;
                if !matches!(&selected,Op::LanternSelect{kind:k,..} if *k==kind) {
                    return Err(D::ActiveEffectNeedsReview);
                }
                selected
            },
            VoiceCommand::SetBrightness(value)=>{
                let min=cap.min_brightness.max(38);
                if self.brightness<min {return Err(D::UnverifiedCapabilities);}
                if *value<min {return Err(D::InvalidBrightness);}
                if *value==self.brightness {return Err(D::AlreadySelected);}
                model.set_brightness(s,*value).map_err(|_|D::UnverifiedCapabilities)?;
                let planned=model.request_brightness(s).map_err(|_|D::UnverifiedCapabilities)?;
                if !matches!(&planned,Op::SetBrightness{value:v} if v==value) {return Err(D::InvalidBrightness);}
                planned
            },
            VoiceCommand::AutoSessionGlow(on)=>{
                if *on==self.auto_session {return Err(D::AlreadySelected);}
                LanternViewModel::request_auto_session_led(*on)
            },
            VoiceCommand::RunLedShow(name)=>{
                if output_now {return Err(D::ActiveEffectNeedsReview);}
                let id=self.resolve_show(name.as_deref()).ok_or(D::UnknownShow)?;
                LanternViewModel::request_run_show(s,&id).map_err(|_|D::UnknownShow)?
            },
            VoiceCommand::StopLedShow=>{
                LanternViewModel::request_stop_show(s).map_err(|_|D::NoActiveShow)?
            },
            VoiceCommand::SetPalette(name)=>{
                if output_now {return Err(D::ActiveEffectNeedsReview);}
                let id=self.resolve_palette(name).ok_or(D::UnknownPalette)?;
                if self.params.palette.as_deref()==Some(id.as_str()) {return Err(D::AlreadySelected);}
                let mut params=self.params.clone();
                params.palette=Some(id.clone());
                model.set_params(s,params).map_err(|_|D::UnknownPalette)?;
                let planned=model.request_params(s).map_err(|_|D::Unavailable)?;
                if !matches!(&planned,Op::SetLedParams{params:p} if p.palette.as_deref()==Some(id.as_str())) {return Err(D::UnknownPalette);}
                planned
            },
            _=>return Err(D::Unsupported),
        };
        gate::authorize(&self.key,ctx,&op).map_err(|_|D::Changed)?;
        Ok((self.device.clone(),op))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{fields::Family, snapshot::{ConnStatus,DeviceInfo}};
    const NOW:u64=5000;
    fn fixture()->Snapshot {
        let mut s=Snapshot::default();
        s.connection.status=ConnStatus::Connected;
        s.connection.device_id=Some("fixture-transport".into());
        s.device=Some(DeviceInfo{serial:"fixture-serial".into(),family:Family::Peak,brightness:120,..Default::default()});
        s.live.state=OpState::Idle;s.live.stale=false;s.live.updated_ms=NOW;s.live.temp_display_epoch=Some(1);
        s.led.brightness=120;s.led.kind=Some(LanternKind::Static);s.lantern.kind=s.led.kind;
        s.led.color=Rgb::steady(12,34,56);s.lantern.color=s.led.color;s
    }
    fn ctx(s:&Snapshot)->gate::Context<'_>{gate::Context{owner:gate::Owner::ExplicitLive,closed:false,pending:0,snapshot:s}}
    fn plan(s:&Snapshot,c:VoiceCommand)->Result<(PhysicalDeviceScope,Op),LightingDenied>{
        VoiceLightingBasis::capture(s,NOW).unwrap().plan(&c,ctx(s),NOW)
    }
    #[test]
    fn observed_absolute_operations_no_draft_or_clamp(){
        let mut s=fixture();
        assert!(matches!(plan(&s,VoiceCommand::LanternOn),Ok((_,Op::LanternStartWith{kind:LanternKind::Static,color,..})) if color==s.led.color));
        assert!(matches!(plan(&s,VoiceCommand::LanternSelect("rainbow".into())),Ok((_,Op::LanternSelect{kind:LanternKind::Rainbow,..}))));
        assert!(matches!(plan(&s,VoiceCommand::SetBrightness(128)),Ok((_,Op::SetBrightness{value:128}))));
        assert!(matches!(plan(&s,VoiceCommand::SetBrightness(38)),Ok((_,Op::SetBrightness{value:38}))));
        assert!(matches!(plan(&s,VoiceCommand::SetBrightness(37)),Err(LightingDenied::InvalidBrightness)));
        assert!(matches!(plan(&s,VoiceCommand::SetBrightness(120)),Err(LightingDenied::AlreadySelected)));
        assert!(matches!(plan(&s,VoiceCommand::LanternOff),Err(LightingDenied::AlreadyOff)));
        assert!(matches!(plan(&s,VoiceCommand::LanternSelect("RaiNbow".into())),Err(LightingDenied::InvalidSelection)));
        assert!(matches!(plan(&s,VoiceCommand::LanternSelect("static".into())),Err(LightingDenied::AlreadySelected)));
        assert!(matches!(plan(&s,VoiceCommand::BrightnessUp),Err(LightingDenied::Unsupported)));
        s.lantern.active=true;s.live.lantern_on=true;
        assert!(matches!(plan(&s,VoiceCommand::LanternOff),Ok((_,Op::LanternStop))));
        assert!(matches!(plan(&s,VoiceCommand::LanternOn),Err(LightingDenied::AlreadyOn)));
        assert!(matches!(plan(&s,VoiceCommand::LanternSelect("disco".into())),Err(LightingDenied::ActiveEffectNeedsReview)));
    }
    #[test]
    fn absolute_show_palette_and_auto_session_lighting_plan(){
        let mut s=fixture();
        assert!(matches!(plan(&s,VoiceCommand::AutoSessionGlow(true)),Ok((_,Op::SetAutoSessionLed{on:true}))));
        assert!(matches!(plan(&s,VoiceCommand::AutoSessionGlow(false)),Err(LightingDenied::AlreadySelected)));
        s.led.auto_session_led=true;
        assert!(matches!(plan(&s,VoiceCommand::AutoSessionGlow(true)),Err(LightingDenied::AlreadySelected)));
        assert!(matches!(plan(&s,VoiceCommand::AutoSessionGlow(false)),Ok((_,Op::SetAutoSessionLed{on:false}))));
        s=fixture();
        assert!(matches!(plan(&s,VoiceCommand::RunLedShow(Some("chill vibe".into()))),Ok((_,Op::RunLedShow{id})) if id=="chill-vibe"));
        assert!(matches!(plan(&s,VoiceCommand::RunLedShow(None)),Ok((_,Op::RunLedShow{id})) if id=="chill-vibe"));
        assert!(matches!(plan(&s,VoiceCommand::RunLedShow(Some("party-mode".into()))),Ok((_,Op::RunLedShow{id})) if id=="party-mode"));
        assert!(matches!(plan(&s,VoiceCommand::RunLedShow(Some("missing show".into()))),Err(LightingDenied::UnknownShow)));
        assert!(matches!(plan(&s,VoiceCommand::StopLedShow),Err(LightingDenied::NoActiveShow)));
        assert!(matches!(plan(&s,VoiceCommand::SetPalette("ocean".into())),Ok((_,Op::SetLedParams{params})) if params.palette.as_deref()==Some("ocean")));
        assert!(matches!(plan(&s,VoiceCommand::SetPalette("fire".into())),Ok((_,Op::SetLedParams{params})) if params.palette.as_deref()==Some("ember")));
        assert!(matches!(plan(&s,VoiceCommand::SetPalette("banana".into())),Err(LightingDenied::UnknownPalette)));
        let mut active=fixture(); active.lantern.active=true; active.live.lantern_on=true;
        assert!(matches!(plan(&active,VoiceCommand::RunLedShow(Some("party mode".into()))),Err(LightingDenied::ActiveEffectNeedsReview)));
        assert!(matches!(plan(&active,VoiceCommand::SetPalette("ocean".into())),Err(LightingDenied::ActiveEffectNeedsReview)));
        let mut show=fixture(); show.lantern.active=true; show.led.active_show=Some("chill-vibe".into());
        assert!(matches!(plan(&show,VoiceCommand::StopLedShow),Ok((_,Op::StopLedShow))));
    }
    #[test]
    fn exact_identity_and_current_idle_baseline_required(){
        let s=fixture();let b=VoiceLightingBasis::capture(&s,NOW).unwrap();
        let mut next=s.clone();next.live.updated_ms+=1;
        assert!(b.plan(&VoiceCommand::LanternOn,ctx(&next),NOW+1).is_ok());
        next.live.temp_display_epoch=Some(2);
        assert!(matches!(b.plan(&VoiceCommand::LanternOn,ctx(&next),NOW+1),Err(LightingDenied::Changed)));
        next=s.clone();next.led.params.speed=2.;
        assert!(matches!(b.plan(&VoiceCommand::LanternOn,ctx(&next),NOW),Err(LightingDenied::Changed)));
        next=s.clone();next.live.state=OpState::Active;next.live.heating=true;
        assert!(matches!(b.plan(&VoiceCommand::LanternOn,ctx(&next),NOW),Err(LightingDenied::Busy)));
        assert!(matches!(b.plan(&VoiceCommand::LanternOn,ctx(&s),NOW+MAX_TELEMETRY_AGE_MS+1),Err(LightingDenied::Stale)));
        assert!(matches!(b.plan(&VoiceCommand::LanternOn,gate::Context{pending:1,..ctx(&s)},NOW),Err(LightingDenied::Busy)));
        assert!(matches!(b.plan(&VoiceCommand::LanternOn,gate::Context{owner:gate::Owner::Preview,..ctx(&s)},NOW),Err(LightingDenied::WrongOwner)));
    }
    #[test]
    fn unsupported_capabilities_unverified_device_and_stealth_fail_closed(){
        assert!(VoiceLightingBasis::capture(&Snapshot::default(),NOW).is_none());
        let mut s=fixture();s.device.as_mut().unwrap().is_demo=true;
        assert!(VoiceLightingBasis::capture(&s,NOW).is_none());
        s=fixture();s.led.capabilities.brightness_channels=0;
        assert!(matches!(plan(&s,VoiceCommand::SetBrightness(130)),Err(LightingDenied::UnverifiedCapabilities)));
        s=fixture();s.device.as_mut().unwrap().brightness=0;s.led.brightness=0;
        assert!(matches!(plan(&s,VoiceCommand::SetBrightness(130)),Err(LightingDenied::UnverifiedCapabilities)));
        s=fixture();s.device.as_mut().unwrap().stealth=true;s.led.stealth=true;
        assert!(matches!(plan(&s,VoiceCommand::LanternOn),Err(LightingDenied::Unavailable)));
        s=fixture();s.led.kind=None;s.lantern.kind=None;
        assert!(matches!(plan(&s,VoiceCommand::LanternOn),Err(LightingDenied::Unavailable)));
    }
}
