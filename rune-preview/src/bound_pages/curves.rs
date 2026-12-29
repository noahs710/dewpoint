use crate::bound_pages::PageFeedback;
use crate::State;
use crate::curve_text_input_candidate::{CurveTextEditor, fields};
use crate::curve_view_model::CurveViewModel;
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, c, ca, label, mix, mono, panel, pill};
use dewpoint_core::{
    curve::{Curve, Interp, fmt_duration},
    curve_shapes::CurveShape,
    fields::{SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F, UI_DURATION_MAX_S, UI_DURATION_MIN_S},
    snapshot::{ConnStatus, Snapshot},
};
use rune::{El, Path, ScrollSpec, Shape, col, el, row};

pub(crate) fn preset_edited(_snap: &Snapshot, curve: &Curve) -> bool {
    if !curve.builtin { return false; }
    Curve::builtin_presets().into_iter().find(|b| b.id == curve.id).is_some_and(|factory| factory != *curve)
}
fn presets_modified(snap: &Snapshot) -> bool {
    snap.curves.iter().filter(|c| c.builtin).any(|c| preset_edited(snap, c))
}
fn saved_curve(s: &Snapshot, curve: &Curve) -> bool {
    !curve.builtin || preset_edited(s, curve)
}
fn glass_panel(p: Palette) -> El {
    panel(p).radius(22.)
        .linear_gradient(2.35, [
            (0., ca(p.pearl(), 0.10)),
            (0.28, ca(p.tint, 0.035)),
            (0.72, ca(p.blooms[0], 0.035)),
            (1., ca(p.secondary, 0.055)),
        ])
        .border_linear_gradient(1., 2.1, [
            (0., ca(p.pearl(), 0.30)),
            (0.34, ca(p.tint, 0.12)),
            (0.70, ca(p.secondary, 0.14)),
            (1., ca(p.pearl(), 0.20)),
        ])
}
fn control(p: Palette, title: &str, primary: bool, w: f32) -> El {
    let accent = if primary { p.primary } else { p.tint };
    el().w(w)
        .h(38.0)
        .radius(14.0)
        .center()
        .linear_gradient(2.4, [
            (0., ca(if primary { p.primary } else { p.pearl() }, if primary { 0.26 } else { 0.13 })),
            (0.55, ca(accent, 0.09)),
            (1., ca(p.secondary, if primary { 0.14 } else { 0.06 })),
        ])
        .border_linear_gradient(1.0, 2.1, [
            (0., ca(if primary { p.primary } else { p.pearl() }, if primary { 0.72 } else { 0.30 })),
            (0.55, ca(accent, 0.22)),
            (1., ca(p.secondary, if primary { 0.42 } else { 0.18 })),
        ])
        .hover_brightness(1.06)
        .hover_border(ca(accent, if primary { 0.85 } else { 0.48 }))
        .hover_motion(rune::Curve::tween(0.14, rune::Easing::EASE_OUT), rune::Curve::tween(0.22, rune::Easing::EASE_IN_OUT))
        .box_shadow(rune::Shadow { inset: true, y: 1., blur: 1.4, color: ca(p.pearl(), if primary { 0.26 } else { 0.14 }), ..Default::default() })
        .shadow(2., 6., ca(0x02040c, 0.18))
        .child(label(
            title,
            12.5,
            700.0,
            if primary { mix(p.primary, 0xffffff, 0.18) } else { mix(TEXT, p.tint, 0.12) },
        ))
}
fn local_control(
    p: Palette,
    key: &str,
    title: &str,
    primary: bool,
    width: f32,
    enabled: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let button = control(p, title, primary && enabled, width)
        .key(key.to_owned())
        .role("button")
        .label(title)
        .disabled(!enabled);
    if enabled {
        button
            .focusable(true)
            .with_feedback(p.primary, true)
            .on_press(move |s: &mut State| action(s))
    } else {
        button
    }
}
fn add_candidate(curve: &Curve) -> Option<(f64, f64)> {
    if curve.keyframes.len() >= 24 || !curve.duration_s.is_finite() {
        return None;
    }
    let mut points = curve.sorted().iter().map(|k| k.t).collect::<Vec<_>>();
    points.extend([0.0, curve.duration_s]);
    points.sort_by(f64::total_cmp);
    let pair = points
        .windows(2)
        .filter(|p| p[1] - p[0] > 1e-6)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))?;
    let t = (pair[0] + pair[1]) * 0.5;
    Some((t, curve.sample(t)))
}
fn selected_point(model: &CurveViewModel) -> Option<(usize, &dewpoint_core::curve::Keyframe)> {
    let index = model.selected_keyframe()?;
    Some((index, model.draft()?.keyframes.get(index)?))
}
fn can_move(model: &CurveViewModel, dt: f64, dtemp: f64) -> bool {
    let Some((i, k)) = selected_point(model) else {
        return false;
    };
    let Some(c) = model.draft() else {
        return false;
    };
    let (t, temp) = (k.t + dt, k.temp_f + dtemp);
    (0.0..=c.duration_s).contains(&t)
        && (SAFE_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(&temp)
        && i.checked_sub(1).and_then(|j|c.keyframes.get(j)).is_none_or(|prev|t>prev.t)
        && c.keyframes.get(i+1).is_none_or(|next|t<next.t)
}
fn move_point(state: &mut State, dt: f64, dtemp: f64) {
    if !can_move(&state.curve_model, dt, dtemp) {
        return;
    }
    if let Some((i, k)) = selected_point(&state.curve_model) {
        let (t, temp) = (k.t + dt, k.temp_f + dtemp);
        let _ = state.curve_model.move_keyframe(i, t, temp);
    }
}
fn can_duration(model: &CurveViewModel, delta: f64) -> bool {
    model.draft().is_some_and(|c| {
        let d = c.duration_s + delta;
        (UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&d)
    })
}
fn step_duration(state: &mut State, delta: f64) {
    if !can_duration(&state.curve_model, delta) {
        return;
    }
    if let Some(c) = state.curve_model.draft() {
        let value = c.duration_s + delta;
        if let Err(error)=state.curve_model.rescale_duration(value) {
            state.action_note=Some(format!("Could not resize curve duration: {error:?}"));
        }
    }
}
fn editor_controls(p: Palette, m: &CurveViewModel) -> El {
    let pending = m.is_pending() || m.is_dragging();
    let active = selected_point(m);
    let active_text = active
        .map(|(i,k)|format!("POINT {}  /  {:.1}s  /  {:.0} F",i+1,k.t,k.temp_f))
        .unwrap_or_else(||"Select a point on the chart".into());
    let can_remove=m.draft().is_some_and(|c|c.keyframes.len()>2) && active.is_some() && !pending;
    let mut interpolation=row().w_full().gap(6.).flex_wrap().center_y()
        .child(label("Segment",11.,500.,MUTED));
    for (mode,key,title) in [(Interp::Linear,"curve-interp-linear","Linear"),
        (Interp::Smooth,"curve-interp-smooth","Smooth"),(Interp::Hold,"curve-interp-hold","Hold")] {
        let selected=active.is_some_and(|(_,k)|k.interp==mode);
        interpolation=interpolation.child(local_control(p,key,title,selected,88.,!pending && active.is_some(),move |s|{
            if let Some(i)=s.curve_model.selected_keyframe(){let _=s.curve_model.set_interpolation(i,mode);}
        }).checked(selected));
    }
    let time=row().w_full().gap(5.).flex_wrap()
        .child(local_control(p,"curve-time-minus","Time -1s",false,90.,!pending && can_move(m,-1.,0.),|s|move_point(s,-1.,0.)))
        .child(local_control(p,"curve-time-plus","Time +1s",false,90.,!pending && can_move(m,1.,0.),|s|move_point(s,1.,0.)))
        .child(local_control(p,"curve-temp-minus","Temp -5F",false,90.,!pending && can_move(m,0.,-5.),|s|move_point(s,0.,-5.)))
        .child(local_control(p,"curve-temp-plus","Temp +5F",false,90.,!pending && can_move(m,0.,5.),|s|move_point(s,0.,5.)))
        .child(local_control(p,"curve-remove","Remove",false,84.,can_remove,|s|{
            if let Some(i)=s.curve_model.selected_keyframe(){let _=s.curve_model.remove_keyframe(i);}
        }));
    let duration=row().w_full().gap(6.).flex_wrap().center_y()
        .child(label(format!("Duration: {:.0}s",m.draft().map_or(0.,|c|c.duration_s)),12.,600.,TEXT))
        .child(local_control(p,"curve-duration-minus","-5s",false,68.,!pending&&can_duration(m,-5.),|s|step_duration(s,-5.)))
        .child(local_control(p,"curve-duration-plus","+5s",false,68.,!pending&&can_duration(m,5.),|s|step_duration(s,5.)))
        .child(label("Rescales point times together",11.,400.,DIM).wrap());
    glass_panel(p).key("curve-editor-controls").w_full().padding(12.).gap(8.)
        .child(label(active_text,13.,700.,p.primary))
        .child(time).child(interpolation).child(duration)
}
fn summary(curve: &Curve) -> String {
    let mut text = curve
        .sorted()
        .iter()
        .take(4)
        .map(|k| format!("{:.0}", k.temp_f))
        .collect::<Vec<_>>()
        .join(" > ");
    if curve.keyframes.len() > 4 {
        text.push_str(" > ...");
    }
    format!("{text} / {:.0}s", curve.duration_s)
}
fn curve_card(p: Palette, c: &Curve, selected: bool, enabled: bool) -> El {
    let kind = if c.builtin {
        let edited = Curve::builtin_presets().into_iter().find(|b| b.id == c.id).is_some_and(|factory| factory != *c);
        if edited { "EDITED PRESET" } else { "PRESET" }
    } else { "CUSTOM" };
    let accent = if c.builtin { p.primary } else { p.secondary };
    let card = row()
        .w_full()
        .min_h(60.0)
        .gap(9.0)
        .center_y()
        .radius(15.0)
        .px(10.0)
        .py(8.0)
        .linear_gradient(2.35, [
            (0., ca(if selected { accent } else { p.pearl() }, if selected { 0.22 } else { 0.07 })),
            (0.55, ca(p.tint, if selected { 0.08 } else { 0.025 })),
            (1., ca(p.secondary, if selected { 0.12 } else { 0.04 })),
        ])
        .border_linear_gradient(if selected { 1.4 } else { 1.0 }, 2.15, [
            (0., ca(if selected { accent } else { p.pearl() }, if selected { 0.78 } else { 0.20 })),
            (0.55, ca(p.tint, if selected { 0.36 } else { 0.10 })),
            (1., ca(p.secondary, if selected { 0.48 } else { 0.14 })),
        ])
        .hover_brightness(1.045)
        .hover_border(ca(accent, if selected { 0.82 } else { 0.42 }))
        .hover_motion(rune::Curve::tween(0.14, rune::Easing::EASE_OUT), rune::Curve::tween(0.22, rune::Easing::EASE_IN_OUT))
        .box_shadow(rune::Shadow { inset: true, y: 1., blur: 1.3, color: ca(p.pearl(), if selected { 0.22 } else { 0.10 }), ..Default::default() })
        .child(el().w(4.).h(34.).radius(2.).fill(ca(accent, if selected { 0.95 } else { 0.62 })))
        .child(col().grow(1.).gap(2.).min_w(0.)
            .child(label(&c.name, 12.5, 700.0, if selected { mix(TEXT, accent, 0.14) } else { TEXT }).wrap())
            .child(mono(summary(c), 8.8, if selected { mix(DIM, accent, 0.22) } else { DIM }))
            .child(row().gap(5.)
                .child(pill(kind, if c.builtin { p.iris } else { p.secondary }))
                .child(label(format!("{} pts", c.keyframes.len()), 9.0, 600.0, DIM))))
        .key(format!("curve-card-{}", c.id))
        .role("button")
        .label(&c.name)
        .disabled(!enabled)
        .checked(selected);
    if enabled {
        let id = c.id.clone();
        card.focusable(true)
            .with_feedback(accent, true)
            .on_press(move |state: &mut State| {
                let snapshot = state.bridge.snapshot();
                let _ = state.curve_model.select(&snapshot, &id);
            })
    } else {
        card
    }
}
fn open_shape_draft(state:&mut State,shape:CurveShape) {
    let snap=state.bridge.snapshot();
    // Materialize into the existing neutral local draft; nothing is installed,
    // persisted or sent to a device. The values remain editable placeholders.
    if let Err(error)=state.curve_model.begin_new(&snap){
        state.action_note=Some(format!("Cannot open draft: {error:?}"));return;
    }
    let Some(d)=state.curve_model.draft() else{return};
    let (low,high,duration)=(d.min_temp(),d.max_temp(),d.duration_s);
    let high=if shape==CurveShape::Level {low}else{high};
    if let Err(error)=state.curve_model.apply_shape(shape,low,high,duration){
        let _=state.curve_model.cancel();
        state.action_note=Some(format!("Cannot create shape draft: {error:?}"));
    }else{state.action_note=None;}
    state.curve_text.sync(&state.curve_model);
}
fn starter_card(p:Palette,shape:CurveShape,enabled:bool)->El {
    let pts=shape.normalized_points().iter().map(|k|[5.+k.time_fraction as f32*64.,4.+(1.-k.height_fraction as f32)*24.]).collect::<Vec<_>>();
    let graphic=Shape::new().stroke(pts,2.3,c(p.primary)).view_box(74.,32.);
    let card=row().key(format!("curve-starter-{}",shape.label().to_ascii_lowercase()))
        .role("button").label(format!("Start a {} curve draft",shape.label())).disabled(!enabled)
        .w_full().min_h(48.).gap(8.).px(9.).py(6.).radius(12.).center_y()
        .fill(ca(p.primary,0.055)).border(1.,ca(p.primary,0.19))
        .child(el().size(74.,32.).shape(graphic).a11y_hidden())
        .child(col().grow(1.).min_w(0.).gap(1.)
            .child(label(shape.label(),13.,700.,TEXT))
            .child(label(shape.description(),9.5,450.,MUTED).w_full().wrap()));
    if enabled {card.focusable(true).with_feedback(p.primary,true).on_press(move |s:&mut State|open_shape_draft(s,shape))}else{card}
}
fn catalogue(p: Palette, s: &Snapshot, m: &CurveViewModel, width: f32) -> El {
    let enabled=m.draft().is_none()&&!m.is_pending();
    let mut cards=col().w_full().gap(6.)
        .child(label("MY CURVES",10.5,700.,p.primary));
    for c in s.curves.iter().filter(|c|saved_curve(s,c)) {
        cards=cards.child(curve_card(p,c,m.selected_id()==Some(c.id.as_str()),enabled));
    }
    if !s.curves.iter().any(|c|saved_curve(s,c)) {
        cards=cards.child(label("Nothing saved yet. Create your own curve or choose a starter below.",11.,450.,MUTED).w_full().wrap());
    }
    cards=cards.child(label("FIVE STARTING SHAPES",10.5,700.,p.secondary).pt(6.))
        .child(label("Every shape opens a local editable draft, not a device session.",10.5,450.,DIM).w_full().wrap());
    for shape in CurveShape::ALL {cards=cards.child(starter_card(p,shape,enabled));}
    glass_panel(p).w(width).min_w(0.).padding(13.).gap(9.).key("curve-catalogue").child(cards)
}
fn fresh(s: &Snapshot) -> bool {
    s.connection.status == ConnStatus::Connected
        && s.carta.is_none()
        && s.device.is_some()
        && !s.live.stale
        && s.live.updated_ms > 0
}
fn current_run<'a>(
    s: &'a Snapshot,
    m: &CurveViewModel,
) -> Option<&'a dewpoint_core::snapshot::CurveRunInfo> {
    if !fresh(s) || m.draft().is_some() {
        return None;
    }
    let run = s.curve_run.as_ref()?;
    (m.selected_id() == Some(run.curve_id.as_str())).then_some(run)
}
const PLOT_INSET:f32=7.;
const PLOT_LOW:f64=350.;
const PLOT_HIGH:f64=600.;
#[derive(Clone,Copy,Debug)]
struct PlotMapping {w:f32,h:f32,duration:f64}
impl PlotMapping {
    fn new(size:(f32,f32),duration:f64)->Option<Self>{
        let (w,h)=size;
        if !w.is_finite()||!h.is_finite()||!duration.is_finite()||duration<=0.||w<=2.*PLOT_INSET||h<=2.*PLOT_INSET{return None;}
        Some(Self{w:w-2.*PLOT_INSET,h:h-2.*PLOT_INSET,duration})
    }
    fn point(self,t:f64,temp:f64)->[f32;2]{[PLOT_INSET+(t/self.duration)as f32*self.w,PLOT_INSET+((PLOT_HIGH-temp)/(PLOT_HIGH-PLOT_LOW))as f32*self.h]}
    fn input(self,x:f32,y:f32)->Option<(f64,f64)>{
        if !x.is_finite()||!y.is_finite(){return None;}
        let t=((x-PLOT_INSET)as f64/self.w as f64*self.duration).clamp(0.,self.duration);
        let temp=(PLOT_HIGH-(y-PLOT_INSET)as f64/self.h as f64*(PLOT_HIGH-PLOT_LOW)).clamp(SAFE_TEMP_MIN_F,SAFE_TEMP_MAX_F);
        // Pointer moves snap to half-second/whole-degree coordinates. Preserve
        // exact prior f64 state on Escape via VM drag rollback.
        Some((((t*2.).round()/2.).clamp(0.,self.duration),temp.round().clamp(SAFE_TEMP_MIN_F,SAFE_TEMP_MAX_F)))
    }
    fn nearest(self,curve:&Curve,x:f32,y:f32)->Option<(usize,[f32;2])>{
        if !x.is_finite()||!y.is_finite(){return None;}
        curve.keyframes.iter().enumerate().map(|(i,k)|{let pt=self.point(k.t,k.temp_f);(i,pt,(pt[0]-x).powi(2)+(pt[1]-y).powi(2))})
            .filter(|(_,_,distance)|*distance<=18.*18.)
            .min_by(|a,b|a.2.total_cmp(&b.2)).map(|(i,pt,_)|(i,pt))
    }
}
fn plot_gesture(state:&mut State,d:&mut rune::Drag,tx:&mut rune::Tx,generation:u64) {
    if state.curve_text.generation()!=generation{return;}
    let Some(curve)=state.curve_model.draft() else{return};
    let mapping=PlotMapping::new((d.w,d.h),curve.duration_s);
    match d.phase {
        rune::Phase::Down=>{
            d.data=0.;
            if let Some((i,pt))=mapping.and_then(|map|map.nearest(curve,d.x,d.y)){
                if state.curve_model.begin_keyframe_drag(i).is_ok(){
                    d.data=(i+1)as f32;d.data_xy=[d.x-pt[0],d.y-pt[1]];
                    tx.instant();
                }
            }
        }
        rune::Phase::Move|rune::Phase::Up=>{
            if d.data<1.||!state.curve_model.is_dragging(){return;}
            if d.cancelled() || (mapping.is_none() && matches!(d.phase,rune::Phase::Up)){
                let _=state.curve_model.finish_keyframe_drag(true);tx.instant();return;
            }
            // Ignore a pure selection click: importing precise keyframes must
            // not quantize them just because the user clicked them.
            if d.dx.abs()>0.5||d.dy.abs()>0.5{
                if let Some((t,temp))=mapping.and_then(|map|map.input(d.x-d.data_xy[0],d.y-d.data_xy[1])){
                    let _=state.curve_model.drag_keyframe(d.data as usize-1,t,temp);
                    tx.instant();
                }
            }
            if matches!(d.phase,rune::Phase::Up){let _=state.curve_model.finish_keyframe_drag(false);tx.instant();}
        }
    }
}
// Shape::view_box spans the actual drawing width and height. The same mapping
// also drives pointer hit testing; no stale fixed viewport or stretched points.
fn plotting_shape(p: Palette, s: &Snapshot, m: &CurveViewModel, size: (f32, f32)) -> Shape {
    let (w, h) = size;
    let inset = PLOT_INSET;
    let plot_w = (w - 2.0 * inset).max(1.0);
    let plot_h = (h - 2.0 * inset).max(1.0);
    let duration = m
        .preview_curve(s)
        .map(|c| c.duration_s)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(60.0);
    let mapping=PlotMapping::new(size,duration);
    let x=|t:f64|mapping.map_or(inset,|map|map.point(t,PLOT_LOW)[0]);
    let y=|v:f64|mapping.map_or(inset,|map|map.point(0.,v)[1]);
    let mut grid = Shape::new();
    // Soft plotting field with a baseline band so the trace reads as a glass surface.
    grid = grid.fill_path(
        &Path::new().polygon(vec![[inset, inset], [inset + plot_w, inset], [inset + plot_w, inset + plot_h], [inset, inset + plot_h]]),
        ca(mix(p.base, p.tint, 0.08), 0.55),
    );
    for i in 0..=6 {
        let t = duration * i as f64 / 6.0;
        let major = i == 0 || i == 6;
        grid = grid.stroke(vec![[x(t), inset], [x(t), inset + plot_h]], if major { 1.0 } else { 0.8 }, ca(p.tint, if major { 0.18 } else { 0.10 }));
    }
    for v in [350.0, 400.0, 450.0, 500.0, 550.0, 600.0] {
        let major = v == 600.0 || v == 350.0;
        grid = grid.stroke(vec![[inset, y(v)], [inset + plot_w, y(v)]], if major { 1.0 } else { 0.8 }, ca(p.tint, if major { 0.20 } else { 0.11 }));
    }
    if let Ok(samples) = m.preview_samples(s, 192) {
        let path = samples
            .into_iter()
            .map(|(t, v)| [x(t), y(v)])
            .collect::<Vec<_>>();
        if path.len() >= 2 {
            let mut fill = path.clone();
            fill.extend([[inset + plot_w, inset + plot_h], [inset, inset + plot_h]]);
            let mut lower = vec![[inset + plot_w, inset + plot_h], [inset, inset + plot_h]];
            lower.extend(path.iter().copied());
            grid = grid
                .fill_path(&Path::new().polygon(fill.clone()), ca(p.primary, 0.14))
                .fill_path(&Path::new().polygon(lower), ca(p.secondary, 0.045));
        }
        grid = grid
            .stroke(path.clone(), 9.0, ca(p.primary, 0.08))
            .stroke(path.clone(), 5.0, ca(p.primary, 0.14))
            .stroke(path, 2.2, ca(mix(p.primary, 0xffffff, 0.12), 0.98));
        if let Some(curve) = m.preview_curve(s) {
            let selected = m.selected_keyframe();
            for (index, k) in curve.sorted().into_iter().enumerate() {
                let pt = [x(k.t), y(k.temp_f)];
                let active = selected == Some(index);
                let radius = if active { 6.5 } else { 4.8 };
                let circle = |r: f32| (0..=24)
                    .map(|i| {
                        let a = std::f32::consts::TAU * i as f32 / 24.0;
                        [pt[0] + r * a.cos(), pt[1] + r * a.sin()]
                    })
                    .collect::<Vec<_>>();
                if active {
                    grid = grid
                        .fill_path(&Path::new().polygon(circle(radius + 4.0)), ca(p.primary, 0.16))
                        .stroke(circle(radius + 2.2), 1.4, ca(p.primary, 0.70));
                }
                grid = grid
                    .fill_path(&Path::new().polygon(circle(radius)), c(if active { p.primary } else { p.base }))
                    .stroke(circle(radius), if active { 2.0 } else { 1.5 }, c(if active { mix(p.primary, 0xffffff, 0.55) } else { TEXT }));
            }
        }
    }
    // Never present a stale or different run as the selected curve's actual trace.
    if current_run(s, m).is_some()
        && s.trace
            .iter()
            .all(|v| v.t.is_finite() && v.actual_f.is_finite())
        && s.trace.windows(2).all(|w| w[0].t <= w[1].t)
    {
        for segment in s
            .trace
            .split(|v| !(0.0..=duration).contains(&v.t) || !(350.0..=600.0).contains(&v.actual_f))
        {
            if segment.len() < 2 {
                continue;
            }
            let step = (segment.len() / 1024).max(1);
            let mut actual = segment
                .iter()
                .step_by(step)
                .map(|v| [x(v.t), y(v.actual_f)])
                .collect::<Vec<_>>();
            if let Some(v) = segment.last() {
                let pt = [x(v.t), y(v.actual_f)];
                if actual.last() != Some(&pt) {
                    actual.push(pt);
                }
            }
            if actual.len() >= 2 {
                grid = grid
                    .stroke(actual.clone(), 5.0, ca(p.secondary, 0.16))
                    .stroke(actual, 1.8, ca(mix(p.secondary, 0xffffff, 0.15), 0.98));
            }
        }
    }
    grid.view_box(w, h)
}
fn chart(p: Palette, s: &Snapshot, m: &CurveViewModel, size: (f32, f32), generation:u64) -> El {
    // 24pt padding, 35pt label column, 4pt row gap; reserve two points for
    // the border. Height reserves the x-axis caption, gap and padding.
    let plot_size = ((size.0 - 65.0).max(40.0), (size.1 - 66.0).max(40.0));
    let mut ys = col().w(35.0).h(plot_size.1).justify_between();
    for v in [600, 550, 500, 450, 400, 350] {
        ys = ys.child(mono(v.to_string(), 10.0, if v == 600 || v == 350 { mix(p.primary, DIM, 0.35) } else { DIM }));
    }
    let mut ts = row().w(plot_size.0).h(16.0).justify_between();
    let duration = m
        .preview_curve(s)
        .map(|c| c.duration_s)
        .filter(|v| v.is_finite() && *v > 0.0);
    for i in 0..=6 {
        ts = ts.child(mono(
            duration
                .map(|d| format!("{:.0}s", d * i as f64 / 6.0))
                .unwrap_or_else(|| "--".into()),
            10.0,
            if i == 0 || i == 6 { mix(p.primary, DIM, 0.35) } else { DIM },
        ));
    }
    let curve = m.preview_curve(s);
    let live = current_run(s, m);
    let mut plot=el().key("curve-plot").size(plot_size.0,plot_size.1).shape(plotting_shape(p,s,m,plot_size));
    if m.draft().is_some()&&!m.is_pending(){
        plot=plot.role("group").label("Editable curve chart").help("Click a keyframe to select it; drag to edit. Escape cancels the drag. Use the controls below for keyboard edits.")
            .no_window_drag().on_drag(move|s:&mut State,d:&mut rune::Drag,tx:&mut rune::Tx|plot_gesture(s,d,tx,generation));
    }
    col().key("curve-chart")
        .w_full()
        .h(size.1)
        .min_h(size.1)
        .padding(12.0)
        .gap(5.0)
        .radius(18.0)
        .fill(ca(mix(p.base, 0x050914, 0.35), 0.78))
        .linear_gradient(2.3, [
            (0., ca(p.pearl(), 0.10)),
            (0.22, ca(p.tint, 0.035)),
            (0.78, ca(p.blooms[0], 0.035)),
            (1., ca(p.primary, 0.06)),
        ])
        .border_linear_gradient(1.0, 2.15, [
            (0., ca(p.pearl(), 0.34)),
            (0.40, ca(p.tint, 0.14)),
            (0.78, ca(p.secondary, 0.14)),
            (1., ca(p.pearl(), 0.22)),
        ])
        .box_shadow(rune::Shadow { inset: true, y: 1.2, blur: 1.5, color: ca(p.pearl(), 0.20), ..Default::default() })
        .shadow(4., 14., ca(0x02040c, 0.22))
        .child(row().w_full().center_y().gap(8.)
            .child(el().w(3.).h(12.).radius(1.5).fill(ca(if live.is_some() { p.secondary } else { p.primary }, 0.92)))
            .child(label(if m.draft().is_some(){"DRAG POINTS TO EDIT"}else if live.is_some() { "LIVE CURVE TELEMETRY" } else { "CURVE PREVIEW" }, 9.5, 700., mix(TEXT, p.primary, 0.10)))
            .child(el().grow(1.))
            .child(label(curve.map(|c| format!("{} pts", c.keyframes.len())).unwrap_or_else(|| "no curve".into()), 9.5, 600., DIM)))
        .child(
            row().h(plot_size.1)
                .gap(4.0)
                .child(ys)
                .child(plot),
        )
        .child(row().gap(4.0).child(el().w(35.0)).child(ts))
}
fn stat(p: Palette, name: &str, value: &str, color: u32) -> El {
    glass_panel(p)
        .grow(1.0)
        .radius(14.0)
        .padding(10.0)
        .gap(5.0)
        .box_shadow(rune::Shadow { inset: true, y: 1., blur: 1.2, color: ca(p.pearl(), 0.16), ..Default::default() })
        .child(row().gap(5.).center_y()
            .child(el().size(5., 5.).radius(2.5).fill(ca(color, 0.92)))
            .child(label(name, 9.0, 700., DIM)))
        .child(mono(value, 20.0, color))
}
fn temp(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{v:.0} F"))
        .unwrap_or_else(|| "--".into())
}
fn duration(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(fmt_duration)
        .unwrap_or_else(|| "--".into())
}
// Keep the curve plot readable on short ultrawide windows, including edit mode.
// Chart padding/axes consume 65pt horizontal and 66pt vertical in chart().
// If this exceeds the viewport budget, the page's existing vertical scroll
// exposes the entire editor rather than compressing the graph into a strip.
fn chart_dimensions(size: (f32, f32), reserve: f32, min_chart: f32) -> (f32, f32) {
    let width = (size.0 - 32.0).max(1.0);
    let aspect_height = (width - 65.0).max(40.0) / 3.5 + 66.0;
    (width, (size.1 - reserve).max(min_chart + 19.).max(aspect_height))
}

