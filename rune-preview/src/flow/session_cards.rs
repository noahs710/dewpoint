use super::*;
use crate::experience::{chip,choice};
use rune::{el,Tx};

fn preview_size(size:ShareSize)->(f32,f32){
    match size {
        ShareSize::Square=>(232.,232.),
        ShareSize::Widescreen=>(320.,180.),
        ShareSize::Story=>(162.,288.),
    }
}

fn preview(p:Palette,record:&SessionRecord,opts:&ShareOptions)->El{
    let (width,height)=preview_size(opts.size);
    let mut card=col().key("session-card-preview").size(width,height).min_w(0.).gap(8.).padding(13.).radius(14.)
        .gradient(c(p.base),c(p.bottom)).border(1.,ca(p.pearl(),0.42))
        .child(label("DEWPOINT",10.,650.,p.secondary))
        .child(label(bounded_text(&record.display_title(),42),17.,650.,TEXT).w_full().min_w(0.).truncate());
    let tracking=label(card_thermal_grade(record).map_or_else(||card_tracking_text(record),|g|format!("{:.0}/100 · {}",g.total,card_tracking_text(record))),12.,550.,TEXT).min_w(0.).wrap();
    if let Some(grade)=card_thermal_grade(record){
        if opts.size==ShareSize::Story {
            card=card.child(label(grade.grade.to_string(),34.,800.,p.primary)).child(tracking);
        }else{
            card=card.child(row().w_full().min_w(0.).gap(8.).center_y()
                .child(label(grade.grade.to_string(),30.,800.,p.primary)).child(tracking.grow(1.)));
        }
    }else{card=card.child(tracking);}
    if opts.show_graph && record.trace.len()>=2 {
        let end=record.trace.iter().filter(|v|v.t.is_finite()).map(|v|v.t).fold(1.,f64::max);
        let points=|target:bool| record.trace.iter().step_by(record.trace.len().div_ceil(480).max(1))
            .filter_map(|v| {
                let value=if target{v.target_f}else{v.actual_f};
                (v.t.is_finite() && value.is_finite()).then(||[(v.t/end).clamp(0.,1.) as f32*480.,72.-(value/650.).clamp(0.,1.) as f32*70.])
            }).collect::<Vec<_>>();
        let actual=points(false);
        let target=points(true);
        if actual.len()>1 {
            let graph=rune::Shape::new();
            let graph=if target.len()>1{graph.stroke(target,1.5,ca(p.secondary,0.70))}else{graph};
            let graph=graph.stroke(actual,2.2,c(p.primary)).view_box(480.,74.);
            card=card.child(el().w_full().grow(1.).min_h(20.).shape(graph).label("Actual and target recorded chamber temperature"));
        }
    }
    if opts.show_tags && !record.tags().is_empty(){
        let tags=record.tags().iter().take(3).map(|tag|bounded_text(crate::intelligence::display_score_tag(tag),10)).collect::<Vec<_>>().join(" · ");
        card=card.child(label(tags,10.,500.,MUTED).w_full().truncate());
    }
    if !opts.show_graph || record.trace.len()<2{card=card.child(el().grow(1.));}
    card.child(label(format!("{} · {}",record.started_at.chars().take(10).collect::<String>(),record.family.label()),10.,500.,MUTED).w_full().truncate())
}

fn current_palette(s:&State)->Palette{
    s.experience.palette(Palette {
        arrangement: crate::layout_editor::arrangement(&s.experience,s.page),
        glass: s.glass,
        high_contrast: s.experience.setting("a11y_contrast")==1,
        ambient_wash: s.experience.setting("ambient")==1 && s.experience.setting("a11y_motion")!=1,
        ..crate::THEMES[s.theme]
    },&s.bridge.snapshot()).with_readable_accents()
}

