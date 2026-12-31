//! Opt-in local notification sound preferences. No preference action plays
//! audio, and these settings never enter the device or spoken voice path.
use crate::{DIM, MUTED, TEXT, Palette, State, ca, label, panel};
use crate::bound_pages::PageFeedback;
use rune::{Drag, El, KeyEvent, Phase, Tx, col, el, row};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct SoundPrefs {
    pub enabled: bool,
    pub volume: u8,
    pub success: bool,
    pub warnings: bool,
    pub connection: bool,
}
impl Default for SoundPrefs {
    fn default()->Self {
        Self {enabled:false, volume:40, success:true, warnings:true, connection:true}
    }
}
impl crate::experience::Experience {
    pub(crate) fn sound_prefs(&self)->SoundPrefs {
        let p=&self.prefs["default"];
        let d=SoundPrefs::default();
        SoundPrefs {
            // Missing/malformed consent must always remain silent.
            enabled:p["sounds_enabled"].as_bool().unwrap_or(false),
            volume:p["sounds_volume"].as_u64().filter(|v|*v<=100).map(|v|v as u8).unwrap_or(d.volume),
            success:p["sounds_success"].as_bool().unwrap_or(d.success),
            warnings:p["sounds_warnings"].as_bool().unwrap_or(d.warnings),
            connection:p["sounds_connection"].as_bool().unwrap_or(d.connection),
        }
    }
}

fn update(s:&mut State,key:&'static str,value:serde_json::Value) {
    if s.experience.prefs["default"][key] != value {
        s.experience.prefs["default"][key]=value;
        s.reconfigure_sound();
        s.experience.save(s.live_launch);
    }
}

/// Match the native Settings switch, with a stable accessible checked state.
fn toggle(p:Palette,key:&'static str,title:&'static str,description:&'static str,on:bool,available:bool)->El {
    let rail=row().size(38.,22.).radius(11.).center_y()
        .fill(ca(if on {p.primary}else{0xffffff},if on && available {0.78}else{0.13}))
        .border(1.,ca(0xffffff,0.16))
        .child(el().animated_width(if on {19.}else{3.},rune::Spring::new(0.20,0.0)))
        .child(el().size(16.,16.).radius(8.).fill(ca(0xffffff,if available{0.99}else{0.45})));
    let switch=crate::interactive_feedback(el().key(format!("{key}-toggle")).size(44.,34.).center()
        .radius(10.).role("switch").label(title).checked(on)
        .aria_disabled(!available).disabled(!available).focusable(available).child(rail),p.primary,available)
        .on_press(move|s:&mut State| {if available { update(s,key,serde_json::json!(!on)); }});
    row().key(key).w_full().min_w(0.).center_y().flex_wrap().gap(8.)
        .child(col().grow(1.).min_w(120.).gap(2.)
            .child(label(title,13.5,600.,TEXT).wrap().min_w(0.))
            .child(label(description,11.5,400.,MUTED).wrap().min_w(0.)))
        .child(row().center_y().gap(5.)
            .child(label(if on {"On"}else{"Off"},11.,500.,if available{MUTED}else{DIM}))
            .child(switch))
}

