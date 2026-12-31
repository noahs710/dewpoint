//! Presentation-only feedback. Pending, accepted and verified are separate states.
//! No operation is issued from this module, and dismissing feedback never changes an operation.
use crate::{
    action_receipts::Finished,
    core_bridge::{ActionEvidence, ActionId, ActionOutcome, ActionResult, PendingDevice, SessionObservation},
    curve_view_model, profile_view_model,
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pending,
    Confirmed,
    Accepted,
    Preview,
    Denied,
    Notice,
}

impl Kind {
    fn duration(self) -> Option<f64> {
        match self {
            Self::Pending => None,
            Self::Denied | Self::Notice => Some(7.0),
            _ => Some(4.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: Kind,
    pub message: String,
    pub receipt: Option<ActionId>,
}

pub fn candidate(
    pending: usize,
    service_pending: bool,
    receipt: Option<&ActionResult>,
    tracked: Option<&Finished>,
    note: Option<&str>,
) -> Option<Notice> {
    candidate_for_device(pending, service_pending, receipt, tracked, note, None)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DeviceReceipt {
    pub command: PendingDevice,
    pub verified_selection: bool,
}

/// SelectSlot is special: core accepts it only after an actual active-slot
/// readback matches. Still require the exact command, same pre-call physical
/// connection, and both post-ack/current readback before labeling it selected.
pub(crate) fn selected_slot_epoch(evidence: &ActionEvidence, current: &dewpoint_core::snapshot::Snapshot) -> Option<u64> {
    use dewpoint_core::engine::PhysicalDeviceScope;
    let (PendingDevice::SelectSlot(slot), Some(epoch)) = evidence.device_action? else { return None };
    let post = evidence.snapshot_after_ack.as_deref()?;
    if evidence.result.outcome != Ok(ActionOutcome::EngineAccepted)
        || post.live.temp_display_epoch != Some(epoch) || post.live.stale
        || post.active_slot != Some(slot) || !slot_observed_now(current, epoch, slot)
        || !PhysicalDeviceScope::from_snapshot(post)?.matches_snapshot(current) {
        return None;
    }
    Some(epoch)
}

fn slot_observed_now(snap: &dewpoint_core::snapshot::Snapshot, epoch: u64, slot: u8) -> bool {
    snap.connection.status == dewpoint_core::snapshot::ConnStatus::Connected
        && snap.carta.is_none() && !snap.live.stale && snap.live.temp_display_epoch == Some(epoch)
        && snap.active_slot == Some(slot)
}

fn accepted_copy(action: Option<PendingDevice>) -> String {
    let subject = match action {
        Some(PendingDevice::SelectSlot(slot)) => return format!("Select slot {} · unverified", u16::from(slot) + 1),
        Some(PendingDevice::SaveSlot(slot)) => return format!("Save slot {} · unverified", u16::from(slot) + 1),
        Some(PendingDevice::Start) => "Start request",
        Some(PendingDevice::StartTimed) => "Timed start request",
        Some(PendingDevice::Stop) => "Stop request",
        Some(PendingDevice::Boost) => "Boost request",
        Some(PendingDevice::Temp(true)) => "Temp increase",
        Some(PendingDevice::Temp(false)) => "Temp decrease",
        Some(PendingDevice::Time(true)) => "Time increase",
        Some(PendingDevice::Time(false)) => "Time decrease",
        Some(PendingDevice::ApplyTarget) => "Target request",
        Some(PendingDevice::MoodStart) => "Mood on request",
        Some(PendingDevice::MoodStop) => "Mood off request",
        Some(PendingDevice::MoodColor) => "Mood color",
        Some(PendingDevice::MoodParams) => "Mood tuning",
        Some(PendingDevice::Brightness) => "Brightness request",
        Some(PendingDevice::Stealth) => "Stealth request",
        Some(PendingDevice::ShowStart) => "Start light show",
        Some(PendingDevice::ShowStop) => "Stop light show",
        None => "Acknowledged",
    };
    // Acknowledgment is not proof that a device applied a request. Keep the
    // uncertainty explicit in the same line, including descriptive requests.
    format!("{subject} · unverified")
}

pub(crate) fn candidate_for_device(
    pending: usize,
    service_pending: bool,
    receipt: Option<&ActionResult>,
    tracked: Option<&Finished>,
    note: Option<&str>,
    device: Option<DeviceReceipt>,
) -> Option<Notice> {
    if pending != 0 || service_pending {
        return Some(Notice {
            kind: Kind::Pending,
            message: if service_pending {
                "Working on a service request...".into()
            } else if pending > 1 {
                format!("Finishing {pending} actions...")
            } else {
                "Waiting for your device...".into()
            },
            receipt: None,
        });
    }
    if let Some(receipt) = receipt {
        let (mut kind, message) = match (&receipt.outcome, tracked) {
            (Err(err), _) => (Kind::Denied, err.clone()),
            (Ok(ActionOutcome::PreviewRecorded), _) => {
                (Kind::Preview, "No changes were made.".into())
            }
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Curve(curve_view_model::Receipt::Saved(_))),
            ) => (Kind::Confirmed, "Curve saved.".into()),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Curve(curve_view_model::Receipt::Deleted(_))),
            ) => (Kind::Confirmed, "Curve deleted.".into()),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Profile(profile_view_model::Receipt::Confirmed)),
            ) => (Kind::Confirmed, "Profile saved.".into()),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Profile(profile_view_model::Receipt::ConfirmedNewerDraftRetained)),
            ) => (
                Kind::Confirmed,
                "Profile saved. Your newer draft was kept.".into(),
            ),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(
                    Finished::Curve(curve_view_model::Receipt::Failure(err))
                    | Finished::Profile(profile_view_model::Receipt::Failure(err)),
                ),
            ) => (Kind::Denied, err.clone()),
            (Ok(ActionOutcome::EngineAccepted), _) => match device {
                Some(DeviceReceipt { command: PendingDevice::SelectSlot(slot), verified_selection: true }) =>
                    (Kind::Confirmed, format!("Slot {} selected", u16::from(slot) + 1)),
                _ => (Kind::Accepted, accepted_copy(device.map(|d| d.command))),
            },
        };
        let message = match note.filter(|n| !n.is_empty() && *n != message) {
            Some(note) => {
                // Older UI note sources do not carry an action ID. Don't label a new
                // uncorrelated note as a confirmed success merely because an old receipt exists.
                kind = Kind::Notice;
                note.to_owned()
            }
            None => message,
        };
        return Some(Notice {
            kind,
            message,
            receipt: Some(receipt.id),
        });
    }
    note.filter(|s| !s.is_empty()).map(|message| Notice {
        kind: Kind::Notice,
        message: message.into(),
        receipt: None,
    })
}

