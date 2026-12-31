//! Presentation-only top-centre island. Uses existing snapshots and feedback;
//! no new polling, animation loops, physical requests or voice recording.
use crate::{action_feedback::{self, Kind, Notice, ToastOptions}, hud_native::{HudSubtitle, HudSubtitleKind}, Palette, State, TEXT, MUTED, ca, c, label, row, col, el};
use dewpoint_core::{fields::OpState, snapshot::{ConnStatus, Snapshot}};
use rune::El;

const GOOD: u32 = 0x76d7a3;
const WARM: u32 = 0xffd27d;
const BAD: u32 = 0xff94a4;
const COOL: u32 = 0x96dee5;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Island {
    title: String,
    detail: String,
    accent: u32,
    page: usize,
    expanded: bool,
    notice: bool,
}

fn finite_temp(v: f64) -> Option<String> {
    (v.is_finite() && v > 0. && v < 1000.).then(|| format!("{v:.0}\u{b0}F"))
}
fn duration(v: f64) -> Option<String> {
    if !v.is_finite() || !(0. ..=86400.).contains(&v) { return None; }
    let sec = v.ceil() as u32;
    Some(format!("{}:{:02}", sec/60, sec%60))
}
fn battery(pct: f64) -> Option<String> {
    (pct.is_finite() && (0. ..=100.).contains(&pct)).then(|| format!("{pct:.0}% battery"))
}
fn parts(parts: impl IntoIterator<Item=Option<String>>) -> String {
    parts.into_iter().flatten().collect::<Vec<_>>().join("  \u{b7}  ")
}
fn compact(title: impl Into<String>, detail: impl Into<String>, accent: u32, page: usize) -> Island {
    Island { title:title.into(), detail:detail.into(), accent, page, expanded:false, notice:false }
}
fn expanded(title: impl Into<String>, detail: impl Into<String>, accent: u32, page: usize) -> Island {
    Island { expanded:true, ..compact(title,detail,accent,page) }
}