fn volume(p:Palette,prefs:SoundPrefs)->El {
    let value=prefs.volume;
    let enabled=prefs.enabled;
    let fraction=f32::from(value)/100.;
    let mut track=row().w_full().min_w(0.).center_y();
    if fraction>0. {
        track=track.child(el().grow(fraction).h(5.).radius(2.5)
            .fill(ca(p.secondary,if enabled{0.8}else{0.25})));
    }
    track=track.child(el().size(16.,16.).radius(8.).fill(ca(0xffffff,if enabled{1.}else{0.45})));
    if fraction<1. {
        track=track.child(el().grow(1.-fraction).h(5.).radius(2.5).fill(ca(0xffffff,0.13)));
    }
    col().key("settings-sound-volume").w_full().min_w(0.).gap(3.)
        .child(row().center_y().w_full().gap(5.)
            .child(label("Sound volume",13.5,600.,TEXT)).child(el().grow(1.))
            .child(label(format!("{value}%"),12.,550.,if enabled {p.secondary}else{DIM})))
        .child(el().key("settings-sound-volume-slider").role("slider").label("Sound volume")
            .help("Drag to set volume; arrow keys adjust by one percent. Home mutes; End sets 100 percent.")
            .w_full().min_w(0.).h(28.).center_y().disabled(!enabled).aria_disabled(!enabled).focusable(enabled)
            .with_slider_feedback(p.secondary,enabled).child(track)
            .on_key(move |s:&mut State,event:&KeyEvent,tx:&mut Tx| {
                let current=s.experience.sound_prefs();
                if !current.enabled {return false;}
                let Some(next)=crate::appearance_controls::percent_key(event,u64::from(current.volume),0,100) else {return false;};
                update(s,"sounds_volume",serde_json::json!(next));
                tx.instant();
                true
            })
            .on_drag(move|s:&mut State,d:&mut Drag,tx:&mut Tx| {
                if d.phase==Phase::Up && !d.cancelled() && s.experience.sound_prefs().enabled &&
                    d.x.is_finite() && d.w.is_finite() && d.w>0. {
                    let next=(100.*(d.x/d.w).clamp(0.,1.)).round() as u8;
                    update(s,"sounds_volume",serde_json::json!(next));
                    tx.instant();
                }
            }))
}
pub(crate) fn view(p:Palette,s:&State)->El {
    let prefs=s.experience.sound_prefs();
    let preview_enabled=prefs.enabled && prefs.volume>0 && s.sound_preview_available();
    use dewpoint_rune_preview::app_sound::Cue;
    let mut previews=row().key("settings-sounds-preview").w_full().min_w(0.).gap(5.).flex_wrap();
    for (key,title,cue) in [
        ("saved","Saved",Cue::Saved),("connected","Connected",Cue::Connected),
        ("disconnected","Disconnected",Cue::Disconnected),("warning","Warning",Cue::Warning),
    ] {
        previews=previews.child(crate::settings_nav::control_surface(
            el().key(format!("settings-sounds-preview-{key}")).role("button")
                .label(format!("Preview {title} sound"))
                .help(if !prefs.enabled || prefs.volume==0 {"Enable notification sounds and set a nonzero volume to preview."}else{"Play this example sound once in an interactive Dewpoint window."})
                .h(34.).px(12.).center().focusable(preview_enabled)
                .aria_disabled(!preview_enabled).disabled(!preview_enabled)
                .child(label(title,12.5,550.,if preview_enabled{TEXT}else{DIM})),
            p,false,preview_enabled).on_press(move|s:&mut State| {s.preview_sound(cue);}));
    }
    panel(p).key("section-sounds").w_full().min_w(0.).padding(16.).gap(12.)
        .child(row().w_full().min_w(0.).gap(8.).center_y().flex_wrap()
            .child(label("App sounds",16.,650.,TEXT))
            .child(el().radius(7.).px(8.).py(4.).fill(ca(0xffffff,0.05))
                .child(label("Experimental",10.5,600.,MUTED))))
        .child(label("Short, optional tones for meaningful app events. Off by default. This does not affect voice controls, spoken replies, or device sounds.",12.,450.,MUTED).wrap().min_w(0.))
        .child(crate::settings_nav::separator())
        .child(toggle(p,"sounds_enabled","Notification sounds","Enable local app sound effects.",prefs.enabled,true))
        .child(volume(p,prefs))
        .child(label("Try a sound",13.,600.,TEXT))
        .child(previews)
        .child(crate::settings_nav::separator())
        .child(label("Play a sound for",14.,650.,TEXT))
        .child(toggle(p,"sounds_success","Saved changes","A verified profile or curve save.",prefs.success,prefs.enabled))
        .child(toggle(p,"sounds_warnings","Warnings and errors","A new action error or important warning.",prefs.warnings,prefs.enabled))
        .child(toggle(p,"sounds_connection","Connection changes","A confirmed device connection or loss.",prefs.connection,prefs.enabled))
        .child(label("Visual notifications still appear when sounds are muted.",11.5,450.,MUTED).wrap().min_w(0.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env,Runtime};

    #[test]
    fn sounds_default_muted_and_invalid_opt_in_does_not_enable() {
        let mut s=State::default();
        assert_eq!(s.experience.sound_prefs(),SoundPrefs::default());
        s.experience.prefs["default"]["sounds_enabled"]=serde_json::json!("on");
        s.experience.prefs["default"]["sounds_volume"]=serde_json::json!(101);
        assert_eq!(s.experience.sound_prefs(),SoundPrefs::default());
        s.experience.prefs["device:fixture"]=serde_json::json!({"sounds_enabled":true});
        s.experience.key="device:fixture".into();
        assert!(!s.experience.sound_prefs().enabled);
    }

    #[test]
    fn sounds_settings_roundtrip_global_without_dispatch_or_preview_audio() {
        let mut rt=Runtime::new(State::default(),|s:&State,_:&mut rune::Cx<State>|view(crate::palette::THEMES[0],s),
            (600.,800.),Env::new(true,1.));
        rt.frame(0.);
        assert!(!rt.state.experience.sound_prefs().enabled);
        for cue in ["saved","connected","disconnected","warning"] {
            let key=format!("settings-sounds-preview-{cue}");
            assert!(rt.elements().iter().any(|e|e.key.as_deref()==Some(key.as_str())&&e.disabled));
        }
        rt.click("sounds_enabled-toggle");
        rt.frame(0.1);
        assert!(rt.state.experience.sound_prefs().enabled);
        rt.click("sounds_connection-toggle");
        rt.frame(0.2);
        assert!(!rt.state.experience.sound_prefs().connection);
        rt.click("settings-sound-volume-slider");
        rt.key(KeyEvent{key:rune::Key::End,mods:rune::Mods::NONE});
        rt.frame(0.3);
        assert_eq!(rt.state.experience.sound_prefs().volume,100);
        let expected=rt.state.experience.sound_prefs();
        let bytes=serde_json::to_vec(&rt.state.experience.prefs).unwrap();
        rt.state.experience.prefs=serde_json::from_slice(&bytes).unwrap();
        rt.state.experience.key="device:fixture".into();
        assert_eq!(rt.state.experience.sound_prefs(),expected);
        rt.click("sounds_enabled-toggle");
        rt.frame(0.4);
        assert_eq!(rt.state.experience.sound_prefs(),SoundPrefs{enabled:false,..expected});
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
}
