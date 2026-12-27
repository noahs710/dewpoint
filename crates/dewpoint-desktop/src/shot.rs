use crate::app::{DabApp, Tab};
use dewpoint_core::engine::{Op, SettingsPatch};
use dewpoint_core::fields::Family;
use dewpoint_core::lantern::LanternKind;
use dewpoint_core::snapshot::{CurvePhase, Snapshot};
use dewpoint_core::codec::Rgb;
use dewpoint_core::fields::OpState;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy)]
pub enum ShotAction {
    OpenConnect(bool),
    Scan,
    ConnectDemo(Family),
    SetTab(Tab),
    SetTheme(&'static str),
    RerollDaily,
    DismissDaily,
    ShowDaily,
    SelectCurve(&'static str),
    LanternEffect(&'static str),
    QuickSession,
    StopSession,
    RunCurve(&'static str),
    StopCurve,
    DismissResult,
}

pub enum Until {
    Connected,
    ScanDone,
    SessionActiveWarm,
    ResultReady,
    CurveRunning(f64),
    CurveIdle,
    ThemeActive(&'static str),
    DailyRound(u32),
    DailyDismissed(bool),
}

pub enum ShotStep {
    Wait(f64),
    Do(ShotAction),
    Until(Until),
    Capture(&'static str),
    Exit,
}

pub struct ShotDriver {
    pub dir: PathBuf,
    pub steps: Vec<ShotStep>,
    pub idx: usize,
    pub entered: Option<Instant>,
    pub launched: bool,
    pub done_count: Arc<AtomicUsize>,
    pub request_count: usize,
}

impl ShotDriver {
    pub fn from_env() -> Option<Self> {
        let dir = std::env::var("DEWPOINT_SHOTS_DIR").ok().filter(|s| !s.trim().is_empty())?;
        let dir = PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        let steps = match std::env::var("DEWPOINT_SHOTS_MODE").as_deref() {
            Ok("appearance") => appearance_script(),
            Ok("daily") => daily_script(),
            _ => script(),
        };
        Some(Self { dir, steps, idx: 0, entered: None, launched: false, done_count: Arc::new(AtomicUsize::new(0)), request_count: 0 })
    }
}

fn script() -> Vec<ShotStep> {
    use ShotAction as A;
    use ShotStep as S;
    use Until as U;
    vec![
        S::Wait(1.6),
        S::Do(A::OpenConnect(true)),
        S::Do(A::Scan),
        S::Until(U::ScanDone),
        S::Wait(0.5),
        S::Capture("01_connect_picker.png"),
        S::Do(A::OpenConnect(false)),
        S::Do(A::ConnectDemo(Family::Peak)),
        S::Until(U::Connected),
        S::Wait(1.0),
        S::Do(A::SetTab(Tab::Dashboard)),
        S::Wait(0.7),
        S::Capture("02_dashboard.png"),
        S::Do(A::SetTab(Tab::Curves)),
        S::Do(A::SelectCurve("cold-start")),
        S::Wait(0.6),
        S::Capture("03_curve_studio.png"),
        S::Do(A::SetTab(Tab::Profiles)),
        S::Wait(0.5),
        S::Capture("04_profiles.png"),
        S::Do(A::SetTab(Tab::Lantern)),
        S::Do(A::LanternEffect("aurora")),
        S::Wait(1.2),
        S::Capture("05_lantern.png"),
        S::Do(A::SetTab(Tab::Sessions)),
        S::Wait(0.7),
        S::Capture("06_sessions.png"),
        S::Do(A::SetTab(Tab::Achievements)),
        S::Wait(0.6),
        S::Capture("07_achievements.png"),
        S::Do(A::SetTab(Tab::Settings)),
        S::Wait(0.6),
        S::Capture("08_settings.png"),
        S::Do(A::DismissResult),
        S::Do(A::SetTab(Tab::Dashboard)),
        S::Wait(0.4),
        S::Do(A::QuickSession),
        S::Until(U::SessionActiveWarm),
        S::Wait(0.9),
        S::Capture("09_dashboard_live.png"),
        S::Until(U::ResultReady),
        S::Wait(0.9),
        S::Capture("10_result_modal.png"),
        S::Do(A::DismissResult),
        S::Do(A::SetTab(Tab::Curves)),
        S::Do(A::SelectCurve("cold-start")),
        S::Do(A::RunCurve("cold-start")),
        S::Until(U::CurveRunning(9.0)),
        S::Wait(0.4),
        S::Capture("11_curve_live.png"),
        S::Do(A::StopCurve),
        S::Until(U::CurveIdle),
        S::Wait(1.2),
        S::Do(A::DismissResult),
        S::Do(A::SetTab(Tab::Dashboard)),
        S::Wait(0.6),
        S::Capture("12_dashboard_after.png"),
        S::Do(A::SetTab(Tab::Appearance)),
        S::Wait(0.5),
        S::Capture("13_appearance.png"),
        S::Exit,
    ]
}

/// Isolated appearance review: deliberately no scan, connection, heater/session,
/// lantern, microphone or other physical-device actions.
fn appearance_script() -> Vec<ShotStep> {
    use ShotAction as A;
    use ShotStep as S;
    use Until as U;
    let mut steps = vec![S::Wait(1.0), S::Do(A::SetTab(Tab::Appearance)), S::Wait(0.6), S::Capture("01_appearance_aurora.png")];
    for (id, catalogue, dashboard) in [
        ("nord", "02_appearance_nord.png", "03_dashboard_nord.png"),
        ("tokyo-night", "04_appearance_tokyo_night.png", "05_dashboard_tokyo_night.png"),
        ("rose", "06_appearance_rose.png", "07_dashboard_rose.png"),
    ] {
        steps.extend([S::Do(A::SetTab(Tab::Appearance)), S::Do(A::SetTheme(id)), S::Until(U::ThemeActive(id)), S::Wait(0.5), S::Capture(catalogue),
            S::Do(A::SetTab(Tab::Dashboard)), S::Wait(0.5), S::Capture(dashboard)]);
    }
    steps.push(S::Exit);
    steps
}

/// Isolated daily history review. Uses only seeded records; no BLE/heat actions.
fn daily_script() -> Vec<ShotStep> {
    use ShotAction as A;
    use ShotStep as S;
    use Until as U;
    vec![S::Wait(0.8), S::Do(A::SetTab(Tab::Dashboard)), S::Until(U::DailyRound(1)), S::Wait(0.4), S::Capture("01_daily_complete.png"),
        S::Do(A::RerollDaily), S::Until(U::DailyRound(2)), S::Wait(0.4), S::Capture("02_daily_rerolled.png"),
        S::Do(A::DismissDaily), S::Until(U::DailyDismissed(true)), S::Wait(0.4), S::Capture("03_daily_hidden.png"),
        S::Do(A::ShowDaily), S::Until(U::DailyDismissed(false)), S::Wait(0.4), S::Capture("04_daily_restored.png"), S::Exit]
}

#[cfg(test)]
mod appearance_tests {
    use super::*;
    #[test]
    fn daily_harness_has_no_physical_device_actions() {
        let steps = daily_script();
        assert!(matches!(steps.last(), Some(ShotStep::Exit)));
        assert_eq!(steps.iter().filter(|s| matches!(s, ShotStep::Capture(_))).count(), 4);
        for step in steps {
            assert!(matches!(step, ShotStep::Wait(_) | ShotStep::Do(ShotAction::SetTab(_) | ShotAction::RerollDaily | ShotAction::DismissDaily | ShotAction::ShowDaily) | ShotStep::Until(Until::DailyRound(_) | Until::DailyDismissed(_)) | ShotStep::Capture(_) | ShotStep::Exit));
        }
    }
    #[test]
    fn appearance_harness_has_no_physical_device_actions() {
        let steps = appearance_script();
        assert!(matches!(steps.last(), Some(ShotStep::Exit)));
        assert_eq!(steps.iter().filter(|s| matches!(s, ShotStep::Capture(_))).count(), 7);
        for step in steps {
            assert!(matches!(step, ShotStep::Wait(_) | ShotStep::Do(ShotAction::SetTab(_) | ShotAction::SetTheme(_)) | ShotStep::Until(Until::ThemeActive(_)) | ShotStep::Capture(_) | ShotStep::Exit));
        }
    }
}

fn done(app: &DabApp, u: &Until) -> bool {
    let s: &Snapshot = &app.snap;
    match u {
        Until::Connected => app.connected(),
        Until::ScanDone => !s.scan.scanning && s.scan.last_scan.is_some(),
        Until::SessionActiveWarm => s.live.state == OpState::Active && s.live.temp_f > 420.0 && s.session.active,
        Until::ResultReady => s.last_result.is_some(),
        Until::CurveRunning(x) => s.curve_run.as_ref().map(|r| r.phase == CurvePhase::Running && r.elapsed_s >= *x).unwrap_or(false),
        Until::CurveIdle => s.curve_run.is_none(),
        Until::ThemeActive(id) => s.settings.theme == *id,
        Until::DailyRound(round) => s.daily.completed && s.daily.round == *round,
        Until::DailyDismissed(hidden) => s.daily.dismissed == *hidden,
    }
}

fn perform(app: &mut DabApp, a: ShotAction) {
    match a {
        ShotAction::OpenConnect(v) => app.show_connect = v,
        ShotAction::Scan => app.cmd(Op::Scan),
        ShotAction::ConnectDemo(f) => app.cmd(Op::ConnectSimulator { family: f }),
        ShotAction::SetTab(t) => app.tab = t,
        ShotAction::SetTheme(id) => app.cmd(Op::UpdateSettings(Box::new(SettingsPatch { theme: Some(id.to_owned()), ..Default::default() }))),
        ShotAction::RerollDaily => app.cmd(Op::RerollDaily),
        ShotAction::DismissDaily => app.cmd(Op::DismissDaily),
        ShotAction::ShowDaily => app.cmd(Op::ShowDaily),
        ShotAction::SelectCurve(id) => {
            app.selected_curve = id.to_string();
            app.curve_editor = None;
        }
        ShotAction::LanternEffect(id) => {
            if let Some(kind) = LanternKind::from_id(id) {
                app.cmd(Op::LanternSelect { kind, color: Rgb::default() });
            }
        }
        ShotAction::QuickSession => {
            let engine = app.engine.clone();
            let tx = app.err_tx.clone();
            let mut prof = app.snap.profiles[1].clone();
            prof.name = "Evening Session".into();
            prof.temp_f = 500.0;
            prof.duration_s = 15.0;
            tokio::spawn(async move {
                if let Err(e) = engine.call(Op::SaveProfile { profile: prof }).await {
                    let _ = tx.send(dewpoint_core::engine::friendly_error(&e));
                    return;
                }
                if let Err(e) = engine.call(Op::Start { slot: Some(1) }).await {
                    let _ = tx.send(dewpoint_core::engine::friendly_error(&e));
                }
            });
        }
        ShotAction::StopSession => app.cmd(Op::Stop),
        ShotAction::RunCurve(id) => app.cmd(Op::RunCurve { id: id.to_string() }),
        ShotAction::StopCurve => app.cmd(Op::StopCurve),
        ShotAction::DismissResult => app.cmd(Op::DismissResult),
    }
}

pub fn advance(app: &mut DabApp, ctx: &egui::Context) {
    let Some(mut driver) = app.shot.take() else { return };
    if driver.idx >= driver.steps.len() {
        app.shot = Some(driver);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        return;
    }
    let now = Instant::now();
    let entered = *driver.entered.get_or_insert(now);
    let elapsed = now.duration_since(entered).as_secs_f64();
    let mut advance = false;
    let step_idx = driver.idx;
    // Determine what to do without holding a borrow on app.
    let action: Option<ShotAction> = match &driver.steps[step_idx] {
        ShotStep::Wait(s) => {
            if elapsed >= *s {
                advance = true;
            }
            None
        }
        ShotStep::Do(a) => {
            advance = true;
            Some(*a)
        }
        ShotStep::Until(u) => {
            if done(app, u) || elapsed > 75.0 {
                if elapsed > 75.0 {
                    tracing::warn!("screenshot step timed out after 75s");
                }
                advance = true;
            }
            None
        }
        ShotStep::Capture(name) => {
            if !driver.launched {
                driver.launched = true;
                driver.request_count += 1;
                let target = driver.request_count;
                let path = driver.dir.join(name);
                let done_count = driver.done_count.clone();
                let ctx2 = ctx.clone();
                ctx.request_screenshot(move |image| {
                    let [w, h] = image.size();
                    let mut buf: Vec<u8> = Vec::with_capacity(w * h * 4);
                    for px in image.pixels() {
                        let [r, g, b, a] = px.to_srgba_unmultiplied();
                        buf.extend_from_slice(&[r, g, b, a]);
                    }
                    if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, buf) {
                        if let Err(e) = img.save(&path) {
                            tracing::warn!("failed to save screenshot {}: {e}", path.display());
                        } else {
                            tracing::info!("saved screenshot {}", path.display());
                        }
                    }
                    done_count.store(target, Ordering::SeqCst);
                    ctx2.request_repaint();
                });
            } else if driver.done_count.load(Ordering::SeqCst) >= driver.request_count {
                advance = true;
            }
            None
        }
        ShotStep::Exit => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            None
        }
    };
    if let Some(a) = action {
        perform(app, a);
    }
    if advance {
        driver.idx += 1;
        driver.entered = None;
        driver.launched = false;
        ctx.request_repaint();
    }
    app.shot = Some(driver);
}