fn curve_stop(p:Palette,stop_control:Option<&crate::physical_control_render::RenderControl>)->El{
    let expected=stop_control.cloned();
    local_control(p,"curve-stop","Stop Curve",true,160.,expected.is_some(),move |state|{
        if let Some(expected)=expected.clone(){state.request_physical_control(expected,crate::control_intents::ControlAction::Stop);}
    })
}
fn stage(
    p: Palette,
    s: &Snapshot,
    m: &CurveViewModel,
    editor: &CurveTextEditor,
    can_persist: bool,
    can_run:bool,
    stop_control:Option<&crate::physical_control_render::RenderControl>,
    size: (f32, f32),
) -> El {
    let curve = m.preview_curve(s);
    if curve.is_none(){
        let mut empty=glass_panel(p).key("curve-stage").w(size.0).min_w(0.).min_h(200.).padding(20.).gap(10.)
            .child(label("Make it yours",23.,700.,TEXT))
            .child(label("Create a new custom curve or explore one of the five starting shapes. Nothing runs until an explicitly saved curve is selected and its run is confirmed.",13.,400.,MUTED).w_full().wrap());
        if s.curve_run.is_some() || s.session.curve_run {empty=empty.child(curve_stop(p,stop_control));}
        return empty;
    }
    let run = current_run(s, m);
    let title = curve
        .map(|c| c.name.as_str())
        .unwrap_or("No curve selected");
    let desc = curve
        .map(|c| c.description.as_str())
        .filter(|d| !d.trim().is_empty())
        .unwrap_or("Choose a saved curve to inspect its keyframes and preview.");
    let kind = if m.draft().is_some() {
        if m.is_dirty() {
            "UNSAVED DRAFT"
        } else {
            "DRAFT"
        }
    } else if let Some(c) = curve.filter(|c| c.builtin) {
        if preset_edited(s, c) { "EDITED PRESET" } else { "PRESET" }
    } else if curve.is_some() {
        "SAVED"
    } else {
        "UNAVAILABLE"
    };
    let preview_setpoint = curve
        .filter(|c| c.validate().is_ok())
        .map(|c| c.sample(0.0));
    let actual = run.map(|r| r.actual_f);
    // Reserve room for the title/legend/stats/actions/keyframes, with extra
    // room for the draft controls. Small windows retain their native page
    // scrollbar instead of shrinking or clipping editable controls.
    let reserve = if m.draft().is_some() { 570.0 } else { 336.0 };
    let min_chart = if m.draft().is_some() { 220.0 } else { 260.0 };
    let chart_size = chart_dimensions(size, reserve, min_chart);
    let edited = curve.is_some_and(|c| c.builtin && preset_edited(s, c));
    let mut body = glass_panel(p).key("curve-stage")
        .w(size.0)
        .min_w(0.0)
        .min_h(size.1)
        .padding(16.0)
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(11.0)
                .center_y()
                .child(el().w(4.).h(42.).radius(2.).fill(ca(if edited { p.secondary } else { p.primary }, 0.92)))
                .child(col().grow(1.).gap(3.).min_w(0.)
                    .child(label(title, 23.0, 700.0, TEXT).wrap())
                    .child(if m.draft().is_some() {
                        label("Editing draft", 11.0, 500.0, mix(MUTED, p.primary, 0.25))
                    } else {
                        label(desc, 12.0, 400.0, MUTED).wrap()
                    }))
                .child(
                    row().gap(5.0).child(pill(kind, if edited { p.secondary } else { p.iris })).child(pill(
                        curve
                            .map(|c| format!("{:.0}s", c.duration_s))
                            .unwrap_or_else(|| "--".into()),
                        p.primary,
                    )),
                ),
        )
        ;
    if m.draft().is_some() {
        let editing=m.is_dragging();
        if s.curve_run.is_some() || s.session.curve_run {body=body.child(curve_stop(p,stop_control));}
        body=body.child(
                row().w_full().flex_wrap()
                    .gap(7.0)
                    .child(local_control(
                        p,
                        "curve-save",
                        "Save",
                        true,
                        100.0,
                        can_persist
                            && !m.is_pending() && !editing
                            && m.validate_draft().is_ok()
                            && editor.permit_save(m),
                        |s| s.request_curve_persistence(true),
                    ))
                    .child(local_control(
                        p,
                        "curve-cancel",
                        "Cancel",
                        false,
                        80.0,
                        !m.is_pending() && !editing,
                        |s| {
                            if s.curve_model.cancel().is_ok() {
                                s.curve_text.sync(&s.curve_model);
                            }
                        },
                    ))
                    .child(local_control(
                        p,
                        "curve-add",
                        "+ Keyframe",
                        false,
                        110.0,
                        !m.is_pending() && !editing && m.draft().and_then(add_candidate).is_some(),
                        |s| {
                            if let Some((t, v)) = s.curve_model.draft().and_then(add_candidate) {
                                let _ = s.curve_model.add_keyframe(t, v, Interp::Linear);
                            }
                        },
                    )),
            );
    }

    body = body
        .child(chart(p,s,m,chart_size,editor.generation()))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    row().grow(1.).min_w(0.).flex_wrap()
                        .gap(10.0)
                        .child(label("Curve setpoint", 11.0, 500.0, p.primary))
                        .child(label(if m.draft().is_some(){"Keyframe • local draft"}else if actual.is_some(){"Chamber actual • keyframe"}else{"Chamber actual unavailable • keyframe"},11.,500.,if actual.is_some(){p.secondary}else{DIM})),
                )
                .child(mono(
                    curve
                        .map(|c| format!("{} keyframes", c.keyframes.len()))
                        .unwrap_or_else(|| "--".into()),
                    10.0,
                    DIM,
                )),
        );
    if m.draft().is_none(){
        body=body.child(
            row().w_full().gap(7.0).flex_wrap()
                .child(stat(
                    p,
                    "ELAPSED TIME",
                    &duration(run.map(|r| r.elapsed_s)),
                    TEXT,
                ))
                .child(stat(
                    p,
                    if run.is_some() {
                        "CURVE SETPOINT"
                    } else {
                        "PREVIEW START"
                    },
                    &temp(run.map(|r| r.setpoint_f).or(preview_setpoint)),
                    p.primary,
                ))
                .child(stat(p, "CHAMBER", &temp(actual), p.secondary))
                .child(stat(
                    p,
                    "DURATION",
                    &duration(run.map(|r| r.duration_s).or(curve.map(|c| c.duration_s))),
                    TEXT,
                )),
        );
    }
    if m.draft().is_some() {
        body=body.child(editor_controls(p,m));
        body=body.child(fields(p,editor,m.is_pending()||m.is_dragging(),
            |s:&mut State,g,f|s.curve_text.edit_mut(&s.curve_model,g,f),
            |s:&mut State,g,f|{let _=s.curve_text.changed(&mut s.curve_model,g,f);}));
        if let Err(error) = m.validate_draft() {
            body = body.child(label(
                format!("Draft validation: {error:?}"),
                11.0,
                500.0,
                0xffaa88,
            ));
        }
    } else {
        body = body.child(
            row().w_full().flex_wrap()
                .gap(7.0)
                .child(if s.curve_run.is_some() || s.session.curve_run {
                    curve_stop(p,stop_control)
                }else{
                    let expected=m.selected(s).cloned();
                    let displayed=std::sync::Arc::new(s.clone());
                    let enabled=can_run&&!m.is_pending()&&expected.as_ref().is_some_and(|c|c.validate().is_ok());
                    local_control(p,"curve-run","Run Curve",true,160.0,enabled,move |state|{
                        if let Some(curve)=expected.clone(){state.request_curve_run(displayed.clone(),curve);}
                    })
                })
                .child(local_control(
                    p,
                    "curve-edit",
                    "Edit",
                    false,
                    75.0,
                    m.edit_denial(s).is_none(),
                    |state| state.request_curve_edit(),
                ))
                .child(local_control(
                    p,
                    "curve-duplicate",
                    "Duplicate",
                    false,
                    105.0,
                    !m.is_pending() && m.selected(s).is_some(),
                    |state| {
                        let snap = state.bridge.snapshot();
                        match state.curve_model.begin_duplicate(&snap) {
                            Ok(()) => {
                                state.curve_text.sync(&state.curve_model);
                                state.action_note = None;
                            }
                            Err(error) => state.action_note = Some(format!("Curve could not be duplicated: {error:?}")),
                        }
                    },
                ))
                .child(local_control(
                    p,
                    "curve-delete",
                    "Delete",
                    false,
                    78.0,
                    can_persist && !m.is_pending() && m.selected(s).is_some_and(|c| !c.builtin),
                    |state| state.request_curve_persistence(false),
                ))
                .child({
                    let enabled=!m.is_pending()&&m.selected(s).is_some();
                    let node=control(p,"Copy share code",false,132.).key("curve-share").role("button")
                        .label("Copy selected curve share code").disabled(!enabled);
                    if enabled {node.focusable(true).with_feedback(p.primary,true)
                        .on_press(|s:&mut State,tx:&mut rune::Tx|s.copy_selected_curve_code(tx))}else{node}
                }),
        );
    }
    body = body
        .child(label(
            if m.is_pending() {
                "A request is awaiting confirmation."
            } else if m.draft().is_some(){
                "Draft edits are local. Select or drag a point; Save requires owned storage."
            } else {
                if can_run {"Run opens a confirmation of the exact saved curve. Save/Delete require confirmed readback."}
                else if stop_control.is_some() && (s.curve_run.is_some()||s.session.curve_run) {"Stop requests the existing scoped same-device stop. No new curve may start while active."}
                else if can_persist {crate::curve_run_confirmation::snapshot_run_denial(s).unwrap_or("Owned storage: Save/Delete require confirmed readback. Run requires an owned live session with no pending requests.")}
                else {"Local name, description and keyframe draft editing. Save, Run, Delete and import persistence are disabled in preview."}
            },
            11.0,
            400.0,
            MUTED,
        ))
        .child(el().w_full().h(1.0).fill(ca(p.tint, 0.16)));
    if let Some(curve) = curve {
        let keyframes = curve.sorted();
        let columns=((size.0-32.)/145.).floor().clamp(1.,4.)as usize;
        for (group, chunk) in keyframes.chunks(columns).enumerate() {
            let mut r = row().w_full().gap(6.0);
            for (i, k) in chunk.iter().enumerate() {
                let n = group * columns + i;
                let active = m.selected_keyframe() == Some(n);
                let title = format!(
                    "#{} / {:.1}s / {:.0}F / {}",
                    n + 1,
                    k.t,
                    k.temp_f,
                    k.interp.label()
                );
                let chip = row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(7.0)
                    .center_y()
                    .radius(12.0)
                    .px(9.0)
                    .py(6.0)
                    .linear_gradient(2.4, [
                        (0., ca(if active { p.primary } else { p.pearl() }, if active { 0.24 } else { 0.07 })),
                        (0.6, ca(p.tint, if active { 0.08 } else { 0.03 })),
                        (1., ca(p.secondary, if active { 0.12 } else { 0.04 })),
                    ])
                    .border_linear_gradient(if active { 1.25 } else { 1.0 }, 2.2, [
                        (0., ca(if active { p.primary } else { p.pearl() }, if active { 0.78 } else { 0.18 })),
                        (0.55, ca(p.tint, if active { 0.34 } else { 0.09 })),
                        (1., ca(p.secondary, if active { 0.42 } else { 0.13 })),
                    ])
                    .child(el().size(6., 6.).radius(3.).fill(ca(if active { p.primary } else { DIM }, if active { 0.95 } else { 0.55 })))
                    .child(mono(format!("#{}", n + 1), 9.5, if active { mix(TEXT, p.primary, 0.25) } else { DIM }))
                    .child(col().grow(1.).gap(1.).min_w(0.)
                        .child(mono(format!("{:.1}s", k.t), 10.5, if active { TEXT } else { mix(TEXT, DIM, 0.25) }))
                        .child(label(format!("{:.0}F / {}", k.temp_f, k.interp.label()), 9.0, 500.0, DIM)))
                    .key(format!("curve-keyframe-{n}"));
                r = r.child(if m.draft().is_some() && !m.is_pending() && !m.is_dragging() {
                    chip.role("button")
                        .label(title)
                        .checked(active)
                        .focusable(true)
                        .with_feedback(p.primary, true)
                        .on_press(move |state: &mut State| {
                            let _ = state.curve_model.select_keyframe(n);
                        })
                } else {
                    chip.label(title).checked(active)
                });
            }
            body = body.child(r);
        }
    }
    body
}
pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &CurveViewModel,
    editor: &CurveTextEditor,
    can_persist: bool,
    can_run:bool,
    stop_control:Option<&crate::physical_control_render::RenderControl>,
    viewport: (f32, f32),
) -> El {
    let custom=snap.curves.iter().filter(|c|saved_curve(snap,c)).count();
    let editing=model.draft().is_some();
    let status = if let Some(run) = &snap.curve_run {
        if fresh(snap) {
            run.phase.label()
        } else {
            "Run state unavailable"
        }
    } else {
        "Idle"
    };
    let stacked = viewport.0 < 840.0;
    let library_width = [248_f32, 212., 312.][p.arrangement.min(2)]
        .min((viewport.0 - 600.0).max(212.0));
    let stage_size = if stacked || editing {
        (viewport.0.max(1.0), (viewport.1 - 52.0).max(1.0))
    } else {
        ((viewport.0 - library_width - 12.0).max(1.0), (viewport.1 - 52.0).max(1.0))
    };
    let edited = presets_modified(snap);
    let mut header_left = col().gap(4.).min_w(0.)
        .child(label(if editing{"Curve draft — changes stay local".into()}else{format!("{custom} saved · five starters · {status}")},12.5,500.,MUTED));
    let header_actions = row().gap(8.).flex_wrap();
    if edited && !editing {
        header_left=header_left.child(label("Legacy edited presets are preserved in My Curves.",11.,450.,DIM).wrap());
    }
    let header_actions=if editing {header_actions} else {header_actions.child(local_control(
            p,
            "curve-new",
            "+ New Curve",
            true,
            117.0,
            model.draft().is_none() && !model.is_pending(),
            |state| {
                let snap = state.bridge.snapshot();
                if state.curve_model.begin_new(&snap).is_ok() {
                    state.curve_text.sync(&state.curve_model);
                }
            },
        ))
        .child(local_control(
            p,
            "curve-import",
            "Import code",
            false,
            104.0,
            model.draft().is_none() && !model.is_pending(),
            |s| s.open_curve_import(),
        ))};
    let header = if stacked {
        col().w_full().gap(8.0)
            .child(header_left)
            .child(header_actions)
    } else {
        row().w_full().center_y().justify_between()
            .child(header_left)
            .child(header_actions)
    };
    let content = if editing {
        stage(p,snap,model,editor,can_persist,can_run,stop_control,stage_size)
    } else if stacked {
        col().w_full().gap(12.0)
            .child(catalogue(p, snap, model, viewport.0).min_w(0.0))
            .child(stage(p, snap, model, editor, can_persist,can_run,stop_control,stage_size))
    } else {
        row().w_full().gap(12.0)
            .child(catalogue(p, snap, model, library_width).min_h(stage_size.1))
            .child(stage(p, snap, model, editor, can_persist,can_run,stop_control,stage_size))
    };
    col()
        .w_full()
        .grow(1.0)
        .scroll(ScrollSpec::default())
        .py(4.0)
        .gap(12.0)
        .child(header)
        .child(content)
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::{State, view};
    use rune::Runtime;
    use dewpoint_core::curve::Keyframe;
    fn custom_fixture()->Curve{
        Curve::new("local-fixture","Local fixture",vec![Keyframe::new(0.,470.,Interp::Smooth),Keyframe::new(20.,505.,Interp::Linear)],45.)
    }

    #[test]
    fn edited_factory_preset_is_detected_without_touching_custom_curves() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        snap.curves.push(Curve::new("mine", "Mine", snap.curves[0].keyframes.clone(), 60.0));
        assert!(!presets_modified(&snap));
        assert!(!preset_edited(&snap, &snap.curves[0]));
        snap.curves[0].keyframes[0].temp_f -= 5.0;
        assert!(preset_edited(&snap, &snap.curves[0]));
        assert!(presets_modified(&snap));
        assert!(!preset_edited(&snap, snap.curves.last().unwrap()));
    }

    #[test]
    fn curve_draft_plot_is_responsive_and_stays_readable() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        let mut plots = Vec::new();
        for size in [(1180., 760.), (1280., 800.), (3440., 1440.), (3440., 800.)] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(1);
            state.curve_model.begin_new(&snap).expect("local draft");
            state.curve_text.sync(&state.curve_model);
            let mut rt = Runtime::new(state, view, size, rune::Env::new(true, 1.0));
            rt.frame(0.0);
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).expect(key).rect;
            let plot = rect("curve-plot");
            let page = rect("curves-page");
            assert!(plot[2] / plot[3] <= 3.51, "flattened draft plot at {size:?}: {plot:?}");
            assert!(plot[0] >= page[0] && plot[0] + plot[2] <= page[0] + page[2] + 1.0);
            assert!(rt.state.curve_model.draft().is_some());
            assert_eq!(rt.state.bridge.pending_count(), 0);
            plots.push(plot);
        }
        assert!(plots[2][3] > plots[1][3] * 2.0, "ultrawide draft should grow on both axes: {plots:?}");
    }

    #[test]
    fn curve_fullscreen_plot_grows_and_keeps_keyframe_geometry_unstretched() {
        let mut snap = Snapshot::default();
        snap.curves = vec![custom_fixture()];
        let mut plots = Vec::new();
        for (size, scale) in [((1180., 760.), 1.0), ((1440., 900.), 1.25), ((3440., 1440.), 1.0), ((1180., 1440.), 1.0)] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(1);
            let mut rt = Runtime::new(state, view, size, rune::Env::new(true, scale));
            rt.frame(0.0);
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).expect(key).rect;
            let page = rect("curves-page");
            let stage = rect("curve-stage");
            let chart = rect("curve-chart");
            let plot = rect("curve-plot");
            assert!(plot.into_iter().all(f32::is_finite));
            assert!(plot[2] > 450.0 && plot[3] >= 210.0, "invalid curve plot {size:?}: {plot:?}");
            assert!(stage[0] + stage[2] <= page[0] + page[2] + 1.0, "stage outside viewport: {stage:?}");
            assert!(plot[0] >= chart[0] && plot[0] + plot[2] <= chart[0] + chart[2] + 1.0, "chart plot overflow: {plot:?}");
            assert!(plot[1] >= chart[1] && plot[1] + plot[3] <= chart[1] + chart[3] + 1.0, "chart plot height overflow: {plot:?}");
            // The view box spans the measured logical plot, not a scaled
            // 600x210 source. The same 5pt circular keyframe geometry and
            // stroke widths are therefore retained at every window size.
            let shape = plotting_shape(crate::THEMES[rt.state.theme], &rt.state.bridge.snapshot(), &rt.state.curve_model, (plot[2], plot[3]));
            assert_eq!(shape.view_box, Some([plot[2], plot[3]]));
            assert!(!shape.is_empty());
            assert_eq!(rt.state.bridge.pending_count(), 0);
            assert!(rt.state.last_action.is_none());
            plots.push(plot);
        }
        assert!(plots[2][2] > plots[1][2] * 2.0 && plots[2][3] > plots[1][3] * 2.0, "ultrawide should use both axes: {plots:?}");
        assert!(plots[3][3] > plots[0][3] * 2.0, "tall window should not leave the chart fixed-height: {plots:?}");
    }

    #[test]
    fn new_curve_edit_and_cancel_are_local_only() {
        let mut snap = Snapshot::default();
        snap.curves = vec![custom_fixture()];
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(1);
        let mut rt = Runtime::new(state, view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        let click = |rt: &mut Runtime<State>, key: &str| {
            rt.frame(0.0);
            let (x, y) = rt.find(key).expect(key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        };
        let id = snap.curves[0].id.clone();
        click(&mut rt, &format!("curve-card-{id}"));
        assert_eq!(rt.state.curve_model.selected_id(), Some(id.as_str()));
        click(&mut rt, "curve-new");
        assert_eq!(rt.state.curve_model.draft().unwrap().keyframes.len(), 2);
        click(&mut rt, "curve-add");
        assert_eq!(rt.state.curve_model.draft().unwrap().keyframes.len(), 3);
        let before = selected_point(&rt.state.curve_model).unwrap().1.temp_f;
        click(&mut rt, "curve-temp-plus");
        assert_eq!(
            selected_point(&rt.state.curve_model).unwrap().1.temp_f,
            before + 5.0
        );
        click(&mut rt, "curve-cancel");
        assert!(rt.state.curve_model.draft().is_none());
        assert_eq!(rt.state.bridge.snapshot().curves, snap.curves);
        assert!(rt.state.last_action.is_none());
    }

    #[test]
    fn saved_curve_edit_and_legacy_override_copy_are_local_only() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        snap.curves[0].description.push_str(" (owner edit)");
        let original = snap.curves[0].clone();
        let saved=custom_fixture();
        snap.curves.insert(0,saved.clone());
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(1);
        let mut rt = Runtime::new(state, view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        let click = |rt: &mut Runtime<State>, key: &str| {
            rt.frame(0.0);
            let (x, y) = rt.find(key).expect(key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        };
        click(&mut rt, "curve-card-local-fixture");
        click(&mut rt, "curve-edit");
        assert_eq!(rt.state.curve_model.draft().unwrap().id, saved.id);
        click(&mut rt, "curve-cancel");
        click(&mut rt, &format!("curve-card-{}", original.id));
        click(&mut rt, "curve-edit");
        let preset_draft = rt.state.curve_model.draft().unwrap();
        assert_eq!(preset_draft.id, original.id);
        assert!(preset_draft.builtin);
        click(&mut rt, "curve-cancel");
        click(&mut rt, "curve-duplicate");
        let draft = rt.state.curve_model.draft().unwrap();
        assert!(!draft.builtin && draft.id.is_empty());
        assert_eq!(rt.state.bridge.snapshot().curves, snap.curves);
        assert!(rt.state.last_action.is_none());
    }

    #[test]
    fn curve_page_stacks_and_fits_at_minimum_window_in_view_and_draft() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        let mut custom=custom_fixture();
        custom.id = "long-custom".into();
        custom.name = "Long custom curve name that must wrap inside the catalogue".into();
        custom.builtin = false;
        snap.curves.push(custom);
        for draft in [false, true] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(1);
            if draft {
                state.curve_model.begin_new(&snap).expect("local draft");
                state.curve_text.sync(&state.curve_model);
            }
            let mut rt = Runtime::new(state, view, (720.0, 520.0), rune::Env::new(true, 1.0));
            rt.frame(0.0);
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).expect(key).rect;
            let page = rect("curves-page");
            let stage = rect("curve-stage");
            let plot = rect("curve-plot");
            assert_eq!(elements.iter().find(|e| e.key.as_deref() == Some("curves-page")).unwrap().scroll_axes, [false, true]);
            if draft{
                assert!(elements.iter().all(|e|e.key.as_deref()!=Some("curve-catalogue")),"draft should not bury chart beneath the catalogue");
                assert!(stage[1]<page[1]+140.,"draft stage starts near top: {stage:?} {page:?}");
            }else{
                let catalogue=rect("curve-catalogue");
                assert!(stage[1]>=catalogue[1]+catalogue[3],"narrow browsing stacks library and stage");
            }
            assert!(plot[2] > 450.0 && plot[2] / plot[3] <= 3.51, "narrow plot readable: {plot:?}");
            for e in elements {
                if e.rect[0] >= 0.0 && e.rect[2] > 0.0 {
                    assert!(e.rect[0] + e.rect[2] <= 721.0, "horizontal crop in draft={draft}: {:?} {:?} {:?}", e.key, e.text, e.rect);
                }
            }
            assert!(page[0] + page[2] <= 721.0, "page fits window: {page:?}");
            if draft {
                assert!(rt.state.curve_model.draft().is_some());
            }
        }
    }

    #[test]
    fn five_shape_starters_are_distinct_local_drafts_and_saved_custom_is_visible(){
        let mut snap=Snapshot::default();
        snap.curves=Curve::builtin_presets();
        snap.curves.push(custom_fixture());
        let mut state=State::from_preview_snapshot(snap.clone());state.page(1);
        let mut rt=Runtime::new(state,view,(1440.,900.),rune::Env::new(true,1.));rt.frame(0.);
        let keys=rt.elements().into_iter().filter_map(|e|e.key).filter(|k|k.starts_with("curve-starter-")).collect::<Vec<_>>();
        assert_eq!(keys.len(),5);
        for shape in CurveShape::ALL{
            let key=format!("curve-starter-{}",shape.label().to_ascii_lowercase());
            assert!(keys.contains(&key));
            rt.click(&key);rt.frame(0.2);
            let draft=rt.state.curve_model.draft().expect("starter opens inert draft");
            assert!(!draft.builtin&&draft.id.is_empty()&&draft.validate().is_ok());
            assert_eq!(draft.keyframes.len(),shape.normalized_points().len());
            assert!(rt.find("curve-run").is_none());
            assert_eq!(rt.state.bridge.pending_count(),0);
            assert_eq!(rt.state.bridge.snapshot().curves,snap.curves);
            rt.click("curve-cancel");rt.frame(0.4);
        }
        assert!(rt.find("curve-card-local-fixture").is_some());
    }

    #[test]
    fn chart_drag_updates_curve_and_cancel_rolls_back_without_device_requests(){
        let mut snap=Snapshot::default();snap.curves=vec![custom_fixture()];
        let mut state=State::from_preview_snapshot(snap.clone());state.page(1);
        state.curve_model.begin_new(&snap).expect("local draft");state.curve_text.sync(&state.curve_model);
        let mut rt=Runtime::new(state,view,(1440.,900.),rune::Env::new(true,1.));rt.frame(0.);
        let original=rt.state.curve_model.draft().unwrap().keyframes[1].clone();
        let rect=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("curve-plot")).unwrap().rect;
        let map=PlotMapping::new((rect[2],rect[3]),rt.state.curve_model.draft().unwrap().duration_s).unwrap();
        let origin=map.point(original.t,original.temp_f);
        let desired=map.point(original.t+3.,original.temp_f-15.);
        rt.pointer_down(rect[0]+origin[0],rect[1]+origin[1]);
        rt.pointer_move(rect[0]+desired[0],rect[1]+desired[1]);rt.frame(0.1);
        let moved=&rt.state.curve_model.draft().unwrap().keyframes[1];
        assert!((moved.t-original.t-3.).abs()<0.51&& (moved.temp_f-original.temp_f+15.).abs()<1.1,"actual {moved:?}");
        rt.cancel_pointer();rt.frame(0.2);
        assert_eq!(rt.state.curve_model.draft().unwrap().keyframes[1],original);
        assert!(!rt.state.curve_model.is_dragging());
        let desired=map.point(original.t+6.,original.temp_f+10.);
        rt.pointer_down(rect[0]+origin[0],rect[1]+origin[1]);
        rt.pointer_move(rect[0]+desired[0],rect[1]+desired[1]);rt.frame(0.3);
        rt.pointer_up(rect[0]+desired[0],rect[1]+desired[1]);rt.frame(0.4);
        let moved=&rt.state.curve_model.draft().unwrap().keyframes[1];
        assert!((moved.t-original.t-6.).abs()<0.51&& (moved.temp_f-original.temp_f-10.).abs()<1.1);
        assert!(!rt.state.curve_model.is_dragging());
        assert_eq!(rt.state.bridge.pending_count(),0);
        assert_eq!(rt.state.bridge.snapshot().curves,snap.curves);
    }

}
