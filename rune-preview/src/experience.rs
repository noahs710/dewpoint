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
    pub(crate) atmosphere_drag_start: Option<u64>,
    pub(crate) inline_preference_drag: Option<(String, &'static str, Value)>,
    pub moving_card: Option<usize>,
    pub(crate) dashboard_drag: Option<crate::bound_pages::dashboard::ModuleDrag>,
    pub(crate) dashboard_module_rects: [Option<[f32; 4]>;4],
    pub section: Option<usize>,
    pub lab: crate::intelligence::Lab,
    pub(crate) break_reminder: Option<(String,Instant,bool)>,
    pub(crate) coach: crate::flow::Coach,
    pub(crate) last_coach: Option<(String, Instant)>,
    pub(crate) collection_search: Option<TextEdit>,
    pub(crate) share_ready: Option<String>,
    pub(crate) correction_preview: Option<crate::flow::CorrectionPreview>,
    pub(crate) pending_recipe: Option<crate::flow::RecipePreview>,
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

impl Experience {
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
    pub fn tts_provider(&self, live: bool) -> dewpoint_rune_preview::local_tts::Provider {
        use dewpoint_rune_preview::local_tts::{Provider, provider_from_preference};
        let saved = self.prefs["default"]["tts_provider"].as_str();
        match saved {
            Some("pocket") => Provider::Pocket,
            Some("kokoro") => Provider::Kokoro,
            _ if !live => Provider::Pocket,
            _ => provider_from_preference(saved),
        }
    }
    pub fn tts_speaker(&self, live: bool) -> u64 {
        use dewpoint_rune_preview::local_tts::Provider;
        match self.tts_provider(live) {
            Provider::Pocket => 0,
            Provider::Kokoro => self.setting("speaker"),
        }
    }
    fn choose_tts(&mut self, provider: dewpoint_rune_preview::local_tts::Provider, live: bool) {
        use dewpoint_rune_preview::local_tts::Provider;
        self.prefs["default"]["tts_provider"] = json!(match provider {
            Provider::Pocket => "pocket",
            Provider::Kokoro => "kokoro",
        });
        if live { dewpoint_rune_preview::local_tts::interrupt(); }
        self.save(live);
    }
    pub fn setting(&self, name: &str) -> u64 {
        if name=="mini" && self.routine_mini_set{return 1;}
        if name == "atmosphere" {
            return self.layout_value(name).as_u64().filter(|v| *v <= 200).unwrap_or(100);
        }
        self.layout_value(name).as_u64().unwrap_or_default()
    }
    pub(crate) fn persist(&self) -> Result<(), String> {
        if !self.writable {
            return Err("Preferences are read only. Changes are in memory only.".into());
        }
        let file = path();
        let tmp = file.with_extension("tmp");
        let dir = file.parent().ok_or("Preferences folder is unavailable.")?;
        fs::create_dir_all(dir)
            .and_then(|_| fs::write(&tmp, self.prefs.to_string()))
            .and_then(|_| fs::rename(tmp, file))
            .map_err(|e| format!("Could not save preferences: {e}"))
    }
    pub(crate) fn save(&mut self, live: bool) {
        if live && let Err(message) = self.persist() {
            self.note = message;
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
            self.pending_recipe=None;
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
        match fs::read(path()) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(v)
                    if v.is_object()
                        && v.as_object()
                            .unwrap()
                            .iter()
                            .all(|(k, v)| k == "version" || v.is_object()) =>
                {
                    x.prefs = v
                }
                _ => {
                    x.note = "Invalid experience preferences".into();
                    return;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                x.note = e.to_string();
                return;
            }
        }
        x.writable = true;
        x.key = "default".into();
        let show = x.prefs["version"].as_str() != Some(VERSION);
        if show {
            x.prefs["version"] = json!(VERSION);
            x.save(true);
        }
    }
    pub fn poll_experience(&mut self, tx: &mut Tx) -> bool {
        let snap = self.bridge.snapshot();
        let x = &mut self.experience;
        let mut changed = x.observe(&snap, Instant::now(), self.live_launch);
        if x.summary.is_some() {
            tx.wake_after(Duration::from_millis(if x.reveal < 1. { 32 } else { 250 }));
        }
        if self.page == 6 && x.connected.is_some() {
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

fn options_row(p: Palette, x: &Experience, field: &'static str, title: &str, options: &'static [&str]) -> El {
    let current = x.setting(field) as usize % options.len();
    let mut choices = row().min_w(0.).center_y().flex_wrap().gap(3.)
        .padding(3.).radius(11.).fill(ca(0x000000, 0.19));
    for (index, &value) in options.iter().enumerate() {
        let selected = current == index;
        let option = row()
            .key(format!("experience-{field}-{index}"))
            .role("button")
            .label(format!("{title}, {value}"))
            .checked(selected)
            .focusable(true)
            .h(32.).center().px(11.).gap(5.).radius(8.)
            .focus_ring(2., 1., c(p.secondary))
            .child(label(value, 13., if selected { 650. } else { 500. }, if selected { p.primary } else { TEXT }));
        let option = if selected {
            option.fill(ca(p.primary, 0.13)).border(1., ca(p.primary, 0.48))
        } else {
            option
        };
        choices = choices.child(crate::interactive_feedback(option, p.primary, true)
            .on_press(move |s: &mut State| {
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
        .fill(ca(p.base, 0.6))
        .color(c(TEXT))
        .on_edit_opt(move |s: &mut State| {
            Some(s.experience.accent.get_or_insert_with(|| TextEdit::new(format!("{:06X}", p.primary))))
        })
}
pub fn personalize(p: Palette, s: &State, snap: &Snapshot) -> El {
    let x = &s.experience;
    let card = panel(p).w_full().min_w(0.).padding(18.).gap(12.).key("personalization")
        .child(row().w_full().center_y().justify_between().flex_wrap().gap(8.)
            .child(label("Layout", 16., 650., TEXT))
            .child(crate::layout_editor::enter(p, "settings-edit-layout")))
        .child(choice(p, x, "adaptive", "HUD layout", &["Standard", "Adaptive"]))
        .child(choice(p, x, "ambient", "Ambient effects", &["Off", "On"]))
        .child(crate::studio::floating_controls(p, s));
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
    col().w_full().min_w(0.).gap(12.)
        .child(card)
        .child(panel(p).w_full().padding(18.).child(widget_editor(p, x)))
        .child(panel(p).w_full().padding(18.).gap(12.)
            .child(label("Colors and presets", 16., 650., TEXT))
            .child(colors)
            .child(crate::studio::presets(p, x, snap)))
}
pub fn speech_preferences(p: Palette, s: &State) -> El {
    use dewpoint_rune_preview::local_tts::{self, Provider};
    let x=&s.experience;
    let provider=x.tts_provider(s.live_launch);
    let mut body=col().w_full().gap(8.)
        .child(label("Voice engine",16.,650.,TEXT))
        .child(row().gap(3.).flex_wrap().padding(3.).radius(9.).fill(ca(0x000000,0.18))
            .child(crate::settings_nav::selection_face(chip(p,"Pocket").key("tts-provider-pocket").checked(provider==Provider::Pocket),p,provider==Provider::Pocket).on_press(|s:&mut State|s.experience.choose_tts(Provider::Pocket,s.live_launch)))
            .child(crate::settings_nav::selection_face(chip(p,"Kokoro").key("tts-provider-kokoro").checked(provider==Provider::Kokoro),p,provider==Provider::Kokoro).on_press(|s:&mut State|s.experience.choose_tts(Provider::Kokoro,s.live_launch))))
        .child(crate::settings_nav::separator())
        .child(label("Replies",16.,650.,TEXT))
        .child(row().gap(6.).flex_wrap()
            .child(choice(p,x,"voice","Style",&["Off","Minimal","Friendly","Professional","Playful"]))
            .child(choice(p,x,"length","Length",&["Normal","Short","Detailed"]))
            .child(chip(p,"Interrupt reply").on_press(|_:&mut State|{#[cfg(windows)] dewpoint_rune_preview::interrupt();})))
        .child(line("Captions work with audio off."));
    body=if provider==Provider::Kokoro {body.child(choice(p,x,"speaker","Kokoro voice",provider.voice_names()))} else {body.child(line(format!("Pocket voice: {}",provider.voice_names()[0])))};
    if s.live_launch {
        let status=local_tts::status_for(provider);
        body=body.child(label(status.text,12.,600.,if status.verified{p.primary}else{MUTED}).w_full().wrap().key("local-tts-status").role("status"))
            .child(line(format!("{} MiB download · Local playback",provider.download_bytes().div_ceil(1024*1024))));
        if status.installing {
            body=body.child(chip(p,"Cancel voice install").key("local-tts-cancel").on_press(|_:&mut State|local_tts::cancel_install()));
        } else {
            body=body.child(chip(p,if status.present{format!("Verify / repair {} voice",provider.name())}else{format!("Install {} voice",provider.name())}).key("local-tts-install").on_press(move |s:&mut State|{
                if s.live_launch && s.experience.tts_provider(true)==provider && let Err(error)=local_tts::request_install_for(provider){s.experience.note=error;}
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
    for (field, title) in [("temp", "Temperature"), ("score", "Score")] {
        let size = x.setting(field).min(2);
        let width = [0.67, 0.34, 1.0][size as usize];
        area = area.child(
            row().w_full().min_w(0.).flex_wrap()
                .gap(8.)
                .center_y()
                .child(label(title, 13.5, 550., TEXT).w(100.))
                .child(
                    el().w(180.)
                        .h(22.)
                        .radius(9.)
                        .fill(ca(p.tint, 0.12))
                        .key(format!("widget-{field}"))
                        .label(title)
                        .child(
                            el().w(180. * width)
                                .h(22.)
                                .radius(9.)
                                .fill(ca(p.primary, 0.55)),
                        )
                        .on_drag(move |s: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
                            let value = (d.w > 0. && d.x.is_finite()).then(|| json!(if d.x < d.w / 3. { 1 } else if d.x > d.w * 0.67 { 2 } else { 0 }));
                            s.experience.inline_preference_gesture(field,d.phase,d.cancelled(),value,s.live_launch);
                            tx.instant();
                        }),
                )
                .child(el().grow(1.))
                .child(options_row(p, x, field, &format!("{title} size"), &["Medium", "Small", "Large"])),
        );
    }
    area.child(
        row().w_full().min_w(0.).flex_wrap()
            .gap(8.)
            .child(choice(
                p,
                x,
                "order",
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
    let hot = snap.live.heating && !snap.live.stale;
    let mut stars=el().absolute(0.,0.).w_full().h_full().a11y_hidden();
    for i in 0..24{
        let size=2.+(i%4) as f32;
        stars=stars.child(el().absolute(((i*283)%1536) as f32,((i*157)%925) as f32).size(size,size).radius(size/2.).fill(ca(if hot{0xffbc80}else{p.secondary},0.55)).looping(rune::LoopSpec::opacity(2.5+(i%6) as f64,i as f64*0.11,0.05,0.9)));
    }
    el().absolute(0., 0.)
        .w_full()
        .h_full()
        .child(wallpaper).child(stars)
        .child(
            el().absolute(0., 0.)
                .w_full()
                .h_full()
                .gradient(
                    ca(if hot { 0xff7438 } else { p.primary }, 0.18 * atmosphere as f32 / 100.),
                    ca(p.secondary, 0.03 * atmosphere as f32 / 100.),
                )
                .looping(rune::LoopSpec::opacity(
                    if hot { 3. } else { 8. },
                    0.,
                    0.2,
                    1.,
                )),
        )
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
fn report(r: &SessionRecord) -> String {
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let end = r.trace.iter().map(|p| p.t).fold(1., f64::max);
    let points = |target: bool| {
        r.trace
            .iter()
            .map(|p| {
                let v = if target { p.target_f } else { p.actual_f };
                format!("{:.1},{:.1}", p.t / end * 800., 250. - v / 650. * 250.)
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let tags = r
        .tags()
        .iter()
        .map(|t| format!("<span>{}</span>", escape(crate::intelligence::display_score_tag(t))))
        .collect::<String>();
    format!(
        r##"<!doctype html><meta charset=utf-8><meta name=viewport content="width=device-width"><title>Dewpoint session</title>
<style>body{{background:#09111d;color:#eef6ff;font:16px system-ui;margin:6vw auto;max-width:860px}}main{{padding:5%;border:1px solid #36516a;border-radius:26px;background:linear-gradient(145deg,#19354a,#111526)}}b{{color:#79ebdd;font-size:3em}}span{{display:inline-block;background:#31465d;padding:7px 14px;margin:4px;border-radius:20px}}svg{{background:#0a1525;border-radius:16px;margin:22px 0;width:100%}}</style>
<main>DEWPOINT &nbsp; / &nbsp; {}<h1>{}</h1><b>{}</b>
<svg viewBox="0 0 800 250" role="img" aria-label="Temperature over time" fill="none" stroke-width="3"><polyline points="{}" stroke="#ffcf83" stroke-dasharray="7 6"/><polyline points="{}" stroke="#79ebdd"/></svg>
0 to {end:.1}s · 0 to 650°F · Mint: chamber · Gold: target<p>{tags}</p><p>A qualified device thermal grade reflects recorded target tracking, not a user rating, material extraction or airflow.</p></main>"##,
        escape(&r.started_at),
        escape(&r.display_title()),
        escape(&crate::flow::share_thermal_text(r)),
        points(true),
        points(false)
    )
}
pub fn export(r: &SessionRecord) -> std::io::Result<String> {
    use std::io::Write;
    let dir = dewpoint_core::store::data_dir().join("reports");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!(
        "session-{}.html",
        chrono::Utc::now().timestamp_millis()
    ));
    fs::File::create_new(&path)?.write_all(report(r).as_bytes())?;
    Ok(format!("Saved {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recap_report_and_result_timing() {
        let mut s = crate::scored_result_fixture::scored_result_fixture(Snapshot::default());
        let r = s.last_result.as_mut().unwrap();
        let now = chrono::Utc::now();
        r.started_at = now.to_rfc3339();
        r.trace.push(dewpoint_core::scoring::TracePoint {
            t: 1.,
            target_f: 500.,
            actual_f: 480.,
        });
        r.score.as_mut().unwrap().tags.push("<script>&".into());
        let html = report(r);
        assert!(html.contains("&lt;script&gt;&amp;") && !html.contains("<script>"));
        assert!(html.contains("800.0,65.4") && html.contains("Recorded thermal telemetry") && !html.contains("98.4"));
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
    fn local_tts_provider_is_explicit_and_preserves_legacy_speaker() {
        use dewpoint_rune_preview::local_tts::Provider;
        let mut x=Experience::default();
        x.key="device:one".into();
        x.prefs["device:one"]["speaker"]=json!(3);
        assert_eq!(x.tts_provider(false),Provider::Pocket);
        assert_eq!(x.tts_speaker(false),0);
        x.choose_tts(Provider::Kokoro,false);
        assert_eq!(x.tts_provider(false),Provider::Kokoro);
        assert_eq!(x.tts_speaker(false),3);
        x.choose_tts(Provider::Pocket,false);
        assert_eq!(x.tts_speaker(false),0);
        assert_eq!(x.prefs["device:one"]["speaker"],json!(3));
        x.key="device:two".into();
        assert_eq!(x.tts_provider(false),Provider::Pocket);
        x.choose_tts(Provider::Kokoro,false);
        x.key="device:one".into();
        assert_eq!(x.tts_speaker(false),3);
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
        assert_eq!(rt.state.experience.section,Some(crate::settings_nav::HUD));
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
            for (i,key) in ["flow-accessibility","flow-cloud-lab","flow-collections","flow-progress-v2","flow-device-care","flow-backup"].iter().enumerate(){
                let (x,y)=rt.find(&format!("tools-{i}")).unwrap();
                rt.pointer_down(x,y);
                rt.pointer_up(x,y);
                rt.frame((i+1) as f64);
                assert_eq!(rt.state.experience.section,Some(i));
                assert!(rt.elements().iter().any(|e|!e.exiting && e.key.as_deref()==Some(*key)),"{key}");
                if i == 3 {
                    assert!(rt.find("flow-challenges").is_none());
                    assert_eq!(rt.state.experience.prefs["challenge_rewards"], saved);
                }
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
        for name in ["experience-expand", "experience-adaptive-1"] {
            let (x, y) = rt.find(name).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.);
        }
        assert_eq!(rt.state.experience.setting("adaptive"), 1);
        assert!(rt.find("widget-temp").is_some());
        assert!(!rt.state.hud_lifecycle.wants_open());
        rt.click("experience-mini-1");
        rt.frame(0.2);
        assert_eq!(rt.state.experience.setting("mini"), 1);
        assert!(!rt.state.hud_lifecycle.wants_open(), "Layout selection must not open the HUD");
        rt.click("experience-mini-0");
        rt.frame(0.4);
        assert_eq!(rt.state.experience.setting("mini"), 0);
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