#[derive(Debug, Default)]
pub struct Feedback {
    observed: Option<Notice>,
    visible: bool,
    expires: Option<f64>,
    generation: u64,
    reading: bool,
    session: Option<SessionReceipt>,
}

#[derive(Debug)]
struct SessionReceipt {
    id: ActionId,
    starting: bool,
    epoch: Option<u64>,
    sequence: u64,
    phase: SessionPhase,
    pending_dismissed: bool,
    terminal_projected: bool,
    // If the single toast slot is lent to this session, retain its exact
    // underlying candidate until it changes (or the toast expires).
    projected_over: Option<Option<Notice>>,
}

#[derive(Debug, PartialEq)]
enum SessionPhase {
    Checking(Option<f64>),
    Observed,
    Uncertain,
}

impl SessionReceipt {
    /// Advance even if another toast owns the visible slot. This state is
    /// display-only; it does not change core admission or issue any action.
    fn advance(&mut self, connected: bool, fresh: Option<dewpoint_core::display_temp::DisplayTemperature>,
        now: f64) -> Option<f64> {
        let SessionPhase::Checking(deadline) = &mut self.phase else { return None };
        let end = *deadline.get_or_insert(now + 6.);
        if !connected || now >= end {
            self.phase = SessionPhase::Uncertain;
        } else if fresh.is_some_and(|sample| {
            use dewpoint_core::fields::OpState;
            let observed = if self.starting { sample.state.is_heating() } else {
                // Unknown or transitional diagnostic states do not prove a stop.
                matches!(sample.state, OpState::Idle | OpState::TempSelect | OpState::Sleep
                    | OpState::Off | OpState::CoolDown)
            };
            Some(sample.epoch) == self.epoch && sample.sequence > self.sequence && observed
        }) {
            self.phase = SessionPhase::Observed;
        } else {
            return Some(end);
        }
        None
    }
}

impl Feedback {
    pub(crate) fn accepted_session(&mut self, id: ActionId, baseline: SessionObservation) {
        let starting = match baseline.command {
            PendingDevice::Start | PendingDevice::StartTimed => true,
            PendingDevice::Stop => false,
            _ => return,
        };
        let pending_dismissed = !self.visible && self.observed.as_ref().is_some_and(|notice|
            notice.kind == Kind::Pending && notice.receipt == Some(id));
        self.session = Some(SessionReceipt {
            id, starting, epoch: baseline.epoch, sequence: baseline.sequence,
            phase: if baseline.epoch.is_some() { SessionPhase::Checking(None) } else { SessionPhase::Uncertain },
            pending_dismissed, terminal_projected: false, projected_over: None,
        });
    }

