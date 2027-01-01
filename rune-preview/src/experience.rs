use crate::{MUTED, Palette, State, TEXT, c, ca, label, panel};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, TextEdit, TextStyle, Tx, col, el, row};
use serde_json::{Value, json};
use std::{
    fs,
    time::{Duration, Instant},
};

#[derive(Default, Debug)]
pub struct Experience {
    pub layout: Option<Value>,
    pub(crate) appearance_tab: crate::appearance_controls::Tab,
    pub(crate) inline_preference_drag: Option<(String, &'static str, Value)>,
    pub(crate) toast_preference_drag: Option<(&'static str, u8)>,
    pub moving_card: Option<usize>,
    pub(crate) dashboard_drag: Option<crate::bound_pages::dashboard::ModuleDrag>,
    pub(crate) dashboard_module_rects: [Option<[f32; 4]>;crate::layout_editor::MODULES.len()],
    pub section: Option<usize>,
    pub lab: crate::intelligence::Lab,
    pub(crate) break_reminder: Option<(String,Instant,bool)>,
    pub(crate) coach: crate::flow::Coach,
    pub(crate) last_coach: Option<(String, Instant)>,
    pub(crate) share_ready: Option<String>,
    pub(crate) card_export: Option<std::sync::mpsc::Receiver<Result<String,String>>>,
    pub(crate) correction_preview: Option<crate::flow::CorrectionPreview>,
    pub(crate) backups: crate::flow::backups::Backups,
    pub(crate) diagnostic_preview: Option<String>,
    pub(crate) conversation: Option<(String, Instant)>,
    pub(crate) routine_launch_done: bool,
    pub(crate) routine_mini_set: bool,
    pub(crate) voice_profile_key: Option<String>,
    pub prefs: Value,
    pub key: String,
    pub monitor:crate::monitor::Monitor,
    pub search: Option<TextEdit>,
    pub search_pending: Option<(String,Instant)>,
    pub accent: Option<TextEdit>,
    pub note: String,
    pub ptt: bool,
    pub last_question:Option<(String,Instant)>,
    pub replay: Option<crate::session_replay::ReplayState>,
    held: bool,
    shortcut_key: u64,
    wait_release: bool,
    device_changed: bool,
    was_online: bool,
    pub(crate) settings_menu: bool,
    // UI-only disclosure state; never serialized or sent to a service.
    pub(crate) settings_expanded: std::collections::BTreeSet<&'static str>,
    pub(crate) voice_panel: usize,
    pub(crate) pairing_help: bool,
    pub(crate) sample: crate::bound_pages::first_look::Sample,
    pub(crate) history_totals: bool,
    writable: bool,
    load_error: Option<String>,
    save_error: Option<String>,
    connected: Option<Instant>,
    start_charge: Option<f64>,
    drops: Vec<String>,
    result: Option<(String, Instant)>,
    pub reveal: f64,
    pub summary: Option<String>,
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
fn path() -> std::path::PathBuf {
    dewpoint_core::store::data_dir().join("experience.json")
}

/// Older builds could materialize a previously unseen scope as JSON null just
/// by observing it. A null scope contains no preferences, so it is equivalent
/// to an empty object. Preserve every existing value and continue rejecting
/// other malformed shapes (never overwrite a genuinely corrupt file).
pub(crate) fn normalize_preferences(value: &mut Value) -> Result<bool, String> {
    let scopes = value.as_object_mut().ok_or("Invalid preferences.")?;
    if scopes.iter().any(|(key, scope)| key != "version" && !scope.is_object() && !scope.is_null()) {
        return Err("Invalid preferences.".into());
    }
    let mut changed = false;
    for (key, scope) in scopes {
        if key != "version" && scope.is_null() {
            *scope = json!({});
            changed = true;
        }
    }
    Ok(changed)
}

impl Experience {
    pub(crate) fn device_history_visible(&self) -> bool {
        self.section == Some(4) && self.settings_expanded.contains("device-history")
    }

    pub fn reply(&self, text:String)->String{
        let response=match self.setting("length"){
            1=>text.split_once(": ").map_or(text.clone(),|(_,v)|v.to_owned()),
            2=>text,
            _=>text
        };
        response
    }
    pub fn set(&mut self,field:&str,value:Value,live:bool){ self.prefs[&self.key][field]=value; self.save(live); }
    /// Keep in-progress sliders separate from the saved profile. A concurrent
    /// settings save, cancellation or device change must never persist a preview.
    pub(crate) fn inline_preference_gesture(&mut self, field: &'static str, phase: rune::Phase, cancelled: bool, value: Option<Value>, live: bool) {
        if cancelled { self.inline_preference_drag = None; return; }
        if phase == rune::Phase::Down {
            self.inline_preference_drag = value.map(|v|(self.key.clone(),field,v));
            return;
        }
        if !self.inline_preference_drag.as_ref().is_some_and(|(key,name,_)|key == &self.key && *name == field) { return; }
        if phase == rune::Phase::Up {
            self.inline_preference_drag = None;
            if let Some(value) = value { self.set(field,value,live); }
        } else if let Some(value) = value {
            self.inline_preference_drag = Some((self.key.clone(),field,value));
        }
    }
    pub fn profile(&self) -> &Value {
        &self.prefs[&self.key]
    }
    pub fn setting(&self, name: &str) -> u64 {
        if name=="mini" && self.routine_mini_set{return 1;}
        if name == "atmosphere" {
            return self.layout_value(name).as_u64().filter(|v| *v <= 200).unwrap_or(100);
        }
        self.layout_value(name).as_u64().unwrap_or_default()
    }
    fn write_preferences(&self) -> Result<(), String> {
        if !self.writable {
            if let Some(error) = &self.load_error {
                return Err(format!("Preferences could not be loaded: {error}. The existing file has not been overwritten."));
            }
            return Err("This device's settings can't be saved here right now — changes only last until you close the app.".into());
        }
        // Revalidate at the disk boundary. A future caller performing a mutable
        // JSON lookup must not make the next launch or backup unreadable.
        let mut prefs = self.prefs.clone();
        normalize_preferences(&mut prefs)?;
        let file = path();
        let tmp = file.with_extension("tmp");
        let dir = file.parent().ok_or("Preferences folder is unavailable.")?;
        fs::create_dir_all(dir)
            .and_then(|_| fs::write(&tmp, prefs.to_string()))
            .and_then(|_| fs::rename(tmp, file))
            .map_err(|e| format!("Could not save preferences: {e}"))
    }
    pub(crate) fn persist(&mut self) -> Result<(), String> {
        self.write_preferences()?;
        if self.save_error.take().as_ref() == Some(&self.note) {
            self.note.clear();
        }
        Ok(())
    }
    pub(crate) fn report_save_error(&mut self, message: String) {
        self.save_error = Some(message.clone());
        self.note = message;
    }
    pub(crate) fn save(&mut self, live: bool) {
        if live && let Err(message) = self.persist() {
            self.report_save_error(message);
        }
    }
    pub fn palette(&self, mut p: Palette, snap: &Snapshot) -> Palette {
        if self.setting("reward") == 1 && snap.achievements.iter().any(|a| a.unlocked_at.is_some())
        {
            p.primary = 0xffdb87;
            p.secondary = 0x79ebdd;
            p.tint = 0xffce73;
            p.blooms = [0x813f19, 0x2c8171, 0x744e80];
        }
        if let Some(accent) = self.profile()["accent"].as_u64().filter(|v| *v <= 0xffffff) {
            p.primary = accent as u32;
        }
        crate::flow::palette(crate::studio::colors(p,self),self,snap)
    }
    pub(crate) fn drop_count(&self) -> usize { self.drops.len() }
    fn observe(&mut self, s: &Snapshot, now: Instant, live: bool) -> bool {
        let serial = s.device.as_ref().filter(|d| !d.serial.trim().is_empty() && !d.is_demo).map(|d| d.serial.as_str());
        let mut changed = match serial {
            Some(id) => self.key.strip_prefix("device:") != Some(id),
            None => self.key != "default",
        };
        let online = s.device.is_some() && s.connection.status == dewpoint_core::snapshot::ConnStatus::Connected;
        let mut dirty = false;
        if !changed && self.key != "default" {
            if online && !self.was_online {
                self.connected.get_or_insert(now);
            } else if !online && self.was_online {
                self.drops.insert(0, format!("{} · {}", chrono::Local::now().format("%H:%M"), s.connection.detail));
                self.drops.truncate(5);
                self.connected = None;
                dirty = true;
            }
        }
        if changed {
            if self.connected.take().is_some() {
                self.drops.insert(0, format!("{} · {}", chrono::Local::now().format("%H:%M"), s.connection.detail));
                self.drops.truncate(5);
                dirty = true;
            }
            self.finish_layout(false, false);
            self.device_changed = true;
            self.coach.reset();
            self.last_coach=None;
            self.conversation=None;
            self.last_question=None;
            self.correction_preview=None;
            self.share_ready=None;
            self.key = serial.map_or_else(|| "default".into(), |id| format!("device:{id}"));
            self.accent = None;
            self.start_charge = None;
            if self.key != "default" && online {
                self.connected = Some(now);
            }
        }
        self.was_online = online;
        let update = self.monitor.observe(s, now, changed);
        if changed {
            let key = self.key.clone();
            let saved: Vec<String> = self.prefs[&key]["link_log"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .take(12)
                .collect();
            self.monitor.restore_history(&saved);
        }
        let key = self.key.clone();
        if self.prefs[&key].is_null() {
            // IndexMut would otherwise create a null scope even when no
            // monitor events or preferences are present to populate it.
            self.prefs[&key] = json!({});
        }
        let prof = &mut self.prefs[key];
        if let Some(sample) = update.sample {
            let mut log = prof["link_log"].as_array().cloned().unwrap_or_default();
            if log.first().and_then(Value::as_str) != Some(sample.as_str()) {
                log.insert(0, json!(sample));
                log.truncate(12);
                prof["link_log"] = json!(log);
                dirty = true;
            }
        }
        if let Some(run) = update.run_minutes {
            let mut runs = prof["battery_runs"].as_array().cloned().unwrap_or_default();
            if !runs.first().and_then(Value::as_f64).is_some_and(|v| (v - run).abs() < 0.5) {
                runs.insert(0, json!(run));
                runs.truncate(20);
                prof["battery_runs"] = json!(runs);
                dirty = true;
            }
        }
        if !update.events.is_empty() {
            let mut events = prof["device_events"].as_array().cloned().unwrap_or_default();
            for event in update.events {
                if events.first().and_then(Value::as_str) != Some(event.as_str()) {
                    events.insert(0, json!(event));
                }
            }
            events.truncate(40);
            prof["device_events"] = json!(events);
            dirty = true;
        }
        if dirty {
            self.save(live);
        }
        if self.connected.is_some()
            && !s.live.stale
            && s.live.updated_ms > 0
            && (0.0..=100.).contains(&s.live.battery_pct)
        {
            self.start_charge.get_or_insert(s.live.battery_pct);
        }
        if let Some(r) = &s.last_result {
            if self.result.as_ref().map(|x| &x.0) != Some(&r.id) {
                self.result = Some((r.id.clone(), now));
                self.summary = Some(crate::intelligence::share_score_text(r));
                changed = true;
            }
        } else {
            self.result = None;
        }
        if let Some((_, at)) = &self.result {
            let age = now.duration_since(*at).as_secs_f64();
            let t = (age / 0.65).min(1.);
            changed |= self.reveal != t;
            self.reveal = t;
            if age >= 6. {
                changed |= self.summary.take().is_some();
            }
        } else {
            changed |= self.summary.take().is_some();
        }
        changed
    }
    fn health(&self, s: &Snapshot) -> String {
        let Some(d) = &s.device else {
            return format!("{:?} · {}", s.connection.status, s.connection.detail);
        };
        let secs = self.connected.map_or(0, |at| at.elapsed().as_secs());
        let signal = s
            .scan
            .devices
            .iter()
            .find(|r| Some(&r.id) == s.connection.device_id.as_ref())
            .and_then(|r| r.rssi)
            .map(|v| format!(" · last scan {v} dBm"))
            .unwrap_or_default();
        let battery = if s.live.stale
            || s.live.updated_ms == 0
            || !(0.0..=100.).contains(&s.live.battery_pct)
        {
            "Battery unavailable · check connection".into()
        } else {
            let b = s.live.battery_pct;
            format!(
                "Battery {b:.0}% ({:+.0} since connect){}",
                b - self.start_charge.unwrap_or(b),
                if b <= 20. { " · Charge soon" } else { "" }
            )
        };
        format!(
            "{} · FW {} · {:?} · connected {}m {}s{signal}\n{battery}",
            d.name,
            d.fw,
            d.chamber,
            secs / 60,
            secs % 60
        )
    }
}

impl State {
    pub fn load_experience(&mut self) {
        let x = &mut self.experience;
        x.writable = false;
        x.key = "default".into();
        x.load_error = None;
        let mut recovered = false;
        match fs::read(path()) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(mut v) => match normalize_preferences(&mut v) {
                    Ok(changed) => {
                        recovered = changed;
                        x.prefs = v;
                    }
                    Err(_) => {
                        x.note = "Invalid experience preferences".into();
                        x.load_error = Some(x.note.clone());
                        return;
                    }
                }
                _ => {
                    x.note = "Invalid experience preferences".into();
                    x.load_error = Some(x.note.clone());
                    return;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                x.note = e.to_string();
                x.load_error = Some(x.note.clone());
                return;
            }
        }
        x.writable = true;
        let show = x.prefs["version"].as_str() != Some(VERSION);
        if show {
            x.prefs["version"] = json!(VERSION);
        }
        if show || recovered {
            x.save(true);
        }
    }
    pub fn poll_experience(&mut self, tx: &mut Tx) -> bool {
        let navigated = crate::settings_nav::poll_search(self, tx, Instant::now());
        let snap = self.bridge.snapshot();
        let x = &mut self.experience;
        let mut changed = x.observe(&snap, Instant::now(), self.live_launch) || navigated;
        if x.summary.is_some() {
            tx.wake_after(Duration::from_millis(if x.reveal < 1. { 32 } else { 250 }));
        }
        if self.page == 6 && x.connected.is_some() && x.device_history_visible() {
            tx.wake_after(Duration::from_secs(1));
        }
        let key = x.setting("key");
        let enabled = self.live_launch && (1..=3).contains(&key);
        let held = enabled && shortcut(key);
        if enabled {
            tx.wake_after(Duration::from_millis(50));
        }
        if x.shortcut_key != key || x.device_changed {
            x.shortcut_key = key;
            x.wait_release = held;
            x.held = false;
            if x.ptt {
                if let Some(ai) = &mut self.ai {
                    ai.cancel_recording();
                }
            }
            x.device_changed = false;
        }
        if x.wait_release {
            x.wait_release = held;
            return changed;
        }
        if x.held != held {
            x.held = held;
            changed = true;
            crate::ai_controls::push_to_talk(self, held, enabled);
        }
        changed
    }
}

use dewpoint_rune_preview::shortcut;

pub fn chip(p: Palette, title: impl Into<String>) -> El {
    let name = title.into();
    crate::settings_nav::control_surface(
        el().role("button").label(name.clone()).focusable(true)
            .h(30.).px(10.).center().child(label(name, 12., 550., TEXT)),
        p,false,true,
    )
}
pub fn choice(
    p: Palette,
    x: &Experience,
    field: &'static str,
    title: &str,
    options: &'static [&str],
) -> El {
    row().key(format!("experience-{field}")).w_full().min_w(0.).gap(8.)
        .flex_wrap().center_y().justify_between()
        .child(label(title, 13.5, 550., TEXT).wrap().min_w(0.))
        .child(options_row(p, x, field, title, options))
}

pub(crate) fn segments() -> El {
    row().min_w(0.).center_y().flex_wrap().gap(3.)
        .padding(3.).radius(11.).fill(ca(0xffffff, 0.025))
}

pub(crate) fn segment(p: Palette, title: impl Into<String>, selected: bool) -> El {
    let title=title.into();
    let node = row().role("button").label(title.clone()).checked(selected)
        .focusable(true).h(32.).center().px(11.).gap(5.).radius(8.)
        .focus_ring(2., 1., c(p.secondary))
        .child(label(title, 13., if selected { 650. } else { 500. }, if selected { p.primary } else { TEXT }));
    let node = if selected {
        crate::glass_surface_candidate::lens(node, p)
    } else { node };
    crate::interactive_feedback(node, p.primary, true)
}

fn options_row(p: Palette, x: &Experience, field: &'static str, title: &str, options: &'static [&str]) -> El {
    let current = x.setting(field) as usize % options.len();
    let mut choices = segments();
    for (index, &value) in options.iter().enumerate() {
        choices = choices.child(segment(p,value,current == index)
            .key(format!("experience-{field}-{index}"))
            .label(format!("{title}, {value}"))
            .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                if matches!(field, "hud_order" | "hide" | "bars" | "mini" | "adaptive" | "look") {
                    s.hud_edit_preview(tx);
                }
                if s.experience.setting(field) != index as u64 {
                    s.experience.set(field, json!(index), s.live_launch);
                }
            }));
    }
    choices
}

fn line(value: impl Into<String>) -> El {
    label(value, 12., 450., MUTED).w_full().wrap()
}
fn accent_input(edit: &TextEdit, p: Palette) -> El {
    // Use the editor's actual text alignment (rather than centering the
    // container) so glyphs, selection, caret and IME share the same origin.
    crate::text_fields::single_line(edit, TextStyle::new(12., 500.))
        .key("custom-accent")
        .label("Hex accent")
        .max_len(6)
        .w(90.)
        .h(30.)
        .px(8.)
        .radius(8.)
        .align(rune::Align::Center)
        .align_y(rune::Align::Center)
        .fill(p.inset_surface())
        .color(c(TEXT))
        .on_edit_opt(move |s: &mut State| {
            Some(s.experience.accent.get_or_insert_with(|| TextEdit::new(format!("{:06X}", p.primary))))
        })
}
pub fn hud_preferences(p: Palette, s: &State, snap: &Snapshot) -> El {
    let x = &s.experience;
    col().w_full().min_w(0.).gap(12.)
        .child(panel(p).w_full().min_w(0.).padding(16.).gap(12.).key("personalization")
            .child(label("Floating HUD",16.,650.,TEXT))
            .child(label("The HUD opens while you tweak these so you can see changes live. Hide it from the top bar when done.",11.,400.,MUTED).wrap())
            .child(crate::studio::floating_controls(p,s))
            .child(crate::studio::hud_looks(p,x,snap)))
        .child(panel(p).w_full().padding(16.).child(widget_editor(p,x)))
}

pub fn theme_preferences(p:Palette,s:&State,snap:&Snapshot)->El {
    let x=&s.experience;
    let initial = TextEdit::new(format!("{:06X}", p.primary));
    let edit = x.accent.as_ref().unwrap_or(&initial);
    let mut colors = row()
        .w_full()
        .flex_wrap()
        .center_y()
        .gap(7.)
        .child(label("Accent #", 12., 500., TEXT))
        .child(accent_input(edit, p));
    if let Some(color) = u32::from_str_radix(&edit.text, 16)
        .ok()
        .filter(|_| edit.text.len() == 6)
    {
        colors = colors
            .child(el().size(22., 22.).radius(11.).fill(c(color)))
            .child(chip(p, "Apply").on_press(move |s: &mut State| {
                let x = &mut s.experience;
                x.prefs[&x.key]["accent"] = json!(color);
                x.save(s.live_launch);
            }));
    }
    colors = colors.child(chip(p, "Reset").on_press(|s: &mut State| {
        let x = &mut s.experience;
        x.accent = None;
        x.prefs[&x.key]["accent"] = Value::Null;
        x.save(s.live_launch);
    }));
    if snap.achievements.iter().any(|a| a.unlocked_at.is_some()) {
        colors = colors.child(choice(p, x, "reward", "Earned style", &["Off", "Solar"]));
    } else {
        colors = colors.child(line("Solar unlocks with your first badge").w(220.));
    }
    panel(p).w_full().padding(16.).gap(12.)
        .child(label("Custom colors", 16., 650., TEXT))
        .child(colors)
        .child(choice(p,x,"gradient","Background",&["Theme","Dusk","Glacier","Citrus"]))
        .child(choice(p,x,"ambient","Ambient effects",&["Off","On"]))
        .child(crate::settings_nav::separator())
        .child(crate::studio::presets(p,x))
        .child(crate::flow::theme_files(p,s))
}
pub fn speech_preferences(p: Palette, s: &State) -> El {
    use dewpoint_rune_preview::local_tts::{self, Provider};
    let x=&s.experience;
    let provider=Provider::Pocket;
    let mut body=col().w_full().gap(8.)
        .child(label(format!("Pocket TTS · {}",provider.voice_names()[0]),16.,650.,TEXT).key("tts-provider-pocket"))
        .child(label("Replies",16.,650.,TEXT))
        .child(row().gap(6.).flex_wrap()
            .child(choice(p,x,"voice","Style",&["Off","Minimal","Friendly","Professional","Playful"]))
            .child(choice(p,x,"length","Length",&["Normal","Short","Detailed"]))
            .child(chip(p,"Interrupt reply").on_press(|_:&mut State|{#[cfg(windows)] dewpoint_rune_preview::interrupt();})))
        .child(line("Captions work with audio off."));
    if s.live_launch {
        let status=local_tts::status_for(provider);
        body=body.child(label(status.text,12.,600.,if status.verified{p.primary}else{MUTED}).w_full().wrap().key("local-tts-status").role("status"))
            .child(line(format!("{} MiB download · Local playback",provider.download_bytes().div_ceil(1024*1024))));
        if status.installing {
            body=body.child(chip(p,"Cancel voice install").key("local-tts-cancel").on_press(|_:&mut State|local_tts::cancel_install()));
        } else {
            body=body.child(chip(p,if status.present{format!("Verify / repair {} voice",provider.name())}else{format!("Install {} voice",provider.name())}).key("local-tts-install").on_press(move |s:&mut State|{
                if s.live_launch && let Err(error)=local_tts::request_install_for(provider){s.experience.note=error;}
            }));
        }
    } else {body=body.child(line("Voice installation requires the live app."));}
    body.child(crate::settings_nav::separator()).child(label("Practice",16.,650.,TEXT)).child(choice(p,x,"key","Hold to record",&["Off","Ctrl+Shift+F8","Ctrl+Shift+F9","Ctrl+Shift+F10"]))
        .child(line("Stop Hands-Free first. Hold up to 8s to practice without running commands."))
}
pub fn health_panel(p: Palette, x: &Experience, snap: &Snapshot) -> El {
    let mut card = col()
        .w_full()
        .gap(8.)
        .child(line(x.health(snap)))
        .child(crate::monitor::panel(p, x, snap));
    for entry in &x.drops {
        card = card.child(line(entry));
    }
    card
}

fn widget_editor(p: Palette, x: &Experience) -> El {
    let mut area=col().w_full().min_w(0.).gap(10.).child(label("HUD widgets",16.,650.,TEXT));
    use crate::appearance_controls::PreferenceRange;
    area = area.child(PreferenceRange::TEMP.slider(p,x,"widget-temp","Temperature size"," px"))
        .child(PreferenceRange::SCORE.slider(p,x,"widget-score","Score size","%"));
    area.child(
        row().w_full().min_w(0.).flex_wrap()
            .gap(8.)
            .child(choice(
                p,
                x,
                "hud_order",
                "Order",
                &["Temp first", "Score first"],
            ))
            .child(choice(p, x, "hide", "Score", &["Visible", "Hidden"]))
            .child(choice(p, x, "bars", "Breakdown", &["Visible", "Hidden"])),
    )
}

pub fn ambient(p: Palette, s: &State, snap: &Snapshot) -> El {
    let atmosphere = s.experience.setting("atmosphere").min(200) as u8;
    let wallpaper = crate::background::wallpaper(p, atmosphere);
    if s.experience.setting("ambient") != 1 || s.experience.setting("a11y_motion") == 1 {
        return wallpaper;
    }
    // Idle ambient effects keep the same decorative composition but do not
    // continuously invalidate the backdrop beneath every glass panel. Only a
    // fresh active temperature session admits the decorative animation.
    let hot = snap.connection.status == dewpoint_core::snapshot::ConnStatus::Connected
        && snap.device.is_some() && snap.carta.is_none() && !snap.live.stale
        && (snap.live.heating || snap.live.state.is_heating());
    let light = |color| crate::palette::limit_luminance(color, crate::background::MAX_WALLPAPER_LUMINANCE);
    let mut stars=el().key("ambient-stars").absolute(0.,0.).w_full().h_full().a11y_hidden();
    for i in 0..24{
        let size=2.+(i%4) as f32;
        let star=el().absolute(((i*283)%1536) as f32,((i*157)%925) as f32).size(size,size).radius(size/2.).fill(ca(light(if hot{0xffbc80}else{p.secondary}),0.55));
        stars=stars.child(if hot {star.looping(rune::LoopSpec::opacity(2.5+(i%6) as f64,i as f64*0.11,0.05,0.9).fps(24.))}
            else {star.opacity(0.25+(i%6) as f32*0.1)});
    }
    let wash=el().key("ambient-wash").absolute(0., 0.).w_full().h_full()
        .gradient(
            ca(light(if hot { 0xff7438 } else { p.primary }), 0.18 * atmosphere as f32 / 100.),
            ca(light(p.secondary), 0.03 * atmosphere as f32 / 100.));
    el().absolute(0., 0.)
        .w_full()
        .h_full()
        .child(wallpaper).child(stars)
        .child(if hot {wash.looping(rune::LoopSpec::opacity(3.,0.,0.2,1.).fps(24.))} else {wash.opacity(0.6)})
}
pub fn spoken(style: u64, answer: &str) -> Option<String> {
    let prefix = match style {
        1 => "",
        2 => "Here you go. ",
        3 => "Device report. ",
        4 => "Quick check! ",
        _ => return None,
    };
    if answer.len() > 180 || answer.chars().any(char::is_control) {
        return None;
    }
    // Give the phonemizer a short, ordinary sentence, not UI punctuation or
    // a repeated catchphrase. The source answer remains unchanged in captions.
    if let Some(percent) = answer.strip_prefix("Battery: ").and_then(|v| v.strip_suffix("%.")).and_then(|v| v.parse::<u16>().ok()).filter(|v| *v <= 100) {
        let value = spoken_number(percent);
        return Some(match style {
            1 => format!("{value} percent battery."),
            2 | 4 => format!("You're at {value} percent battery."),
            _ => format!("Battery is at {value} percent."),
        });
    }
    if let Some(temp) = answer.strip_prefix("Current temperature: ").and_then(|v| v.strip_suffix(" F.")).and_then(|v| v.parse::<i16>().ok()).filter(|v| (-999..=999).contains(v)) {
        let value = if temp < 0 { format!("minus {}", spoken_number(temp.unsigned_abs())) } else { spoken_number(temp as u16) };
        return Some(match style {
            1 => format!("{value} degrees Fahrenheit."),
            2 | 4 => format!("It's at {value} degrees Fahrenheit."),
            _ => format!("Current temperature is {value} degrees Fahrenheit."),
        });
    }
    if ![
        "Battery: ",
        "Current temperature: ",
        "No device connected.",
        "Device readings are stale.",
        "Current device readings are unavailable.",
        "No CARTA connected.",
        "Best in the last seven days: ",
        "Latest session: ",
        "No scored sessions in that period.",
        "Ask for your best session first.",
        "That was ",
    ]
    .iter()
    .any(|s| answer.starts_with(s))
    {
        return None;
    }
    Some(format!("{prefix}{answer}"))
}

fn spoken_number(value: u16) -> String {
    const SMALL: [&str;20] = ["zero","one","two","three","four","five","six","seven","eight","nine","ten","eleven","twelve","thirteen","fourteen","fifteen","sixteen","seventeen","eighteen","nineteen"];
    const TENS: [&str;10] = ["","","twenty","thirty","forty","fifty","sixty","seventy","eighty","ninety"];
    match value {
        0..=19 => SMALL[value as usize].into(),
        20..=99 if value % 10 == 0 => TENS[(value / 10) as usize].into(),
        20..=99 => format!("{}-{}", TENS[(value / 10) as usize], SMALL[(value % 10) as usize]),
        100..=999 if value % 100 == 0 => format!("{} hundred", SMALL[(value / 100) as usize]),
        100..=999 => format!("{} hundred {}", SMALL[(value / 100) as usize], spoken_number(value % 100)),
        _ => value.to_string(),
    }
}
use dewpoint_core::{session::SessionRecord, snapshot::SessionSummary};
pub fn recap(rows: &[SessionSummary], now: chrono::DateTime<chrono::Utc>) -> String {
    let recent = rows.iter().filter(|r| chrono::DateTime::parse_from_rfc3339(&r.started_at)
        .is_ok_and(|d| d <= now && d > now - chrono::Duration::days(7))).collect::<Vec<_>>();
    let grades = recent.iter().filter_map(|r| crate::intelligence::thermal_grade(r.scoring_version, r.measurement)).collect::<Vec<_>>();
    let legacy = recent.iter().filter(|r| r.scoring_version < 3 && r.grade != "-").count();
    let mut out = format!("7 days · {} saved", recent.len());
    if grades.is_empty() {
        out.push_str(" · Device thermal grade unavailable");
    } else {
        out.push_str(&format!(" · Thermal avg ({}) {:.1}/100", grades.len(), grades.iter().map(|g| g.total).sum::<f64>() / grades.len() as f64));
    }
    if legacy > 0 { out.push_str(&format!(" · {legacy} legacy excluded")); }
    out
}
pub fn comparison(rows: &[SessionSummary], r: &SessionRecord) -> String {
    if r.score.as_ref().is_some_and(|sc|sc.scoring_version>=3) {
        return "Measured telemetry only; no legacy points comparison.".into();
    }
    let version=r.score.as_ref().map_or(0,|sc|sc.scoring_version);
    let peers: Vec<_> = rows.iter().filter(|x| x.id != r.id && x.scoring_version==version && x.grade != "-" && x.total.is_finite()).collect();
    let same: Vec<_> = peers.iter().copied().filter(|x| x.family == r.family && x.kind == r.kind).collect();
    let (chosen, label) = if same.len() >= 2 { (same, "same family and session type") } else { (peers, "all scored sessions") };
    let n = chosen.len();
    if n == 0 {
        return "First score · No comparison yet".into();
    }
    let sum: f64 = chosen.iter().map(|x| x.total).sum();
    let best = chosen.iter().map(|x| x.total).fold(f64::NEG_INFINITY, f64::max);
    let avg = sum / n as f64;
    format!(
        "Personal baseline ({label}, {n} sessions) · Best {best:.1} ({:+.1}) · Average {avg:.1} ({:+.1})",
        r.total() - best,
        r.total() - avg
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preference_normalization_preserves_nonempty_scopes_and_rejects_corruption() {
        let retained = json!({"appearance":{"accent":42},"unknown_field":null,"service":17});
        let mut prefs = json!({"version":"1.6.3","default":null,"device:fixture":retained,"unknown_scope":null});
        assert_eq!(normalize_preferences(&mut prefs), Ok(true));
        assert_eq!(prefs["default"], json!({}));
        assert_eq!(prefs["unknown_scope"], json!({}));
        assert_eq!(prefs["device:fixture"], retained);
        assert_eq!(prefs["version"], "1.6.3");
        assert_eq!(normalize_preferences(&mut prefs), Ok(false));
        for invalid in [json!(null),json!([]),json!({"default":null,"device:broken":42})] {
            let mut value = invalid.clone();
            assert!(normalize_preferences(&mut value).is_err());
            assert_eq!(value, invalid, "no partial normalization of malformed data");
        }
    }

    #[test]
    fn recovered_preferences_survive_real_load_save_and_relaunch() {
        const VAR: &str = "DEWPOINT_EXPERIENCE_RECOVERY_FIXTURE";
        if let Some(dir) = std::env::var_os(VAR) {
            assert_eq!(dewpoint_core::store::data_dir(), std::path::PathBuf::from(dir));
            let file = super::path();
            let original = json!({"version":VERSION,"default":null,"device:fixture":{"service":13,"unknown":"retain"}});
            fs::write(&file, original.to_string()).unwrap();
            let mut state = State::default();
            state.load_experience();
            assert!(state.experience.writable);
            assert!(state.experience.note.is_empty());
            assert_eq!(state.experience.prefs["default"], json!({}));
            let migrated: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(migrated["default"], json!({}), "same-version legacy file repaired immediately");
            state.experience.set("coach", json!(1), true);
            let mut snap = Snapshot::default();
            snap.device = Some(dewpoint_core::snapshot::DeviceInfo { serial: "fixture".into(), ..Default::default() });
            state.experience.observe(&snap, Instant::now(), true);
            state.experience.set("service", json!(14), true);
            snap.device = Some(dewpoint_core::snapshot::DeviceInfo { serial: "fresh-fixture".into(), ..Default::default() });
            state.experience.observe(&snap, Instant::now(), true);
            assert!(state.experience.prefs["device:fresh-fixture"].is_object());
            // Guard the write boundary independently of observe's empty-scope
            // behavior, including a future caller accidentally creating null.
            state.experience.prefs["legacy-placeholder"] = Value::Null;
            state.experience.persist().unwrap();
            let mut relaunched = State::default();
            relaunched.load_experience();
            assert!(relaunched.experience.writable);
            assert_eq!(relaunched.experience.prefs["default"]["coach"], 1);
            assert_eq!(relaunched.experience.prefs["device:fixture"]["service"], 14);
            assert_eq!(relaunched.experience.prefs["device:fixture"]["unknown"], "retain");
            assert_eq!(relaunched.experience.prefs["legacy-placeholder"], json!({}));

            // Exercise the same Settings button as the real dashboard using a
            // synthetic connected snapshot, local storage, and no service host.
            let mut care_snap = Snapshot::default();
            care_snap.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
            care_snap.device = Some(dewpoint_core::snapshot::DeviceInfo {
                serial: "fixture".into(), dabs_total: 50, ..Default::default()
            });
            let care_view = |s: &State, _: &mut rune::Cx<State>| {
                crate::flow::care_action(crate::THEMES[0], &s.experience, &s.bridge.snapshot(), "chamber-confirm")
            };
            relaunched.bridge = crate::ui_backend::UiBackend::preview_with_snapshot(care_snap.clone());
            relaunched.experience.observe(&care_snap, Instant::now(), false);
            relaunched.page = 6;
            relaunched.live_launch = true;
            let mut runtime = rune::Runtime::new(relaunched, care_view, (400., 180.), rune::Env::new(true, 1.));
            runtime.frame(0.);
            let (x,y) = runtime.find("chamber-confirm").unwrap();
            runtime.pointer_down(x,y); runtime.pointer_up(x,y); runtime.frame(0.1);
            assert_eq!(runtime.state.experience.prefs["device:fixture"]["service"],50);
            assert!(runtime.state.experience.note.starts_with("Clean logged"));
            let cleaned: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            assert_eq!(cleaned["device:fixture"]["service"], 50);
            assert_eq!(cleaned["device:fixture"]["service_log"].as_array().unwrap().len(),1);
            assert_eq!(runtime.state.bridge.pending_count(),0);

            // Temporarily block the isolated writer to prove a real write
            // error is cleared only after an actual subsequent successful save.
            let tmp = file.with_extension("tmp");
            fs::create_dir(&tmp).unwrap();
            runtime.state.experience.set("coach", json!(0), true);
            assert!(runtime.state.experience.note.starts_with("Could not save preferences:"));
            fs::remove_dir(&tmp).unwrap();
            runtime.state.experience.set("coach", json!(1), true);
            assert!(runtime.state.experience.note.is_empty());

            let invalid = b"{\"version\":\"1.6.3\",\"default\":null,\"bad\":42}";
            fs::write(&file, invalid).unwrap();
            let mut broken = State::default();
            broken.load_experience();
            assert!(!broken.experience.writable);
            assert_eq!(broken.experience.key, "default");
            broken.experience.set("coach", json!(1), true);
            assert_eq!(fs::read(&file).unwrap(), invalid);
            broken.bridge = crate::ui_backend::UiBackend::preview_with_snapshot(care_snap.clone());
            broken.experience.observe(&care_snap, Instant::now(), false);
            broken.page = 6;
            broken.live_launch = true;
            let mut runtime = rune::Runtime::new(broken, care_view, (400., 180.), rune::Env::new(true, 1.));
            runtime.frame(0.);
            let (x,y) = runtime.find("chamber-confirm").unwrap();
            runtime.pointer_down(x,y); runtime.pointer_up(x,y); runtime.frame(0.1);
            assert!(runtime.state.experience.note.contains("existing file has not been overwritten"));
            assert_eq!(runtime.state.action_note.as_deref(), Some(runtime.state.experience.note.as_str()));
            assert!(runtime.state.experience.profile()["service"].is_null());
            assert_eq!(runtime.state.bridge.pending_count(),0);
            assert_eq!(fs::read(&file).unwrap(), invalid);
            return;
        }
        let dir = std::env::temp_dir().join(format!("dewpoint-preferences-recovery-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "experience::tests::recovered_preferences_survive_real_load_save_and_relaunch"])
            .env(VAR, &dir).env("DEWPOINT_DATA_DIR", &dir).output().unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert!(result.status.success(), "{}{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
    }
    #[test]
    fn recap_and_result_timing() {
        let mut s = crate::scored_result_fixture::scored_result_fixture(Snapshot::default());
        let r = s.last_result.as_mut().unwrap();
        let now = chrono::Utc::now();
        r.started_at = now.to_rfc3339();
        r.trace.push(dewpoint_core::scoring::TracePoint {
            t: 1.,
            target_f: 500.,
            actual_f: 480.,
        });
        let mut other = SessionSummary::from(&*r);
        other.id = "other".into();
        other.total = 78.4;
        other.started_at = (now - chrono::Duration::days(8)).to_rfc3339();
        let rows = [SessionSummary::from(&*r), other];
        assert!(recap(&rows, now).contains("1 legacy excluded"));
        let mut current = rows[0].clone();
        current.scoring_version = 3;
        current.grade = "-".into();
        current.measurement = Some(dewpoint_core::scoring::MeasuredSessionQuality { thermal_grade: Some(dewpoint_core::scoring::ThermalGrade { total: 96., grade: dewpoint_core::scoring::ThermalLetterGrade::S }), ..Default::default() });
        let mixed = recap(&[rows[0].clone(),current.clone()], now);
        assert!(mixed.contains("Thermal avg (1) 96.0/100"));
        assert!(mixed.contains("1 legacy excluded"));
        current.measurement = None;
        assert!(recap(&[current], now).contains("Device thermal grade unavailable"));
        assert!(comparison(&rows, r).contains("+20.0"));
        let t = Instant::now();
        let mut x = Experience::default();
        x.observe(&s, t, false);
        assert_eq!(x.reveal, 0.);
        x.observe(&s, t + Duration::from_millis(325), false);
        assert_eq!(x.reveal, 0.5);
        x.observe(&s, t + Duration::from_secs(7), false);
        assert!(x.summary.is_none() && x.reveal == 1.);
    }
    #[test]
    fn practice_status_and_personalization() {
        assert!(
            dewpoint_voice::practice("Puffco start a dab", "puffco").contains("Nothing executed")
        );
        assert!(dewpoint_voice::practice("start a dab", "puffco").contains("Missing wake"));
        for i in 1..=4 {
            assert!(spoken(i, "Battery: 42%.").unwrap().contains("forty-two percent"));
        }
        assert_eq!(spoken(2, "Battery: 75%."),Some("You're at seventy-five percent battery.".into()));
        assert_eq!(spoken(1, "Current temperature: 72 F."),Some("seventy-two degrees Fahrenheit.".into()));
        assert_eq!(spoken(3, "Current temperature: -5 F."),Some("Current temperature is minus five degrees Fahrenheit.".into()));
        assert_eq!(spoken_number(505),"five hundred five");
        assert_eq!(spoken_number(100),"one hundred");
        assert!(spoken(0, "Battery: 42%.").is_none());
        assert!(spoken(2, "Start session").is_none());
        assert!(spoken(3, "Best in the last seven days: 92.1 points, grade S.").unwrap().starts_with("Device report."));
        assert!(spoken(3, "That was Morning Dab at 480 F.").is_some());
        assert!(spoken(3, "Best in the last seven days: bad\u{7}").is_none());
        let mut x = Experience::default();
        x.key = "device:A".into();
        x.set("voice", json!(1), false);
        x.prefs["device:A"]["accent"] = json!(0x123456);
        assert_eq!(
            x.palette(crate::THEMES[0], &Snapshot::default()).primary,
            0x123456
        );
        x.key = "device:B".into();
        assert_eq!(x.setting("voice"), 0);
        x.key = "device:A".into();
        assert_eq!(x.setting("voice"), 1);
    }
    #[test]
    fn legacy_speech_preferences_leave_only_pocket_available() {
        let mut s=State::default();
        s.experience.prefs["default"]["tts_provider"]=json!("retired");
        let mut rt=rune::Runtime::new(s, |state,_| speech_preferences(crate::THEMES[0],state), (700.,600.),rune::Env::new(true,1.));
        rt.frame(0.);
        assert!(rt.find("tts-provider-pocket").is_some());
        assert_eq!(rt.elements().iter().filter(|el|el.key.as_deref().is_some_and(|key|key.starts_with("tts-provider-"))).count(),1);
    }
    #[test]
    fn atmosphere_defaults_bounds_and_keeps_readable_palette_colors() {
        let mut x = Experience::default();
        x.key = "default".into();
        let theme = crate::THEMES[0];
        assert_eq!(x.setting("atmosphere"), 100);
        x.prefs["default"]["atmosphere"] = json!(0);
        let low = x.palette(theme, &Snapshot::default());
        x.prefs["default"]["atmosphere"] = json!(200);
        let high = x.palette(theme, &Snapshot::default());
        assert_eq!((low.atmosphere, high.atmosphere), (0, 200));
        assert_eq!((low.base, low.bottom, low.primary), (high.base, high.bottom, high.primary));
        x.prefs["default"]["atmosphere"] = json!(201);
        assert_eq!(x.setting("atmosphere"), 100);
    }
    #[test]
    fn diagnostics_and_earned_palette_follow_the_device() {
        use dewpoint_core::snapshot::{ConnStatus, DeviceInfo};
        let mut x = Experience::default();
        let mut s = Snapshot::default();
        s.device = Some(DeviceInfo {
            serial: "sample".into(),
            fw: "test-fw".into(),
            ..Default::default()
        });
        s.connection.status = ConnStatus::Connected;
        s.live.updated_ms = 1;
        s.live.stale = false;
        s.live.battery_pct = 55.;
        x.observe(&s, Instant::now(), false);
        s.live.battery_pct = 18.;
        let message = x.health(&s);
        assert!(
            message.contains("-37")
                && message.contains("test-fw")
                && message.contains("Charge soon")
        );
        x.set("reward", json!(1), false);
        assert_eq!(
            x.palette(crate::THEMES[0], &s).primary,
            crate::THEMES[0].primary
        );
        s.achievements =
            crate::scored_result_fixture::scored_result_fixture(Snapshot::default()).celebrations;
        s.achievements[0].unlocked_at = Some("now".into());
        assert_eq!(x.palette(crate::THEMES[0], &s).primary, 0xffdb87);
        s.device = None;
        s.connection.detail = "link lost".into();
        x.observe(&s, Instant::now(), false);
        assert!(x.drops[0].contains("link lost"));
        assert_eq!(x.setting("reward"), 0);
    }
    #[test]
    fn accent_field_centers_the_actual_editor_and_remains_editable() {
        let palette=crate::THEMES[0];
        let edit=TextEdit::new("D3F57C");
        let node=accent_input(&edit,palette);
        let spec=node.text.as_ref().expect("actual Rune text editor");
        assert_eq!(spec.align,rune::Align::Center);
        assert_eq!(spec.cold.align_y,rune::Align::Center);
        for dpi in [1.,1.25] {
            let mut state=State::default();
            state.experience.accent=Some(edit.clone());
            let mut rt=rune::Runtime::new(state,|s:&State,_:&mut rune::Cx<State>| {
                accent_input(s.experience.accent.as_ref().unwrap(),crate::THEMES[0])
            },(160.,72.),rune::Env::new(true,dpi));
            rt.frame(0.);
            let (x,y)=rt.find("custom-accent").expect("accent editor");
            rt.pointer_down(x,y); rt.pointer_up(x,y);
            rt.key(rune::KeyEvent{key:rune::Key::Command('a'),mods:rune::Mods{cmd:true,..Default::default()}});
            rt.key(rune::KeyEvent{key:rune::Key::Text("A1B2C3".into()),mods:Default::default()});
            rt.frame(0.2);
            assert_eq!(rt.state.experience.accent.as_ref().unwrap().text,"A1B2C3");
            assert!(rt.state.experience.profile()["accent"].is_null());
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
    #[test]
    fn search_opens_matching_personalization() {
        let mut state = State::default();
        state.page(6);
        state.experience.search = Some(TextEdit::new("accent"));
        let mut rt =
            rune::Runtime::new(state, crate::view, (1080., 700.), rune::Env::new(true, 1.));
        rt.frame(0.);
        let (x, y) = rt.find("search-personalization").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        assert_eq!(rt.state.page,7);
        assert!(rt.find("custom-accent").is_some());
        assert!(rt.find("search-section-voice").is_none());
    }
    #[test]
    fn settings_tools_show_one_task_without_dispatching() {
        for size in [(1080.,700.),(1440.,900.)] {
            let mut state=State::default();
            state.page(6);
            let saved = json!({"Steady temperature":true});
            state.experience.prefs["challenge_rewards"] = saved.clone();
            let mut rt=rune::Runtime::new(state,crate::view,size,rune::Env::new(true,1.));
            rt.frame(0.);
            assert!(rt.find("flow-panel").is_none());
            for (i,key) in [(0,"flow-accessibility"),(1,"flow-cloud-lab"),(4,"flow-device-care"),(5,"flow-backup")]{
                let (x,y)=rt.find(&format!("tools-{i}")).unwrap();
                rt.pointer_down(x,y);
                rt.pointer_up(x,y);
                rt.frame((i+1) as f64);
                assert_eq!(rt.state.experience.section,Some(i));
                assert!(rt.elements().iter().any(|e|!e.exiting && e.key.as_deref()==Some(key)),"{key}");
                assert!(rt.find("tools-2").is_none() && rt.find("tools-3").is_none());
                assert_eq!(rt.state.experience.prefs["challenge_rewards"],saved);
                assert_eq!(rt.state.bridge.pending_count(),0);
            }
        }
    }
    #[test]
    fn open_personalization_and_change_hud() {
        let mut state = State::default();
        state.page(6);
        let mut rt =
            rune::Runtime::new(state, crate::view, (1440., 900.), rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("experience-expand").is_none());
        rt.click("settings-search");
        rt.ime(rune::Ime::Commit("personalization".into()));
        rt.frame(0.1);
        let (x, y) = rt.find("search-personalization").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        assert!(rt.find("widget-temp").is_some());
        assert!(rt.find("hud-window-Compact").is_some());
        assert!(!rt.state.hud_lifecycle.wants_open());
        rt.click("hud-window-Compact");
        rt.frame(0.2);
        assert_eq!(rt.state.experience.setting("mini"), 1);
        assert_eq!(rt.state.experience.setting("adaptive"), 0);
        assert!(rt.state.hud_lifecycle.wants_open(), "HUD window edits preview the HUD live");
        rt.click("hud-window-Full");
        rt.frame(0.4);
        assert_eq!(rt.state.experience.setting("mini"), 0);
        assert_eq!(rt.state.experience.setting("adaptive"), 0);
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