fn save_button(s:&State,p:Palette,format:&'static str,enabled:bool)->El{
    let enabled=enabled && s.live_launch && s.can_curve_persist() && s.experience.card_export.is_none();
    chip(p,format!("Save {}…",format.to_ascii_uppercase()))
        .key(format!("share-save-{format}")).disabled(!enabled).aria_disabled(!enabled).focusable(enabled)
        .on_press(move|s:&mut State,tx:&mut Tx|{
            if !enabled || !s.live_launch || !s.can_curve_persist() || s.page!=6 || s.experience.section!=Some(1){return;}
            let Some(confirmed)=s.experience.share_ready.clone() else{return;};
            let mut dialog=rune::FileDialogOptions::new().filter(format,&[format]).add_to_recent(false);
            dialog.title="Save session card".into();
            dialog.file_name=Some(format!("Dewpoint-{}.{}",chrono::Local::now().format("%Y%m%d-%H%M%S"),format));
            tx.save_file(dialog,move|s:&mut State,result,tx|{
                let path=match result{Ok(Some(path))=>path,Ok(None)=>return,Err(e)=>{s.experience.note=e.to_string();return;}};
                let opts=current_share_options(&s.experience);
                let palette=current_palette(s);
                let record=s.selected_session.as_deref().and_then(|id|s.bridge.owned_session_detail(id));
                if !s.live_launch || !s.can_curve_persist() || s.page!=6 || s.experience.section!=Some(1) || s.experience.card_export.is_some()
                    || s.experience.share_ready.as_ref()!=Some(&confirmed)
                    || !record.as_ref().is_some_and(|record|share_signature(record,&opts,palette)==confirmed) {
                    s.experience.share_ready=None;
                    s.experience.note="The card changed. Review it again before saving.".into();
                    return;
                }
                let Some(record)=record else{return;};
                let (send,receive)=std::sync::mpsc::channel();
                match std::thread::Builder::new().name("session-card".into()).spawn(move||{
                    let _=send.send(save_share_card(&record,&opts,palette,format,&path));
                }){
                    Ok(_)=>{s.experience.card_export=Some(receive);s.experience.note="Saving card…".into();tx.wake_after(Duration::from_millis(50));}
                    Err(e)=>s.experience.note=format!("Could not save the card. {e}"),
                }
            });
        })
}

pub(super) fn poll(s:&mut State,tx:&mut Tx)->bool{
    let Some(job)=&s.experience.card_export else{return false;};
    s.experience.note=match job.try_recv(){
        Ok(Ok(note))=>note,
        Ok(Err(e))=>format!("Could not save the card. {e}"),
        Err(std::sync::mpsc::TryRecvError::Empty)=>{tx.wake_after(Duration::from_millis(50));return false;}
        Err(_)=>"Card export stopped. Try again.".into(),
    };
    s.experience.card_export=None;
    true
}