    pub fn checking_start(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.starting && matches!(s.phase, SessionPhase::Checking(_)))
    }
    pub fn checking_session(&self) -> bool {
        self.session.as_ref().is_some_and(|s| matches!(s.phase, SessionPhase::Checking(_)))
    }

    pub fn session_progress(&mut self, next: &mut Option<Notice>, snap: &dewpoint_core::snapshot::Snapshot,
        display: &dewpoint_core::display_temp::DisplayTemperatureState, now: f64, tx: &mut rune::Tx) {
        let Some(session) = &mut self.session else { return };
        let connected = session.epoch.is_some()
            && snap.connection.status == dewpoint_core::snapshot::ConnStatus::Connected
            && snap.live.temp_display_epoch == session.epoch && snap.carta.is_none();
        let fresh = display.visible(connected && !snap.live.stale, session.epoch,
            snap.live.temp_display_sequence, std::time::Instant::now());
        if let Some(end) = session.advance(connected, fresh, now) {
            tx.wake_at(end);
        }
        let (kind, text) = match (&session.phase, session.starting) {
            (SessionPhase::Checking(_), true) => (Kind::Pending, "Starting session"),
            (SessionPhase::Checking(_), false) => (Kind::Pending, "Stopping session"),
            (SessionPhase::Observed, true) => (Kind::Confirmed, "Session started"),
            (SessionPhase::Observed, false) => (Kind::Confirmed, "Heating stopped"),
            (SessionPhase::Uncertain, true) => (Kind::Notice, "Start unconfirmed. Check your device before trying again."),
            (SessionPhase::Uncertain, false) => (Kind::Notice, "Stop unconfirmed. Check your device now."),
        };
        let direct = next.as_ref().is_some_and(|n| n.receipt == Some(session.id) && n.kind == Kind::Accepted);
        // Explicit failures, other pending work and verified outcomes take
        // precedence. Once a competing notice has been seen and dismissed,
        // its unchanged receipt no longer prevents observing this session.
        let other_finished = next.as_ref().is_some_and(|candidate|
            candidate.kind != Kind::Pending && self.observed.as_ref() == Some(candidate) && !self.visible);
        let quiet_or_generic = next.as_ref().is_none_or(|candidate| candidate.kind == Kind::Accepted);
        let continuing_fallback = session.projected_over.as_ref() == Some(&*next)
            && self.observed.as_ref().is_some_and(|n| n.receipt == Some(session.id));
        if !continuing_fallback {
            session.projected_over = None;
        }
        // Dismissing progress must not change the operation or its observation;
        // don't reopen a dismissed progress/success toast. A possible failure
        // still deserves notification, even after the user dismissed progress.
        if session.pending_dismissed && kind != Kind::Notice {
            if direct { *next = None; }
            return;
        }
        if !direct && !(continuing_fallback || (!session.terminal_projected && (quiet_or_generic || other_finished))) {
            return;
        }
        if !direct && !continuing_fallback {
            session.projected_over = Some(next.clone());
        }
        if kind != Kind::Pending {
            session.terminal_projected = true;
        }
        *next = Some(Notice { kind, message: text.into(), receipt: Some(session.id) });
    }

    pub(crate) fn generation(&self) -> u64 { self.generation }
    pub(crate) fn dismiss_if_generation(&mut self, generation: u64) {
        if self.generation == generation { self.dismiss(); }
    }
    pub(crate) fn reading(&mut self, reading: bool) { self.reading = reading; }
    pub fn visible(&self) -> Option<&Notice> {
        self.visible.then_some(self.observed.as_ref()).flatten()
    }
    pub fn dismiss(&mut self) {
        if let (Some(session), Some(notice)) = (&mut self.session, &self.observed) {
            if notice.receipt == Some(session.id) && notice.kind == Kind::Pending {
                session.pending_dismissed = true;
            }
        }
        self.visible = false;
        self.expires = None;
        self.reading = false;
    }
    /// The Rune frame clock is monotonic. An unchanged acknowledged receipt cannot restart its timer.
    pub fn observe(&mut self, next: Option<Notice>, now: f64) -> (bool, Option<Duration>) {
        self.observe_with_duration(next, now, ToastOptions::DEFAULT.duration)
    }

    pub fn observe_with_duration(&mut self, next: Option<Notice>, now: f64, duration: u8) -> (bool, Option<Duration>) {
        if !now.is_finite() {
            return (false, None);
        }
        let mut changed = false;
        if self.observed != next {
            let continuing = self.observed.as_ref().zip(next.as_ref()).is_some_and(|(old, new)| {
                old.receipt.is_some() && old.receipt == new.receipt && old.kind == Kind::Pending
            });
            if !continuing {
                self.generation = self.generation.wrapping_add(1);
            }
            self.expires = next
                .as_ref()
                .and_then(|n| n.kind.duration().map(|minimum| {
                    let seconds = f64::from(duration.clamp(2, 15));
                    if matches!(n.kind, Kind::Denied | Kind::Notice) { seconds.max(minimum) } else { seconds }
                }))
                .map(|seconds| now + seconds);
            self.visible = next.is_some() && (!continuing || self.visible || next.as_ref().is_some_and(|n| matches!(n.kind, Kind::Denied | Kind::Notice)));
            if !self.visible { self.expires = None; }
            if !self.visible {
                self.reading = false;
            }
            self.observed = next;
            changed = true;
        }
        if self.reading && self.visible {
            return (changed, None);
        }
        if self.visible && self.expires.is_some_and(|end| now >= end) {
            self.dismiss();
            changed = true;
        }
        let wake = self
            .expires
            .map(|end| Duration::from_secs_f64((end - now).clamp(0.001, 15.0)));
        (changed, wake)
    }
}

pub(crate) fn notice_copy(n: &Notice) -> String {
    let mut message = n.message.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.kind == Kind::Denied && !message.starts_with("Blocked:") {
        message = format!("Blocked: {message}");
    } else if n.kind == Kind::Preview && !message.starts_with("Preview:") {
        message = format!("Preview: {message}");
    }
    message
}

pub(crate) fn toast_copy(n: &Notice) -> String {
    let mut message = notice_copy(n);
    if let Some((i, _)) = message.char_indices().nth(190) {
        message.truncate(i);
        message.push('…');
    }
    message
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum ToastPlacement { TopLeft, TopCenter, TopRight, BottomLeft, BottomCenter, BottomRight, DynamicIsland }
impl ToastPlacement {
    pub const ALL: [Self;7] = [Self::TopLeft,Self::TopCenter,Self::TopRight,Self::BottomLeft,Self::BottomCenter,Self::BottomRight,Self::DynamicIsland];
    pub fn from_pref(value: u64) -> Self {
        usize::try_from(value).ok().and_then(|index| Self::ALL.get(index)).copied().unwrap_or(Self::TopLeft)
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left", Self::TopCenter => "Top center", Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left", Self::BottomCenter => "Bottom center", Self::BottomRight => "Bottom right",
            Self::DynamicIsland => "Dynamic Island",
        }
    }
    fn anchor(self, width: f32, height: f32) -> ([f32;4],rune::Side,rune::Align) {
        use rune::{Side, Align};
        let x = match self {
            Self::TopLeft | Self::BottomLeft => 12.,
            Self::TopCenter | Self::BottomCenter | Self::DynamicIsland => width/2.,
            Self::TopRight | Self::BottomRight => width-12.,
        };
        let align = match self {
            Self::TopLeft | Self::BottomLeft => Align::Start,
            Self::TopCenter | Self::BottomCenter | Self::DynamicIsland => Align::Center,
            Self::TopRight | Self::BottomRight => Align::End,
        };
        let bottom = matches!(self, Self::BottomLeft | Self::BottomCenter | Self::BottomRight);
        ([x, if bottom {height-12.} else {12.},0.,0.],if bottom {Side::Top} else {Side::Bottom},align)
    }
}