impl Island {
    fn capture(snap: &Snapshot, now: u64, accepted_temp: Option<f64>, voice: Option<&HudSubtitle>, listening: bool, notice: Option<&Notice>, options: ToastOptions) -> Self {
        let fresh = snap.connection.status == ConnStatus::Connected && snap.device.is_some()
            && !snap.live.stale && snap.live.updated_ms > 0 && snap.live.updated_ms <= now
            && now - snap.live.updated_ms <= crate::control_intents::MAX_TELEMETRY_AGE_MS;
        let readout = accepted_temp.and_then(finite_temp).filter(|_| fresh);
        let battery = battery(snap.live.battery_pct).filter(|_| fresh);
        let mut island = if let Some(carta) = &snap.carta {
            // CARTA monitor-only values must never be presented as Puffco heating or charge confirmation.
            let sample = carta.sample.as_ref().filter(|_| carta.connected && !carta.stale);
            let detail = parts([sample.and_then(|x|x.current_temp_f).and_then(|x|finite_temp(f64::from(x))),
                sample.and_then(|x|x.reported_battery_percent()).and_then(|x|battery_label(x))]);
            if !carta.connected { compact("CARTA disconnected", "Monitor only", MUTED, 0) }
            else if sample.is_none() { compact("CARTA monitor", "Readings unavailable", WARM, 0) }
            else { compact("CARTA monitor", detail, GOOD, 0) }
        } else if snap.connection.status == ConnStatus::Error {
            compact("Connection interrupted", "See Control Deck", BAD, 0)
        } else if snap.connection.status == ConnStatus::Connecting {
            expanded("Connecting", "Waiting for the device", COOL, 0)
        } else if snap.scan.scanning {
            expanded("Finding devices", "Bluetooth discovery", COOL, 0)
        } else if snap.connection.status != ConnStatus::Connected {
            compact("Dewpoint", "No connected device", MUTED, 0)
        } else if !fresh {
            compact("Device status unavailable", "Waiting for fresh telemetry", WARM, 0)
        } else if let Some(curve) = &snap.curve_run {
            let detail = parts([readout.clone(), finite_temp(curve.setpoint_f).map(|t|format!("Target {t}")),
                duration(curve.remaining_s).map(|t|format!("{t} left"))]);
            expanded(format!("{} \u{b7} {}", curve.curve_name, curve.phase.label()),detail,WARM,1)
        } else if snap.live.state.is_heating() {
            let remaining = snap.session.active.then_some(snap.session.remaining_s).and_then(duration);
            let detail = parts([readout, finite_temp(snap.live.session_target_f).or_else(||finite_temp(snap.live.target_f)).map(|t|format!("Target {t}")),remaining.map(|t|format!("{t} left"))]);
            expanded(snap.live.state.label(),detail,WARM,0)
        } else if snap.live.state == OpState::CoolDown {
            expanded("Cooling down",parts([readout,battery]),COOL,0)
        } else if snap.live.lantern_on || snap.lantern.active {
            expanded("Mood lights on",battery.unwrap_or_default(),COOL,3)
        } else {
            let name = snap.device.as_ref().map(|d|d.name.as_str()).filter(|n|!n.is_empty()).unwrap_or("Connected device");
            let label = if snap.live.state == OpState::Unknown { "Connected" } else { snap.live.state.label() };
            compact(format!("{name} \u{b7} {label}"),battery.unwrap_or_default(), GOOD,0)
        };
        if listening {
            island.detail = parts([(!island.detail.is_empty()).then_some(island.detail),Some("Voice listening".into())]);
        }
        if let Some(line) = voice.filter(|v|matches!(v.kind,HudSubtitleKind::VoiceResult | HudSubtitleKind::AiReply | HudSubtitleKind::Coach) && !v.partial) {
            // Existing caption preference controls this input. No raw recognizer partials.
            if !island.expanded {
                island.title = match line.kind { HudSubtitleKind::Coach => "Voice coach", _ => "Hands-Free" }.into();
                island.detail = line.text.clone();
                island.accent = COOL;
                island.page = 6;
                island.expanded = true;
            }
        }
        if let Some(n) = notice {
            let previous = island.expanded.then_some(island.title);
            island = expanded(action_feedback::toast_copy(n),parts([
                options.advanced.then(||action_feedback::diagnostic_copy(n)),previous,
            ]),match n.kind { Kind::Pending=>WARM, Kind::Denied=>BAD,Kind::Confirmed=>GOOD,
                Kind::Notice=>COOL, Kind::Accepted=>MUTED, Kind::Preview=>COOL },0);
            island.notice = true;
        }
        island
    }
    pub(crate) fn from_state(s: &State, snapshot: &Snapshot, options: ToastOptions) -> Self {
        let now = std::time::Instant::now();
        let temp = s.bridge.temperature_display().visible(
            snapshot.connection.status==ConnStatus::Connected && !snapshot.live.stale && snapshot.carta.is_none(),
            snapshot.live.temp_display_epoch,snapshot.live.temp_display_sequence,now).map(|x|x.temp_f);
        let voice=s.hud_subtitle.current(now).filter(|_|s.experience.setting("a11y_captions")==0);
        let listening = crate::voice_header(s,true).active;
        Self::capture(snapshot,crate::physical_control_render::now_ms(),temp,voice.as_ref(),listening,s.action_feedback.visible(),options)
    }
    pub(crate) fn preferred_width(&self, options: ToastOptions) -> f32 {
        (if self.expanded {330.}else{252.}) + f32::from(options.width)*1.25
    }
    pub(crate) fn shows_battery(&self) -> bool { self.detail.contains("% battery") }
    /// The width is assigned by the topbar's flex lane, never by an absolute
    /// overlay. Height stays inside the existing 72pt caption band.
    pub(crate) fn needs_full_toast(&self,width:f32,compact:bool,options:ToastOptions)->bool {
        if !self.notice {return false;}
        // Keep two complete visible text lines, never scroll away part of an
        // urgent warning. Conservative width bound also leaves room for close.
        let content=(width-if compact {48.}else{72.}-if options.accent {14.}else{0.}).max(1.);
        self.title.chars().count() as f32*7.5>content || self.detail.chars().count() as f32*6.5>content
    }
    /// Returns whether the notification has been presented completely in the
    /// island; when it cannot fit, the shell also presents the full toast.
    pub(crate) fn render_inline(&self, s:&State, p:Palette, width:f32, compact:bool, options:ToastOptions) -> (El,bool) {
        let token=s.action_feedback.generation();
        let full=parts([Some(self.title.clone()),(!self.detail.is_empty()).then_some(self.detail.clone())]);
        if self.needs_full_toast(width,compact,options) {
            let summary=Self{title:if self.accent==BAD {"Alert".into()}else{"Notification".into()},detail:"See toast below".into(),notice:false,expanded:false,..self.clone()};
            return (summary.surface(p,width,compact,options,Some(token)).role("status").label(full.clone()).help(full),false);
        }
        let node=self.surface(p,width,compact,options,Some(token));
        let node=
        if self.notice {
            node.role("status").label(full.clone()).help(full).on_hover_change(|s:&mut State,over,tx:&mut rune::Tx| {
                s.action_feedback.reading(over);
                if !over {tx.wake_after(std::time::Duration::from_millis(10));}
            }).on_press(move|s:&mut State|s.action_feedback.dismiss_if_generation(token))
        } else {
            let page=self.page;
            node.role("button").label(format!("{full}. Open {}",crate::NAV[page].1)).help(full)
                .focusable(true).cursor(rune::Cursor::Pointer).hover(ca(0xffffff,0.035))
                .focus_ring(1.,1.,ca(0xffffff,0.75)).on_press(move|s:&mut State|s.page(page))
        };
        (node,true)
    }
    // The live capsule and the settings sample have identical material,
    // dimensions and content layout. The sample has no operational handlers.
    fn surface(&self,p:Palette,width:f32,compact:bool,options:ToastOptions,token:Option<u64>)->El {
        let height=50.;
        let preview=token.is_none();
        // Rune scroll containers need an explicit height in the horizontal flex
        // row. An auto-height scroll viewport collapses to zero, leaving the
        // status dot visible while clipping every text glyph.
        let content_height=height-10.;
        let mut contents=col().gap(2.).w_full().min_w(0.)
            .min_h(content_height).justify_center();
        let title=label(&self.title,if compact {11.5}else{12.5},650.,TEXT).key(if preview {"dynamic-island-sample-title"}else{"dynamic-island-title"}).min_w(0.);
        contents=contents.child(title.truncate());
        if !self.detail.is_empty() {
            let detail=label(&self.detail,if compact {10.5}else{11.},500.,MUTED).key(if preview {"dynamic-island-sample-detail"}else{"dynamic-island-detail"}).min_w(0.);
            contents=contents.child(detail.truncate());
        }
        let contents=col().key(if preview {"dynamic-island-sample-scroll"}else{"dynamic-island-text-scroll"}).grow(1.).min_w(0.).h(content_height).scroll(rune::ScrollSpec::default()).child(contents);
        let mut body=row().w_full().min_w(0.).h(content_height).gap(if compact {4.}else{9.}).center_y();
        if options.accent {body=body.child(el().size(7.,7.).radius(3.5).fill(c(self.accent)).a11y_hidden());}
        body=body.child(contents);
        if self.notice {
            let close=el().key(if preview {"dynamic-island-sample-dismiss"}else{"dynamic-island-dismiss"})
                .no_window_drag().size(if compact {24.}else{30.},30.).radius(9.).center().child(label("\u{d7}",18.,500.,MUTED));
            let close=if let Some(token)=token {
                crate::interactive_feedback(close.role("button").label("Dismiss notification").focusable(true),MUTED,true)
                    .on_press(move|s:&mut State|s.action_feedback.dismiss_if_generation(token))
            }else{close.a11y_hidden()};
            body=body.child(close);
        }
        let node=col().key(if preview {"dynamic-island-sample"}else{"dynamic-island"}).w(width).min_w(0.).shrink().h(height)
            .px(if compact {8.}else{12.}).py(5.).justify_center().no_window_drag().child(body);
        action_feedback::toast_surface(node,p,options).radius((height*0.5).min(25.))
    }
}
/// Appearance preview uses example-only content and the actual capsule surface.
pub(crate) fn sample(p:Palette,options:ToastOptions)->El {
    let model=Island{title:"Example notification".into(),detail:if options.advanced {"Preview \u{b7} Example receipt #42".into()}else{"Appearance preview".into()},
        accent:GOOD,page:0,expanded:true,notice:true};
    let width=model.preferred_width(options);
    row().w_full().justify_center().child(model.surface(p,width,false,options,None).role("img").label("Dynamic Island appearance example"))
}
fn battery_label(x:u8)->Option<String>{battery(f64::from(x))}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::DeviceInfo;
    #[test]
    fn idle_and_heating_use_only_fresh_source_telemetry() {
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(DeviceInfo{name:"Fixture".into(),..Default::default()});
        snap.live.updated_ms=100;
        snap.live.state=OpState::Idle;
        snap.live.battery_pct=65.;
        let get=|snap:&Snapshot,now|Island::capture(snap,now,Some(500.),None,false,None,ToastOptions::DEFAULT);
        let idle=get(&snap,100);
        assert!(!idle.expanded && idle.detail.contains("65%"));
        snap.live.state=OpState::Active;
        snap.session.active=true;
        snap.session.remaining_s=41.;
        snap.live.session_target_f=530.;
        let active=get(&snap,100);
        assert!(active.expanded && active.detail.contains("500") && active.detail.contains("0:41"));
        snap.live.stale=true;
        let stale=get(&snap,100);
        assert!(!stale.expanded && !stale.title.contains("Heating") && !stale.detail.contains("500"));
        snap.live.stale=false;
        assert_eq!(get(&snap,5000),stale);
    }
    #[test]
    fn notice_takes_precedence_and_advanced_details_remain_opt_in() {
        let snap=Snapshot::default();
        let n=Notice{kind:Kind::Denied,message:"Connection interrupted".into(),receipt:Some(crate::core_bridge::ActionId(42))};
        let simple=Island::capture(&snap,0,None,None,false,Some(&n),ToastOptions::DEFAULT);
        assert!(simple.notice && simple.expanded && simple.title.contains("Blocked") && !simple.detail.contains("42"));
        let advanced=Island::capture(&snap,0,None,None,false,Some(&n),ToastOptions{advanced:true,..ToastOptions::DEFAULT});
        assert!(advanced.detail.contains("Receipt #42"));
        assert!(advanced.preferred_width(ToastOptions::DEFAULT) > 250.);
    }
    #[test]
    fn selected_island_stays_inside_unchanged_topbar_and_dismisses_feedback() {
        use rune::Runtime;
        for viewport in [(720.,520.),(1080.,700.),(1440.,900.),(3440.,1440.)] {
            let mut rt=Runtime::new(State::default(),crate::view,viewport,rune::Env::new(true,1.));
            rt.frame(0.);
            let get=|rt:&Runtime<State>,key:&str|rt.elements().into_iter().find(|e|!e.exiting && e.key.as_deref()==Some(key)).unwrap();
            let baseline_header=get(&rt,"topbar").rect;
            let baseline_sidebar=get(&rt,"sidebar").rect;
            rt.update(|s,_|s.experience.prefs["default"]["toast_placement"]=serde_json::json!(6));
            rt.frame(0.1);rt.frame(1.0);
            let assert_lanes=|rt:&Runtime<State>| {
                let island=get(rt,"dynamic-island");
                let header=get(rt,"topbar");
                let controls=get(rt,"topbar-controls");
                assert_eq!(header.rect,baseline_header,"header must not move or grow");
                assert_eq!(get(rt,"sidebar").rect,baseline_sidebar,"sidebar must not move or grow");
                assert!(island.rect[1]>=header.rect[1] && island.rect[1]+island.rect[3]<=header.rect[1]+header.rect[3]+0.5,"outside header: {island:?}, {header:?}");
                assert!((island.rect[1]+island.rect[3]*0.5-header.rect[1]-header.rect[3]*0.5).abs()<1.5,"not vertically centred: {island:?}");
                assert!(island.rect[0]+island.rect[2] <= controls.rect[0]+0.5,"overlaps toolbar controls: {island:?}, {controls:?}");
                assert!(island.visible[2]>=island.rect[2]-0.5 && island.visible[3]>=island.rect[3]-0.5,"island clipped: {island:?}");
                if viewport.0>3000. {assert!((island.rect[0]+island.rect[2]*0.5-viewport.0*0.5).abs()<2.,"wide island not centered: {island:?}");}
                assert!(rt.find("open-native-hud").is_some() && rt.find("header-voice-control").is_some());
                if let Some(title)=rt.elements().into_iter().find(|e|!e.exiting && e.key.as_deref()==Some("workspace-title")) {
                    assert!(title.rect[0]+title.rect[2]<=island.rect[0]+0.5,"tool title overlap: {title:?}");
                }
                assert!(rt.find("dynamic-island-reserve").is_none());

                let scroll=get(rt,"dynamic-island-text-scroll");
                assert!(scroll.rect[3]>25. && scroll.rect[2]>25.,"collapsed text viewport: {scroll:?}");
                let title=get(rt,"dynamic-island-title");
                assert!(title.visible[2]>25. && title.visible[3]>10.,"clipped title: {title:?}");
                let detail=get(rt,"dynamic-island-detail");
                assert!(detail.visible[3]>5. || scroll.scroll_axes[1],"unreachable detail: {detail:?}");
            };
            assert_lanes(&rt);
            assert!(rt.find("action-feedback-toast").is_none());
            rt.update(|s,_| {
                s.experience.prefs["default"]["island_advanced"]=serde_json::json!(true);
                s.action_feedback.observe(Some(Notice{kind:Kind::Confirmed,message:"Profile saved.".into(),receipt:None}),0.);
            });
            rt.frame(1.1);rt.frame(2.0);
            assert_lanes(&rt);
            let (x,y)=rt.find("dynamic-island-dismiss").or_else(||rt.find("dismiss-action-feedback")).unwrap();
            rt.pointer_down(x,y);rt.pointer_up(x,y);rt.frame(2.1);
            assert!(rt.state.action_feedback.visible().is_none() && rt.state.bridge.pending_count()==0);
            assert!(rt.find("dynamic-island").is_some());
            let warning="Connection changed. Reconnect your device and try again.";
            rt.update(|s,_|{s.action_feedback.observe(Some(Notice{kind:Kind::Denied,message:warning.into(),receipt:Some(crate::core_bridge::ActionId(42))}),2.1);});
            rt.frame(2.2);rt.frame(3.0);
            assert_lanes(&rt);
            // Long alert cannot silently clip to a partial line in the toolbar.
            assert!(rt.find("action-feedback-toast").is_some());
            let summary=get(&rt,"dynamic-island-title");
            assert_eq!(summary.text.as_deref(),Some("Alert"));
            let copy=get(&rt,"action-feedback-copy");
            assert!(copy.text.as_deref().is_some_and(|t|t.contains(warning)),"full warning absent: {copy:?}");
            assert!(rt.find("dismiss-action-feedback").is_some());
        }
    }
    #[test]
    fn layout_edit_and_small_window_fallback_keep_notifications_and_zoom_recovery() {
        use rune::{App,Env};
        for size in [(720.,520.),(1440.,900.)] {
            let mut rt=App::new(crate::AppSpec{on_key:Some(crate::on_key),..crate::AppSpec::new("Island zoom",size,State::default,crate::view)})
                .headless_runtime(size,Env::new(true,1.));
            rt.frame(0.);
            rt.update(|s,_| {
                s.experience.prefs["default"]["toast_placement"]=serde_json::json!(6);
                s.experience.begin_layout();
                s.experience.preview_layout("scale",serde_json::json!(250));
                s.action_feedback.observe(Some(Notice{kind:Kind::Denied,message:"Fixture warning".into(),receipt:None}),0.);
            });
            rt.frame(0.2);rt.frame(0.4);
            assert_eq!(rt.zoom(),2.5);
            assert!(rt.find("dynamic-island").is_none() && rt.find("action-feedback-toast").is_some());
            let save=rt.elements().into_iter().find(|e|!e.exiting && e.key.as_deref()==Some("layout-save")).unwrap();
            assert!(save.visible[2]>0. && save.visible[3]>0., "layout save not reachable: {save:?}");
            assert_eq!(rt.elements().iter().find(|e|e.key.as_deref()==Some("workspace-scroll")).unwrap().scroll_axes,[true,true]);
            rt.update(|s,_|s.experience.preview_layout("scale",serde_json::json!(25)));
            rt.frame(0.6);rt.frame(0.8);
            assert_eq!(rt.zoom(),0.25);
            assert!(rt.find("workspace-scroll").is_none());
            rt.update(|s,_|s.experience.finish_layout(true,false));
            rt.frame(1.);rt.frame(2.0);
            let els=rt.elements();
            let island=els.iter().find(|e|!e.exiting && e.key.as_deref()==Some("dynamic-island")).unwrap();
            let header=els.iter().find(|e|!e.exiting && e.key.as_deref()==Some("topbar")).unwrap();
            assert!(island.rect[1]>=header.rect[1] && island.rect[1]+island.rect[3]<=header.rect[1]+header.rect[3]);
            assert!((island.rect[0]+island.rect[2]*0.5-size.0/(2.*0.25)).abs()<2.,"zoomed island not centered: {island:?}");
        }
    }
}