pub(super) fn view(p:Palette,s:&State,snap:&Snapshot,mut card:El,width:f32)->El{
    let x=&s.experience;
    let mut picker=row().key("flow-cloud-lab").gap(6.).w_full().min_w(0.).center_y().flex_wrap();
    for (i,r) in snap.sessions.iter().take(3).enumerate(){
        let id=r.id.clone();
        let active=s.selected_session_detail.as_ref().is_some_and(|v|v.id==id);
        let title=format!("{}  ·  {}",bounded_text(&r.title,18),crate::read_views::date_label(&r.started_at));
        picker=picker.child(crate::settings_nav::control_surface(
            row().h(32.).radius(9.).px(9.).center_y().checked(active).min_w(0.).max_w(220.).role("button").label(title.clone()).focusable(true)
            .key(format!("share-recent-{i}")).child(label(title,12.,550.,TEXT).min_w(0.).truncate()),p,active,true)
            .on_press(move|s:&mut State|{
                if s.selected_session_detail.as_ref().is_some_and(|r|r.id==id){return;}
                s.select_history_record(&id);
                s.experience.share_ready=None;
                s.experience.note=if s.selected_session_detail.is_none(){"Only the summary is available. Choose a session with saved details.".into()}else{String::new()};
            }));
    }
    card=card.child(picker.child(chip(p,"Browse history").key("settings-choose-session").on_press(|s:&mut State,tx:&mut Tx|{
        s.page(4);
        crate::intelligence::route(s,crate::intelligence::Tab::Recent,tx);
    })));
    let Some(record)=s.selected_session_detail.as_ref() else{
        return card.child(label("Make a session card",18.,650.,TEXT)).child(line(if snap.sessions.is_empty(){
            "Your saved sessions will appear here. Turn a temperature trace into a PNG or animated SVG to keep on your PC."
        }else{"Choose a recent session above or select Make session card in History."}));
    };
    let opts=current_share_options(x);
    let review=share_preview(record,&opts);
    let ready=x.share_ready.as_ref().is_some_and(|confirmed|*confirmed==share_signature(record,&opts,p));
    let visual=col().gap(6.).center().child(preview(p,record,&opts))
        .child(label("Layout preview",11.,450.,MUTED));
    let mut controls=col().w_full().min_w(0.).gap(10.)
        .child(choice(p,x,"share_size","Size",&["Square","Wide","Story"]));
    if record.trace.len()>1{controls=controls.child(choice(p,x,"share_graph","Temperature graph",&["Show","Hide"]));}
    if !record.tags().is_empty(){controls=controls.child(choice(p,x,"share_tags","Score tags",&["Show","Hide"]));}
    let bg_name=opts.background.as_ref().and_then(|path|path.file_name()).and_then(|v|v.to_str()).unwrap_or("Theme");
    controls=controls.child(crate::settings_nav::disclosure(p,s,"card-background","Background",bg_name,||{
        let mut card=col().w_full().min_w(0.).gap(6.);
        card=card.child(row().w_full().min_w(0.).gap(6.).flex_wrap()
                    .child(
                        crate::experience::chip(p, "Choose image…")
                            .key("share-background")
                            .on_press(|_: &mut State, tx: &mut rune::Tx| {
                                let options = rune::FileDialogOptions {
                                    title: "Choose a local share-card background".into(),
                                    ..Default::default()
                                }
                                .filter("PNG/JPEG (SVG) or 24-bit BMP (PNG)", &["png", "jpg", "jpeg", "bmp"]);
                                tx.open_file(options, |s: &mut State, result, _| match result {
                                    Ok(Some(path)) => {
                                        s.experience.set(
                                            "share_background",
                                            json!(path.to_string_lossy()),
                                            s.live_launch,
                                        );
                                        s.experience.share_ready = None;
                                    }
                                    Ok(None) => {}
                                    Err(e) => {
                                        s.experience.note = format!("Background not selected: {e}")
                                    }
                                });
                            }),
                    )
                    .child(
                        crate::experience::chip(p, "Use theme background")
                            .key("share-background-clear")
                            .on_press(|s: &mut State| {
                                s.experience
                                    .set("share_background", Value::Null, s.live_launch);
                                s.experience.share_ready = None;
                            }),
                    ),
            );

        card.child(line("Custom images appear in the exported file. Use a 24-bit BMP for PNG, or a BMP, PNG or JPEG for SVG."))
    }));
    let mut review_body=col().key("session-card-review").w_full().min_w(0.).gap(8.)
        .label(review.lines.join(". "))
        .child(line(format!("{} × {}  ·  {}",review.width,review.height,if review.graph_samples>0 {format!("{} trace samples",review.graph_samples)}else{"No graph".into()})));
    for warning in &review.warnings {review_body=review_body.child(label(warning,13.,550.,0xffcb84).w_full().wrap());}
    if ready {
        review_body=review_body.child(line("Includes the title, date and session details shown above. Private notes and transcripts stay out."));
        let png=opts.background.as_ref().is_none_or(|path|path.extension().is_some_and(|e|e.eq_ignore_ascii_case("bmp")));
        review_body=review_body.child(row().key("session-card-actions").w_full().gap(8.).flex_wrap()
            .child(save_button(s,p,"png",png))
            .child(save_button(s,p,"svg",true)));
        if !png{review_body=review_body.child(line("Choose a theme or BMP background to save a PNG."));}
    }else{
        review_body=review_body.child(row().w_full().key("session-card-review-action").child(chip(p,"Review before saving").key("share-preview").on_press(|s:&mut State|{
            if let Some(record)=s.selected_session_detail.as_ref(){
                s.experience.share_ready=Some(share_signature(record,&current_share_options(&s.experience),current_palette(s)));
            }
        })));
    }
    controls=controls.child(review_body);
    let (preview_width,_)=preview_size(opts.size);
    // Keep the default card and its controls together even in the minimum-size
    // settings window; wider export formats can stack when they really need to.
    card=if width>=preview_width+320.{card.child(row().w_full().gap(16.).child(visual).child(controls.grow(1.).flex_basis(0.)))}
        else{card.child(row().w_full().justify_center().child(visual)).child(controls)};
    card.child(crate::settings_nav::disclosure(p,s,"card-comparison","Compare sessions","Temperature and timing",||{
        cloud_lab_lines(record,&snap.sessions).into_iter().fold(col().w_full().gap(6.),|body,l|body.child(line(l)))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::scoring::TracePoint;

    #[test]
    fn layout_preview_preserves_export_aspect_for_each_size() {
        for size in [ShareSize::Square,ShareSize::Widescreen,ShareSize::Story] {
            let (w,h)=preview_size(size);
            let (ew,eh)=size.dims();
            assert!((w/h-ew as f32/eh as f32).abs()<0.001);
        }
    }

    #[test]
    fn card_review_is_invalidated_by_export_changes_but_not_private_fields() {
        let mut record=SessionRecord::new("review","2026-12-31T10:00:00Z","2026-12-31T10:01:00Z");
        record.profile_name="Fixture card".into();
        record.trace.push(TracePoint{t:0.,target_f:500.,actual_f:400.});
        record.trace.push(TracePoint{t:1.,target_f:500.,actual_f:490.});
        let opts=ShareOptions{size:ShareSize::Square,show_graph:true,show_tags:false,background:None};
        let p=crate::THEMES[0];
        let original=share_signature(&record,&opts,p);
        record.device_serial="not-exported".into();
        assert_eq!(share_signature(&record,&opts,p),original);
        record.trace[1].actual_f=480.;
        assert_ne!(share_signature(&record,&opts,p),original);
        record.trace[1].actual_f=490.;
        assert_ne!(share_signature(&record,&opts,Palette{primary:p.primary^1,..p}),original);
        assert_ne!(share_signature(&record,&ShareOptions{size:ShareSize::Story,..opts.clone()},p),original);
        record.profile_name="Different title".into();
        assert_ne!(share_signature(&record,&opts,p),original);
    }
}
