#![cfg(target_os="windows")]
// Inert controlled DWM witness. No Dewpoint State, Store, BLE, microphone,
// user input, screen image, persistence, or personal pixels are captured.
// Samples are restricted to predetermined points in two overlapping, visible,
// same-process owned windows and rechecked before and after every point read.
// Run ONLY after separate approval; native host GPU/DWM is required.
use rune::{App,AppSpec,Color,Cx,El,MaterialParams,SystemMaterial,WindowOptions,WindowSpec,el};
use std::{thread,time::{Duration,Instant}};
type Hwnd=isize;
#[repr(C)]
#[derive(Clone,Copy,Default)]
struct Rect {l:i32,t:i32,r:i32,b:i32}
#[repr(C)]
#[derive(Clone,Copy)]
struct Point{x:i32,y:i32}
#[link(name="user32")]
unsafe extern "system" {
    fn FindWindowW(class:*const u16,title:*const u16)->Hwnd;
    fn GetWindowThreadProcessId(h:Hwnd,id:*mut u32)->u32;
    fn GetClientRect(h:Hwnd,rect:*mut Rect)->i32;
    fn ClientToScreen(h:Hwnd,p:*mut Point)->i32;
    safe fn GetForegroundWindow()->Hwnd;
    fn WindowFromPoint(p:Point)->Hwnd;
    fn GetDC(h:Hwnd)->isize;
    fn ReleaseDC(h:Hwnd,dc:isize)->i32;
    fn IsWindowVisible(h:Hwnd)->i32;
    fn SetWindowPos(h:Hwnd,after:Hwnd,x:i32,y:i32,w:i32,hgt:i32,flags:u32)->i32;
}
#[link(name="gdi32")]
unsafe extern "system" { fn GetPixel(dc:isize,x:i32,y:i32)->u32; }
#[link(name="dwmapi")]
unsafe extern "system" { safe fn DwmFlush()->i32; }
const BACK:&str="Dewpoint R5 inert material pattern";
const FRONT:&str="Dewpoint R5 inert material overlay";
const SIZE:(f32,f32)=(280.,140.);
const STRIPE:f32=8.;
const COLORS:[[[u8;3];2];2]=[
    [[18,26,42],[220,235,250]],
    [[135,16,12],[255,168,55]],
];
const WITNESS:[u8;3]=[245,210,20];
const MARGIN:[(f32,f32);6]=[(12.,70.),(276.,16.),(92.,8.),(92.,132.),(50.,22.),(226.,118.)];
const INTERIOR:[(f32,f32);14]=[(84.,70.),(92.,70.),(100.,70.),(108.,70.),(116.,70.),(124.,70.),(132.,70.),
    (140.,70.),(148.,70.),(156.,70.),(164.,70.),(172.,70.),(180.,70.),(188.,70.)];