/// App-wide settings, separately from device action admission. Legacy style
/// values remain valid, and missing customization fields get safe defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ToastOptions {
    pub style: u64,
    pub advanced: bool,
    pub placement: ToastPlacement,
    pub opacity: u8,
    pub blur: u8,
    pub reflection: u8,
    pub width: u8,
    pub duration: u8,
    pub accent: bool,
}
impl ToastOptions {
    pub const DEFAULT: Self = Self {
        style: 0, advanced: false, placement: ToastPlacement::TopLeft, opacity: 12, blur: 12, reflection: 65,
        width: 0, duration: 4, accent: true,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ToastStyle { Compact, ClearGlass, Solid }
impl ToastStyle {
    fn from_pref(value: u64) -> Self {
        match value { 1 => Self::ClearGlass, 2 => Self::Solid, _ => Self::Compact }
    }
    fn material(self, options: ToastOptions, high_contrast: bool) -> (f32, f32, f32) {
        if high_contrast { return (1., 0., 0.46); }
        let alpha = f32::from(options.opacity.clamp(0, 45)) / 100.;
        let blur = f32::from(options.blur.min(30));
        let rim = 0.14 + f32::from(options.reflection.min(100)) / 500.;
        match self {
            Self::Compact => (alpha, blur, rim),
            Self::ClearGlass => (alpha * 0.55, blur * 1.33, rim),
            Self::Solid => (1., 0., 0.18),
        }
    }
}

pub(crate) fn diagnostic_copy(n: &Notice) -> String {
    let status = match n.kind {
        Kind::Pending => "Pending", Kind::Confirmed => "Verified",
        Kind::Accepted => "Acknowledged · unverified", Kind::Preview => "Preview only",
        Kind::Denied => "Blocked", Kind::Notice => "Notice",
    };
    match n.receipt {
        Some(id) => format!("{status} · Receipt #{}", id.0),
        None => format!("{status} · No action receipt"),
    }
}

pub(crate) fn toast_surface(mut lens: rune::El, p: crate::Palette, options: ToastOptions) -> rune::El {
    use crate::ca;
    let style = ToastStyle::from_pref(options.style);
    let (opacity, blur, rim) = style.material(options, p.high_contrast);
    let optical = f32::from(options.reflection.min(100)) / 100.;
    // Neutral glass, no theme, status or accent-colored fill. Only the
    // backdrop provides color. The solid accessibility choice remains neutral.
    lens = lens.radius(14.)
        .fill(ca(if opacity == 1. { 0x202020 } else { 0x000000 }, opacity))
        .border(1., ca(0xffffff, rim))
        .shadow(4., 14., ca(0x000000, 0.27));
    if blur > 0. {
        lens = lens.backdrop_blur(rune::BackdropBlur::new(blur).saturate(1.));
    }
    if style != ToastStyle::Solid && !p.high_contrast {
        lens = lens.linear_gradient(2.34, [
                (0., ca(0xffffff, 0.045 * optical)),
                (0.38, ca(0xffffff, 0.009 * optical)),
                (1., ca(0xffffff, 0.016 * optical)),
            ])
            .border_linear_gradient(1., 2.20, [
                (0., ca(0xffffff, rim + 0.24 * optical)),
                (0.42, ca(0xffffff, rim * 0.50)),
                (0.72, ca(0xffffff, rim * 0.40)),
                (1., ca(0xffffff, rim + 0.11 * optical)),
            ])
            .box_shadow(crate::glass_surface_candidate::inset_shadow(
                0., 0.8, 1.2, ca(0xffffff, 0.12 * optical)));
    }
    lens
}

/// Settings preview uses the very same rendering material as the live
/// toast. It never inserts a fake device receipt or displaces real feedback.
pub(crate) fn toast_sample(p: crate::Palette, options: ToastOptions) -> rune::El {
    use crate::{TEXT, MUTED, ca, label};
    use rune::{col, el, row};
    let notice = Notice { kind: Kind::Confirmed, message: "Settings saved.".into(), receipt: None };
    let mut contents = col().gap(3.).grow(1.).min_w(0.)
        .child(label(notice.message.clone(),12.5,550.,TEXT));
    if options.advanced {
        contents = contents.child(label("Preview · Example notification", 10.5, 500., MUTED).wrap());
    }
    let mut body = row().center_y().gap(6.).w_full().min_w(0.);
    if options.accent { body = body.child(el().size(2.,15.).radius(1.).fill(ca(0x81f4bc,0.76)).a11y_hidden()); }
    toast_surface(col().key("toast-preview").role("img")
        .label("Notification appearance sample").w_full().max_w(216. + f32::from(options.width.min(100)) * 1.2).min_w(0.).padding(8.)
        .child(body.child(contents)), p, options)
}

pub(crate) fn toast(p: crate::Palette, feedback: &Feedback, width: f32, height: f32, options: ToastOptions, page: usize) -> Option<rune::El> {
    use crate::{MUTED, State, TEXT, c, ca, label};
    use rune::{LoopSpec, Shape, col, el, row};
    let n = feedback.visible()?;
    let (rect, side, align) = options.placement.anchor(width,height);
    let token = feedback.generation;
    let accent = match n.kind {
        Kind::Confirmed => 0x81f4bc,
        Kind::Denied => 0xff94a4,
        Kind::Pending => 0xffd27d,
        Kind::Notice => p.iris,
        Kind::Accepted => MUTED,
        Kind::Preview => p.primary,
    };
    let compact = crate::is_narrow_window(width);
    let standard_width: f32 = if compact { 228. } else { 216. };
    let card_width = (standard_width + f32::from(options.width.min(100)) * 1.2)
        .min((width - 24.).max(150.));
    // The active navigation lens may itself lift above the sidebar when hovered.
    // Scope the anchored layer to that lens: its paint-pass dependency covers
    // the parent sidebar and the independently lifted navigation child without
    // changing the toast position beside an anchor.
    let scope = crate::NAV.get(page).map(|nav| format!("nav-{}", nav.0)).unwrap_or_else(|| "sidebar".into());
    let message = if options.advanced {
        let mut message = notice_copy(n);
        if let Some((i, _)) = message.char_indices().nth(260) {
            message.truncate(i);
            message.push('…');
        }
        message
    } else { toast_copy(n) };
    let full_status = notice_copy(n);
    // One line of actual feedback, without a decorative badge or separate
    // generic heading; long errors wrap without moving the dismissal target
    // outside its accessible hit area.
    let copy = label(message.clone(), 12.5, 550., TEXT)
        .key("action-feedback-copy")
        .grow(1.)
        .min_w(0.)
        .wrap_anywhere();
    let close_mark = Shape::new()
        .stroke(vec![[3., 3.], [9., 9.]], 1.5, c(MUTED))
        .stroke(vec![[9., 3.], [3., 9.]], 1.5, c(MUTED));
    let close = crate::interactive_feedback(
        el().key("dismiss-action-feedback")
            .no_window_drag()
            .role("button")
            .label("Dismiss notification")
            .help("Dismiss notification")
            .focusable(true)
            .size(32., 32.)
            .radius(6.)
            .center()
            .child(el().size(12., 12.).shape(close_mark.view_box(12., 12.)).a11y_hidden()),
        MUTED,
        true,
    )
    .on_press(move |s: &mut State| {
        if s.action_feedback.generation == token {
            s.action_feedback.dismiss();
        }
    });
    let mut lens = col()
        .key("action-feedback-toast")
        .role("status")
        .label(full_status)
        .no_window_drag()
        .anchored_rect(rect, side, align, 0.)
        .anchored_scope(scope)
        .raise()
        .paint_order(i16::MAX)
        .w(card_width)
        .min_h(40.)
        .px(7.)
        .py(4.)
        .gap(3.)

        .on_hover_change(|s: &mut State, over: bool, tx: &mut rune::Tx| {
            s.action_feedback.reading = over;
            if !over {
                tx.wake_after(Duration::from_millis(10));
            }
        })
        // Capture clicks so an overlay cannot activate the device control below.
        .on_press(move |s: &mut State| {
            if s.action_feedback.generation == token {
                s.action_feedback.dismiss();
            }
        });
    let mut body = row().center_y().gap(5.).w_full();
    if options.accent {
        body = body.child(el().size(2., 15.).radius(1.).fill(ca(accent, 0.76)).a11y_hidden());
    }
    lens = lens.child(body.child(copy).child(close));
    if options.advanced {
        lens = lens.child(label(diagnostic_copy(n), 10.5, 500., MUTED)
            .key("action-feedback-diagnostics").w_full().wrap());
    }
    if n.kind == Kind::Pending {
        // Low-profile activity track, not a spinning badge or an inferred
        // numerical progress percentage. The existing reduced-motion path
        // remains responsible for respecting user preferences.
        let track = card_width - 14.;
        let shine = el().w(track * 0.33).h(2.).radius(1.)
            .fill(ca(accent, 0.75))
            .looping(LoopSpec::slide(1.18, [-0.82, 0.], [3., 0.]).easing(rune::Easing::LINEAR).fps(24.));
        lens = lens.child(el().key("action-progress").w_full().h(2.).radius(1.)
            .fill(ca(accent, 0.13)).clip_rounded(1.).a11y_hidden().child(shine));
    }
    lens = toast_surface(lens, p, options);
    Some(lens.mount_whole().transition(rune::Transition::asymmetric(
        rune::Transition::offset(0., -4.),
        rune::Transition::none(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn accepted(id: u64) -> ActionResult {
        ActionResult {
            id: ActionId(id),
            outcome: Ok(ActionOutcome::EngineAccepted),
        }
    }
    #[test]
    fn toast_styles_are_distinct_and_unknown_preference_uses_compact() {
        assert_eq!(ToastStyle::from_pref(0), ToastStyle::Compact);
        assert_eq!(ToastStyle::from_pref(99), ToastStyle::Compact);
        let compact = ToastStyle::from_pref(0).material(ToastOptions::DEFAULT, false);
        let clear = ToastStyle::from_pref(1).material(ToastOptions::DEFAULT, false);
        let solid = ToastStyle::from_pref(2).material(ToastOptions::DEFAULT, false);
        assert!(clear.0 < compact.0 && compact.0 < solid.0);
        assert!(clear.0 < 0.08);
        assert!(compact.0 <= 0.12);
        assert!(clear.1 > compact.1 && compact.1 > solid.1);
        assert_eq!(solid.0, 1.);
        assert_eq!(solid.1, 0.);
        // No frost is distinct from explicit high contrast/opaque material.
        let no_frost = ToastStyle::from_pref(1).material(ToastOptions { blur: 0, ..ToastOptions::DEFAULT }, false);
        assert_eq!(no_frost.0, clear.0);
        assert_eq!(no_frost.1, 0.);
        for pref in 0..=2 {
            let material = ToastStyle::from_pref(pref).material(ToastOptions::DEFAULT, true);
            assert_eq!(material.0, 1.);
            assert_eq!(material.1, 0.);
            assert!(material.2 >= 0.30);
        }
    }

    #[test]
    fn advanced_toast_diagnostic_status_is_precise_and_timing_respects_warnings() {
        let n = Notice { kind: Kind::Accepted, message: "Select slot 3 — unverified".into(), receipt: Some(ActionId(42)) };
        assert_eq!(diagnostic_copy(&n), "Acknowledged · unverified · Receipt #42");
        assert!(toast_copy(&n).contains("unverified"));
        let mut feedback = Feedback::default();
        feedback.observe_with_duration(Some(n), 0., 15);
        assert!(feedback.visible().is_some());
        feedback.observe_with_duration(feedback.observed.clone(), 14., 2);
        assert!(feedback.visible().is_some(), "existing deadline does not restart or shorten");
        feedback.observe_with_duration(feedback.observed.clone(), 15., 2);
        assert!(feedback.visible().is_none());
        let warning = Notice { kind: Kind::Denied, message: "Link lost".into(), receipt: None };
        feedback.observe_with_duration(Some(warning.clone()), 20., 2);
        feedback.observe_with_duration(Some(warning.clone()), 26., 2);
        assert!(feedback.visible().is_some());
        feedback.observe_with_duration(Some(warning), 27., 2);
        assert!(feedback.visible().is_none());
        assert_eq!(ToastStyle::ClearGlass.material(ToastOptions { opacity: 0,
            blur: 0, reflection: 0, ..ToastOptions::DEFAULT }, false).0, 0.);
    }

    #[test]
    fn long_notice_truncates_visible_text_but_not_assistive_description() {
        let n = Notice { kind: Kind::Denied, message: "verification unavailable. ".repeat(20) + "Check device now.",
            receipt: None };
        let visual = toast_copy(&n);
        assert!(visual.ends_with('…') && visual.chars().count() <= 191);
        assert!(notice_copy(&n).starts_with("Blocked:"));
        assert!(notice_copy(&n).ends_with("Check device now."));
    }

    #[test]
    fn exact_slot_readback_rejects_changed_scope_slot_or_unverified_receipt() {
        use dewpoint_core::{fields::Family, snapshot::{Snapshot, DeviceInfo, ConnStatus}};
        use std::sync::Arc;
        let mut post = Snapshot::default();
        post.connection.status = ConnStatus::Connected;
        post.connection.device_id = Some("fixture-address".into());
        post.device = Some(DeviceInfo { serial: "fixture-serial".into(), family: Family::Peak, ..DeviceInfo::default() });
        post.live.temp_display_epoch = Some(7);
        post.live.stale = false;
        post.active_slot = Some(2);
        let evidence = ActionEvidence { result: accepted(1), snapshot_after_ack: Some(Arc::new(post.clone())),
            session_observation: None, device_action: Some((PendingDevice::SelectSlot(2), Some(7))), command_ack: None };
        assert_eq!(selected_slot_epoch(&evidence, &post), Some(7));
        for changed in [0, 1, 2, 3] {
            let mut current = post.clone();
            match changed {
                0 => current.active_slot = Some(1),
                1 => current.live.temp_display_epoch = Some(8),
                2 => current.device.as_mut().unwrap().serial = "another-device".into(),
                _ => current.live.stale = true,
            }
            assert_eq!(selected_slot_epoch(&evidence, &current), None);
        }
        let wrong_epoch = ActionEvidence { device_action: Some((PendingDevice::SelectSlot(2), Some(6))), ..evidence.clone() };
        assert_eq!(selected_slot_epoch(&wrong_epoch, &post), None);
        let no_readback = ActionEvidence { snapshot_after_ack: None, ..evidence.clone() };
        assert_eq!(selected_slot_epoch(&no_readback, &post), None);
        let failed = ActionEvidence { result: ActionResult { id: ActionId(1), outcome: Err("rejected".into()) }, ..evidence };
        assert_eq!(selected_slot_epoch(&failed, &post), None);
    }

    #[test]
    fn accepted_copy_is_specific_and_never_labels_an_acknowledgment_applied() {
        let receipt = accepted(1);
        let specific = candidate_for_device(0, false, Some(&receipt), None, None,
            Some(DeviceReceipt { command: PendingDevice::SelectSlot(2), verified_selection: false })).unwrap();
        assert_eq!(specific.kind, Kind::Accepted);
        assert_eq!(specific.message, "Select slot 3 · unverified");
        assert_eq!(toast_copy(&specific), specific.message);
        let selected = candidate_for_device(0, false, Some(&receipt), None, None,
            Some(DeviceReceipt { command: PendingDevice::SelectSlot(2), verified_selection: true })).unwrap();
        assert_eq!(selected.kind, Kind::Confirmed);
        assert_eq!(selected.message, "Slot 3 selected");
        let generic = candidate(0, false, Some(&receipt), None, None).unwrap();
        assert_eq!(generic.message, "Acknowledged · unverified");
        assert!(!generic.message.contains("Sent"));
        let verified = Finished::Profile(profile_view_model::Receipt::Confirmed);
        let confirmed = candidate_for_device(0, false, Some(&receipt), Some(&verified), None,
            Some(DeviceReceipt { command: PendingDevice::SaveSlot(2), verified_selection: false })).unwrap();
        assert_eq!(confirmed.kind, Kind::Confirmed);
        assert_eq!(toast_copy(&confirmed), "Profile saved.");
        let denied = Notice { kind: Kind::Denied, message: "Link lost".into(), receipt: Some(receipt.id) };
        assert_eq!(toast_copy(&denied), "Blocked: Link lost");
        let preview = Notice { kind: Kind::Preview, message: "No changes were made.".into(), receipt: None };
        assert_eq!(toast_copy(&preview), "Preview: No changes were made.");
    }

    #[test]
    fn pending_cannot_claim_success_and_generic_ack_is_not_verified() {
        let receipt = accepted(1);
        let verified = Finished::Profile(profile_view_model::Receipt::Confirmed);
        assert_eq!(
            candidate(1, true, None, None, None).unwrap().message,
            "Working on a service request..."
        );
        assert_eq!(
            candidate(1, false, None, None, None).unwrap().message,
            "Waiting for your device..."
        );
        assert_eq!(
            candidate(1, false, Some(&receipt), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Pending
        );
        assert_eq!(
            candidate(0, true, Some(&receipt), None, None).unwrap().kind,
            Kind::Pending
        );
        assert_eq!(
            candidate(0, false, Some(&receipt), None, None)
                .unwrap()
                .kind,
            Kind::Accepted
        );
        assert_eq!(
            candidate(0, false, Some(&receipt), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Confirmed
        );
        let failed = ActionResult {
            id: ActionId(2),
            outcome: Err("rejected".into()),
        };
        assert_eq!(
            candidate(0, false, Some(&failed), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Denied
        );
        let preview = ActionResult {
            id: ActionId(3),
            outcome: Ok(ActionOutcome::PreviewRecorded),
        };
        assert_eq!(
            candidate(0, false, Some(&preview), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Preview
        );
    }
    fn session_sample(epoch: u64, sequence: u64, state: dewpoint_core::fields::OpState)
        -> dewpoint_core::display_temp::DisplayTemperature {
        dewpoint_core::display_temp::DisplayTemperature { epoch, sequence, state, temp_f: 72., received_at: std::time::Instant::now() }
    }

    #[test]
    fn session_observation_requires_post_ack_pair_and_current_epoch() {
        use dewpoint_core::fields::OpState;
        let mut feedback = Feedback::default();
        feedback.accepted_session(ActionId(4), SessionObservation { command: PendingDevice::Start,
            epoch: Some(8), sequence: 10 });
        let receipt = feedback.session.as_mut().unwrap();
        assert_eq!(receipt.advance(true, Some(session_sample(8, 9, OpState::Active)), 0.), Some(6.));
        assert_eq!(receipt.advance(true, Some(session_sample(8, 10, OpState::Preheat)), 0.1), Some(6.));
        assert_eq!(receipt.advance(true, Some(session_sample(9, 11, OpState::Active)), 0.2), Some(6.));
        assert_eq!(receipt.advance(true, Some(session_sample(8, 11, OpState::Unknown)), 0.3), Some(6.));
        assert_eq!(receipt.advance(true, Some(session_sample(8, 12, OpState::Preheat)), 0.4), None);
        assert_eq!(receipt.phase, SessionPhase::Observed);
        assert!(!feedback.checking_start());
    }

    #[test]
    fn disconnected_or_expired_stop_cannot_be_confirmed_by_late_idle() {
        use dewpoint_core::fields::OpState;
        for disconnected in [true, false] {
            let mut receipt = SessionReceipt { id: ActionId(4), starting: false, epoch: Some(5),
                sequence: 15, phase: SessionPhase::Checking(None),
                pending_dismissed: false, terminal_projected: false, projected_over: None };
            assert_eq!(receipt.advance(true, None, 0.), Some(6.));
            assert_eq!(receipt.advance(true, Some(session_sample(5, 16, OpState::FactoryTest)), 1.), Some(6.));
            assert_eq!(receipt.advance(!disconnected, Some(session_sample(5, 17, OpState::Idle)),
                if disconnected { 1. } else { 6. }), None);
            assert_eq!(receipt.phase, SessionPhase::Uncertain);
            assert_eq!(receipt.advance(true, Some(session_sample(5, 18, OpState::Idle)), 7.), None);
            assert_eq!(receipt.phase, SessionPhase::Uncertain);
        }
    }

    #[test]
    fn competing_toast_does_not_drop_accepted_start_observation() {
        let mut feedback = Feedback::default();
        feedback.accepted_session(ActionId(1), SessionObservation { command: PendingDevice::StartTimed,
            epoch: Some(1), sequence: 2 });
        let mut snap = dewpoint_core::snapshot::Snapshot::default();
        snap.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
        snap.live.temp_display_epoch = Some(1);
        snap.live.stale = false;
        let mut rt = rune::Runtime::new(feedback, |_, _| rune::el(), (300., 200.), rune::Env::new(true, 1.));
        rt.update(|f, tx| {
            let mut other = Some(Notice { kind: Kind::Pending, message: "Other".into(), receipt: Some(ActionId(2)) });
            f.session_progress(&mut other, &snap, &Default::default(), 0., tx);
            assert_eq!(other.unwrap().message, "Other");
            assert!(f.checking_start());
        });
        rt.update(|f, tx| {
            let mut next = candidate(0, false, Some(&accepted(1)), None, None);
            f.session_progress(&mut next, &snap, &Default::default(), 6., tx);
            assert_eq!(next.unwrap().kind, Kind::Notice);
            assert!(!f.checking_start());
        });
    }

    #[test]
    fn masked_session_surfaces_once_and_does_not_resurrect_after_other_receipt() {
        let mut feedback = Feedback::default();
        feedback.accepted_session(ActionId(11), SessionObservation { command: PendingDevice::Start,
            epoch: Some(1), sequence: 2 });
        let mut snap = dewpoint_core::snapshot::Snapshot::default();
        snap.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
        snap.live.temp_display_epoch = Some(1);
        snap.live.stale = false;
        let mut rt = rune::Runtime::new(feedback, |_, _| rune::el(), (300., 200.), rune::Env::new(true, 1.));
        rt.update(|f, tx| {
            // An unrelated quiet completion has removed last_action entirely.
            let mut next = None;
            f.session_progress(&mut next, &snap, &Default::default(), 0., tx);
            assert_eq!(next.as_ref().unwrap().receipt, Some(ActionId(11)));
            assert_eq!(next.as_ref().unwrap().kind, Kind::Pending);
            f.observe(next, 0.);
        });
        rt.update(|f, tx| {
            // A more recent denial must be displayed, not mislabeled as session success.
            let newer = Notice { kind: Kind::Denied, message: "Other error".into(), receipt: Some(ActionId(12)) };
            let mut next = Some(newer.clone());
            f.session_progress(&mut next, &snap, &Default::default(), 6., tx);
            assert_eq!(next, Some(newer));
            f.observe(next, 6.);
            f.dismiss();
        });
        rt.update(|f, tx| {
            let newer = Notice { kind: Kind::Denied, message: "Other error".into(), receipt: Some(ActionId(12)) };
            let mut next = Some(newer.clone());
            f.session_progress(&mut next, &snap, &Default::default(), 6.1, tx);
            assert_eq!(next.as_ref().unwrap().receipt, Some(ActionId(11)));
            assert_eq!(next.as_ref().unwrap().kind, Kind::Notice);
            f.observe(next, 6.1);
            let mut same = Some(newer);
            f.session_progress(&mut same, &snap, &Default::default(), 6.2, tx);
            assert_eq!(same.as_ref().unwrap().receipt, Some(ActionId(11)));
            assert!(!f.observe(same, 6.2).0, "terminal fallback must not restart its timer");
        });
        rt.update(|f, tx| {
            let mut next = candidate(0, false, Some(&accepted(13)), None, None);
            f.session_progress(&mut next, &snap, &Default::default(), 6.3, tx);
            assert_eq!(next.as_ref().unwrap().receipt, Some(ActionId(13)));
            f.observe(next, 6.3);
            let mut none = None;
            f.session_progress(&mut none, &snap, &Default::default(), 6.4, tx);
            assert!(none.is_none(), "terminal session notice is not replayed");
        });
    }

    #[test]
    fn progress_dismissed_before_ack_stays_dismissed_but_unconfirmed_is_reported() {
        let mut feedback = Feedback::default();
        feedback.observe(Some(Notice { kind: Kind::Pending, message: "Starting session".into(),
            receipt: Some(ActionId(31)) }), 0.);
        feedback.dismiss();
        feedback.accepted_session(ActionId(31), SessionObservation { command: PendingDevice::Start,
            epoch: Some(1), sequence: 2 });
        let mut snap = dewpoint_core::snapshot::Snapshot::default();
        snap.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
        snap.live.temp_display_epoch = Some(1);
        snap.live.stale = false;
        let mut rt = rune::Runtime::new(feedback, |_, _| rune::el(), (300., 200.), rune::Env::new(true, 1.));
        rt.update(|f, tx| {
            let mut none = None;
            f.session_progress(&mut none, &snap, &Default::default(), 1., tx);
            assert!(none.is_none());
            assert!(f.checking_start());
            f.observe(none, 1.);
            let mut direct = candidate(0, false, Some(&accepted(31)), None, None);
            f.session_progress(&mut direct, &snap, &Default::default(), 1.1, tx);
            assert!(direct.is_none());
            let mut fallback = None;
            f.session_progress(&mut fallback, &snap, &Default::default(), 7., tx);
            assert_eq!(fallback.as_ref().unwrap().kind, Kind::Notice);
            assert_eq!(fallback.as_ref().unwrap().receipt, Some(ActionId(31)));
        });
    }

    #[test]
    fn later_stop_receipt_supersedes_start_and_cannot_confirm_start() {
        let mut feedback = Feedback::default();
        feedback.accepted_session(ActionId(21), SessionObservation { command: PendingDevice::Start,
            epoch: Some(3), sequence: 5 });
        feedback.accepted_session(ActionId(22), SessionObservation { command: PendingDevice::Stop,
            epoch: Some(3), sequence: 7 });
        let session = feedback.session.as_mut().unwrap();
        assert_eq!(session.id, ActionId(22));
        assert!(!session.starting);
        use dewpoint_core::fields::OpState;
        assert_eq!(session.advance(true, Some(session_sample(3, 8, OpState::Active)), 0.), Some(6.));
        assert_eq!(session.advance(true, Some(session_sample(3, 9, OpState::Idle)), 0.1), None);
        assert_eq!(session.phase, SessionPhase::Observed);
        assert!(!feedback.checking_start());
    }

    #[test]
    fn timer_does_not_redisplay_same_receipt_and_pending_does_not_expire() {
        let mut model = Feedback::default();
        let pending = candidate(1, false, None, None, None);
        assert_eq!(model.observe(pending.clone(), 0.0), (true, None));
        assert_eq!(model.observe(pending, 20.0), (false, None));
        assert_eq!(model.visible().unwrap().kind, Kind::Pending);
        let one = candidate(0, false, Some(&accepted(1)), None, None);
        assert!(model.observe(one.clone(), 21.0).0);
        assert!(model.observe(one.clone(), 25.0).0);
        assert!(model.visible().is_none());
        assert!(!model.observe(one, 27.0).0);
        let two = candidate(0, false, Some(&accepted(2)), None, None);
        assert!(model.observe(two.clone(), 28.0).0);
        model.dismiss();
        assert!(!model.observe(two, 28.1).0);
        assert!(model.visible().is_none());
    }
}