const OPAQUE:(f32,f32)=(252.,70.);
fn color(rgb:[u8;3],a:u8)->Color { Color::srgba_u8(rgb[0],rgb[1],rgb[2],a) }
fn pattern(palette:&usize,_:&mut Cx<usize>)->El {
    let mut root=el().w_full().h_full();
    for i in 0..(SIZE.0/STRIPE) as usize {
        root=root.child(el().absolute(i as f32*STRIPE,0.).size(STRIPE,SIZE.1)
            .fill(color(COLORS[*palette][i%2],255)));
    }
    root
}
fn overlay(native:&bool,_:&mut Cx<bool>)->El {
    let card=el().absolute(48.,20.).size(180.,100.).radius(22.)
        .fill(color([22,30,42],36));
    let card=if *native {
        card.system_material_with(SystemMaterial::Backdrop,MaterialParams::new()
            .tint(color([22,30,42],255)).tint_opacity(0.08).luminosity_opacity(0.48).saturation(1.0))
    } else { card };
    el().w_full().h_full().fill(Color::TRANSPARENT).child(card)
        .child(el().absolute(240.,50.).size(30.,40.).fill(color(WITNESS,255)))
}
fn own_window(title:&str)->Option<Hwnd> {
    let title=title.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut pid=0;
    // SAFETY: local null-terminated title and PID output.
    unsafe {
        let h=FindWindowW(std::ptr::null(),title.as_ptr());
        if h==0 || GetWindowThreadProcessId(h,&mut pid)==0 || pid!=std::process::id()
            || IsWindowVisible(h)==0 {None} else {Some(h)}
    }
}
fn own_pid(h:Hwnd)->bool {
    let mut pid=0;
    // SAFETY: PID output valid; accepts only a current-process visible window.
    unsafe { h!=0 && GetWindowThreadProcessId(h,&mut pid)!=0 && pid==std::process::id() && IsWindowVisible(h)!=0 }
}
fn client(h:Hwnd)->Option<Rect> {
    let mut r=Rect::default();
    let mut p=Point{x:0,y:0};
    // SAFETY: current-process HWND verified immediately by caller.
    unsafe {
        if GetClientRect(h,&mut r)==0 || ClientToScreen(h,&mut p)==0 {return None;}
    }
    Some(Rect {l:p.x,t:p.y,r:p.x.checked_add(r.r)?,b:p.y.checked_add(r.b)?})
}
fn contains(r:Rect,p:Point)->bool {p.x>=r.l && p.x<r.r && p.y>=r.t && p.y<r.b}
fn point(f:Rect,xy:(f32,f32))->Point {
    Point{x:f.l+((f.r-f.l) as f32*xy.0/SIZE.0).floor() as i32,
        y:f.t+((f.b-f.t) as f32*xy.1/SIZE.1).floor() as i32}
}
fn allowed(back:Hwnd,front:Hwnd,p:Point)->bool {
    if !own_pid(back)||!own_pid(front){return false;}
    let Some(b)=client(back) else{return false;};
    let Some(f)=client(front) else{return false;};
    if !contains(b,p)||!contains(f,p){return false;}
    // SAFETY: pure point query; no input/activation.
    matches!(unsafe{WindowFromPoint(p)},h if h==back||h==front)
}
fn owned_pixel(back:Hwnd,front:Hwnd,p:Point)->Option<[u8;3]> {
    if !allowed(back,front,p){return None;}
    // SAFETY: a single predetermined owned-overlap point only. No screen image
    // or desktop scan. Discard immediately if either owner/visibility changes.
    let value=unsafe {
        let dc=GetDC(0);
        if dc==0{return None;}
        let value=GetPixel(dc,p.x,p.y);
        ReleaseDC(0,dc);
        value
    };
    if value==u32::MAX || !allowed(back,front,p){return None;}
    Some([value as u8,(value>>8)as u8,(value>>16)as u8])
}
struct Sample { margin:Vec<[u8;3]>,interior:Vec<[u8;3]>,opaque:[u8;3] }
fn sample()->Option<Sample> {
    let (b,f)=(own_window(BACK)?,own_window(FRONT)?);
    let fr=client(f)?;
    if fr.r-fr.l<240 || fr.b-fr.t<120{return None;}
    DwmFlush();
    let sample=|xy|owned_pixel(b,f,point(fr,xy));
    Some(Sample {
        margin:MARGIN.iter().copied().map(sample).collect::<Option<Vec<_>>>()?,
        interior:INTERIOR.iter().copied().map(sample).collect::<Option<Vec<_>>>()?,
        opaque:sample(OPAQUE)?,
    })
}
fn delta(a:[u8;3],b:[u8;3])->u32 {a.into_iter().zip(b).map(|(a,b)|u32::from(a.abs_diff(b))).sum()}
fn margin_clear(s:&Sample,palette:usize)->bool {
    s.margin.iter().zip(MARGIN).all(|(&actual,(x,_))|{
        let expected=COLORS[palette][((x/STRIPE).floor() as usize)%2];
        delta(actual,expected)<45
    })&&delta(s.opaque,WITNESS)<35
}
fn contrast(s:&Sample)->f64 {
    s.interior.windows(2).map(|pair|f64::from(delta(pair[0],pair[1]))).sum::<f64>()
        / (s.interior.len()-1) as f64
}
fn warm_axis(s:&Sample)->f64 {
    s.interior.iter().map(|p|f64::from(p[0])-f64::from(p[2])).sum::<f64>()/s.interior.len() as f64
}
fn difference(a:&Sample,b:&Sample)->f64 {
    a.interior.iter().zip(&b.interior).map(|(&x,&y)|f64::from(delta(x,y))).sum::<f64>()/a.interior.len() as f64
}
fn wait_for(palette:usize,require:impl Fn(&Sample)->bool)->Option<Sample>{
    let end=Instant::now()+Duration::from_secs(5);
    // Skip transient frames; only accept controlled margins/opaque witness and
    // the expected blur/fallback discriminator. Do not report unrelated pixels.
    while Instant::now()<end {
        if let Some(s)=sample(){if margin_clear(&s,palette)&&require(&s){return Some(s);}}
        thread::sleep(Duration::from_millis(120));
    }
    None
}
static OUTCOME:std::sync::atomic::AtomicU8=std::sync::atomic::AtomicU8::new(0);
fn main(){
    if !cfg!(feature="native-hud-material"){
        eprintln!("Build with --features native-hud-material; no native witness executed.");
        std::process::exit(2);
    }
    // Negative lane uses process-local RUNE_SYSTEM_MATERIAL=off, never OS settings.
    let fallback=std::env::var("RUNE_SYSTEM_MATERIAL").ok().as_deref()==Some("off");
    let foreground=GetForegroundWindow();
    rune::run_windows(move|displays|{
        let Some(display)=displays.iter().find(|d|d.primary).or_else(||displays.first()) else {
            return Vec::<rune::AnyWindowSpec>::new();
        };
        let ((x,y),(w,h))=display.work_area();
        let px=(f64::from(SIZE.0)*display.scale).round()as i32;
        let py=(f64::from(SIZE.1)*display.scale).round()as i32;
        if (w as i32)<px+40||(h as i32)<py+40{return Vec::<rune::AnyWindowSpec>::new();}
        let origin=(x+w as i32-px-20,y+h as i32-py-20);
        let opts=|transparent|WindowOptions::default().borderless(true).transparent(transparent)
            .position(origin).min_size(SIZE).max_size(SIZE).always_on_top(true)
            .windows(|win|win.no_activate(true).tool_window(true).skip_taskbar(true)
                .hide_native_border(true).undecorated_shadow(false));
        let back=App::new(AppSpec::new(BACK,SIZE,||0usize,pattern)).args(vec![]);
        let front=App::new(AppSpec::new(FRONT,SIZE,||false,overlay)).args(vec![]);
        let bh=back.handle();let fh=front.handle();
        thread::spawn(move||{
            let result=(||{
                let deadline=Instant::now()+Duration::from_secs(12);
                while Instant::now()<deadline&&(own_window(BACK).is_none()||own_window(FRONT).is_none()){
                    thread::sleep(Duration::from_millis(100));
                }
                let owned=own_window(FRONT)?;
                // SAFETY: current-process HWND only; no size/move/activation.
                if unsafe{SetWindowPos(owned,-1,0,0,0,0,0x1|0x2|0x10)}==0{return None;}
                let baseline=wait_for(0,|s|contrast(s)>150.)?;
                let base_contrast=contrast(&baseline);
                fh.update(|native,_|*native=true);
                let active=wait_for(0,|s|if fallback{
                    difference(s,&baseline)<30.&&(contrast(s)-base_contrast).abs()<35.
                }else{contrast(s)<base_contrast*0.65})?;
                bh.update(|palette,_|*palette=1);
                let changed=wait_for(1,|s|warm_axis(s)-warm_axis(&active)>25.)?;
                fh.update(|native,_|*native=false);
                let restored=wait_for(1,|s|contrast(s)>120.)?;
                let ratio=contrast(&active)/base_contrast;
                let ratio_after=contrast(&changed)/contrast(&restored);
                let mode_ok=if fallback{ratio>0.80&&ratio_after>0.80}else{ratio<0.65&&ratio_after<0.65};
                let focus_ok=GetForegroundWindow()==foreground;
                println!("controlled_mode={} contrast_before={base_contrast:.2} ratio={ratio:.3} ratio_changed={ratio_after:.3} warm_delta={:.2} margins_and_opaque=true focus_preserved={focus_ok}",if fallback{"fallback"}else{"requested-native"},warm_axis(&changed)-warm_axis(&active));
                Some(mode_ok&&focus_ok)
            })();
            println!("NATIVE_MATERIAL_WITNESS={result:?}");
            OUTCOME.store(if result==Some(true){1}else{2},std::sync::atomic::Ordering::Release);
            fh.quit();
        });
        vec![WindowSpec::from_app("back",back).options(opts(false)).into(),
            WindowSpec::from_app("front",front).options(opts(true)).into()]
    });
    if OUTCOME.load(std::sync::atomic::Ordering::Acquire)!=1 {std::process::exit(1);}
}
