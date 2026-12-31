use crate::{ca, palette::Palette};
use rune::{BackdropBlur, El, col};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glass([u8; 4]);

impl Glass {
    pub const DEFAULT: Self = Self([0, 0, 100, 60]);
    const LEGACY_DEFAULT: Self = Self([12, 20, 100, 60]);
    pub const MAX: [u8; 4] = [26, 100, 100, 100];
    const PRESETS: [[u8; 3]; 3] = [[0, 12, 26], [0, 20, 51], [0, 58, 100]];

    pub fn from_levels(levels: [u8; 3]) -> Self {
        levels.into_iter().enumerate().fold(Self::DEFAULT, |glass,(axis,level)| glass.with_level(axis,level))
    }

    pub fn level(self, axis: usize) -> Option<u8> {
        Self::PRESETS[axis].iter().position(|v| *v == self.0[axis]).map(|i| i as u8)
    }

    pub fn with_level(self, axis: usize, level: u8) -> Self {
        self.with_value(axis, Self::PRESETS[axis][level.min(2) as usize])
    }

    pub fn value(self, axis: usize) -> u8 { self.0[axis] }

    pub fn with_value(mut self, axis: usize, value: u8) -> Self {
        self.0[axis] = value.min(Self::MAX[axis]);
        self
    }

    pub fn decode(json: &str) -> Option<Self> {
        let raw: serde_json::Value = serde_json::from_str(json).ok()?;
        if raw.is_array() {
            let levels: [u8;3] = serde_json::from_value(raw).ok()?;
            return levels.iter().all(|v| *v <= 2).then(|| {
                let glass = Self::from_levels(levels);
                if glass == Self::LEGACY_DEFAULT { Self::DEFAULT } else { glass }
            });
        }
        let read = |key: &str, i: usize| {
            u8::try_from(raw[key].as_u64()?).ok().filter(|v| *v <= Self::MAX[i])
        };
        let glass = Self([read("blur_px",0)?, read("tint_percent",1)?, read("reflection_percent",2)?,
            if raw.get("refraction_percent").is_some() {read("refraction_percent",3)?} else {Self::DEFAULT.0[3]}]);
        // Migrate exact legacy defaults; new explicit choices retain values.
        Some(if raw.get("material_version").is_none() && glass == Self::LEGACY_DEFAULT { Self::DEFAULT } else { glass })
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .as_deref()
            .and_then(Self::decode)
            .unwrap_or(Self::DEFAULT)
    }

    pub fn save(self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        let body = serde_json::json!({"material_version":2,"blur_px":self.0[0],"tint_percent":self.0[1],"reflection_percent":self.0[2],"refraction_percent":self.0[3]});
        std::fs::write(&tmp, serde_json::to_vec(&body)?)?;
        std::fs::rename(tmp, path)
    }

    pub fn sigma(self) -> f32 { f32::from(self.0[0]) }
    pub fn tint(self) -> f32 { f32::from(self.0[1]) / 100. }
    pub(crate) fn is_clear_tint(self) -> bool { self.0[1] == 0 }
    pub fn light(self) -> f32 { f32::from(self.0[2]) / 100. }
}

pub(crate) fn inset_shadow(x: f32, y: f32, blur: f32, color: rune::Color) -> rune::Shadow {
    rune::Shadow {
        x,
        y,
        blur,
        color,
        inset: true,
        ..Default::default()
    }
}

#[cfg(test)]
fn atmospheric_alpha(p: Palette, alpha: f32) -> f32 {
    alpha * (p.atmosphere as f32 / 100.).clamp(0., 2.)
}

pub fn panel(p: Palette) -> El {
    let light = if p.high_contrast {0.}else{p.glass.light()};
    let pearl = p.pearl();
    let clear = p.glass.is_clear_tint();
    let edge_tint = 0xffffff;
    let shade = 0x000000;
    // Mount the optical surface and its contents in the same commit. Rune's
    // default insertion fade is 300ms and applies to a self-opacity effect,
    // making its refraction appear late even after surrounding controls land.
    let surface = col().radius(14.).mount_whole().transition(rune::Transition::none())
        .fill(ca(p.content_surface(), p.material_alpha(false)))
        .linear_gradient(2.35, [
            (0., ca(pearl, if clear { 0.002 + 0.002*light } else { 0.004 + 0.007*light })),
            (0.28, ca(edge_tint, if clear {0.}else{0.003})),
            (0.66, ca(p.content_surface(), if clear {0.}else{0.015})),
            (1., ca(shade, 0.06*p.glass.tint())),
        ])
        .border_linear_gradient(1., 2.32, [
            (0., ca(pearl, 0.03 + 0.22*light)),
            (0.12, ca(pearl, 0.025 + 0.10*light)),
            (0.42, ca(edge_tint, 0.05)),
            (0.76, ca(edge_tint, 0.025)),
            (1., ca(pearl, 0.025 + 0.13*light)),
        ])
        .box_shadow(inset_shadow(0., 1.0, 1.4,ca(pearl,0.05*light)))
        .box_shadow(inset_shadow(0., -1.1, 3.,ca(shade,0.10*light)));
    refract(surface,p)
}

pub fn chrome(p: Palette) -> El {
    let g = p.glass;
    let light = if p.high_contrast {0.}else{g.light()};
    let pearl = p.pearl();
    let clear = g.is_clear_tint();
    let edge_tint = 0xffffff;
    let shade = 0x000000;
    let surface = col().radius(20.).mount_whole().transition(rune::Transition::none())
        .fill(ca(p.chrome_surface(), p.material_alpha(true)))
        .linear_gradient(2.43, [
            (0., ca(pearl, if clear {0.002+0.002*light}else{0.006+0.006*light})),
            (0.19, ca(edge_tint, if clear {0.}else{0.005})),
            (0.55, ca(p.chrome_surface(), if clear {0.}else{0.015})),
            (0.87, ca(shade, if clear {0.}else{0.035})),
            (1., ca(shade, 0.08*g.tint())),
        ])
        .border_linear_gradient(1., 2.20, [
            (0., ca(pearl, 0.04 + 0.23*light)),
            (0.15, ca(pearl, 0.025 + 0.12*light)),
            (0.40, ca(edge_tint, 0.05)),
            (0.74, ca(edge_tint, 0.035)),
            (1., ca(pearl, 0.02 + 0.14*light)),
        ])
        .box_shadow(inset_shadow(0.,1.1,1.7,ca(pearl,0.065*light)))
        .box_shadow(inset_shadow(0.,-1.5,3.5,ca(shade,0.14*light)));
    refract(surface,p)
}

fn refract(surface: El, p: Palette) -> El {
    let g = p.glass;
    if p.high_contrast { return surface; }
    if let Some(data) = crate::glass_optics::panel_data(g) {
        surface.effect(crate::glass_optics::PANEL_MARK)
            .effect_data(data)
            .effect_backdrop(true)
            .effect_backdrop_bounded(true)
            .effect_backdrop_coalesce(true)
            .effect_bleed(crate::glass_optics::sample_bleed(data))
            .effect_applies_opacity(true)
            .effect_fallback(rune::Color::TRANSPARENT)
            // When a CPU renderer cannot execute the lens, preserve an
            // immediate neutral rim rather than introduce a tinted body.
            .effect_fallback_border(1.,ca(0xffffff,0.04+0.10*g.light()))
    } else {
        surface.backdrop_blur(BackdropBlur::new(g.sigma()).saturate(1.0).contrast(1.0))
    }
}

/// Selected functional glass visually nests inside its parent using a small
/// reflection, never another GPU optical pass or a pointer-hover scale lift.
pub fn lens(node: El, p: Palette) -> El {
    let light = if p.high_contrast {0.}else{p.glass.light()};
    let pearl = p.pearl();
    node.fill(ca(0x808080, 0.14))
        .linear_gradient(2.4, [
            (0., ca(pearl, 0.01 + 0.018 * light)),
            (0.65, ca(0xffffff, 0.0)),
            (1., ca(0x000000, 0.0)),
        ])
        .border_linear_gradient(1., 2.2,[(0.,ca(pearl,0.25+0.27*light)),(0.5,ca(pearl,0.18)),(1.,ca(pearl,0.16+0.14*light))])
        .box_shadow(inset_shadow(0., 0.8, 1.6, ca(pearl, 0.08+0.15*light)))
}

/// Independent, continuous HUD appearance. These are composited glass styles,
/// not a claim that the desktop behind the transparent window is blurred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudGlass {
    pub tint: u8,
    pub reflection: u8,
    pub native_blur_requested: bool,
}
impl HudGlass {
    pub const CLEAR: Self = Self { tint: 0, reflection: 70, native_blur_requested:false };
    pub const MICA: Self = Self { tint: 64, reflection: 20, native_blur_requested:false };
    pub const ACRYLIC: Self = Self { tint: 36, reflection: 48, native_blur_requested:false };
    pub const DEFAULT: Self = Self::CLEAR;
    pub const PRESETS: [(&str, Self); 3] = [
        ("Clear liquid", Self::CLEAR), ("Mica-like", Self::MICA),
        ("Acrylic-like", Self::ACRYLIC),
    ];

    pub fn decode(json: &str) -> Option<Self> {
        // Read the original two-value 1.0.1 preference unchanged; new data
        // adds one strictly validated request bit rather than a runtime claim.
        let (tint,reflection,native,legacy)=if let Ok([tint,reflection])=serde_json::from_str::<[u8;2]>(json) {
            (tint,reflection,0,true)
        } else if let Ok([tint,reflection,native])=serde_json::from_str::<[u8;3]>(json) {
            (tint,reflection,native,true)
        } else {
            let [tint,reflection,native,version]=serde_json::from_str::<[u8;4]>(json).ok()?;
            if version != 2 { return None; }
            (tint,reflection,native,false)
        };
        let tint=if legacy && tint==14 && reflection==70 && native==0 {0}else{tint};
        (tint<=100 && reflection<=100 && native<=1).then_some(Self {
            tint,reflection,native_blur_requested:native==1,
        })
    }
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().as_deref().and_then(Self::decode)
            .unwrap_or(Self::DEFAULT)
    }
    pub fn save(self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&[self.tint,self.reflection,u8::from(self.native_blur_requested),2])?)?;
        std::fs::rename(tmp, path)
    }
    pub const fn native_feature() -> bool { cfg!(all(target_os="windows",feature="native-hud-material")) }
    /// Exact zero/full tint preserve their previous composited appearance.
    /// Runtime DWM policy and surface admission remain authoritative.
    pub fn native_leaf_requested(self)->bool {
        Self::native_feature() && self.native_blur_requested && (1..100).contains(&self.tint)
    }
    pub fn same_style(self,other:Self)->bool { self.tint==other.tint && self.reflection==other.reflection }
    pub fn with_style(self,style:Self)->Self { Self { native_blur_requested:self.native_blur_requested,..style } }
    pub fn alpha(self) -> f32 { f32::from(self.tint.min(100)) / 100. }
    pub fn light(self) -> f32 { f32::from(self.reflection.min(100)) / 100. }
    pub fn with_drag(self, tint: bool, x: f32, width: f32) -> Self {
        if !x.is_finite() || !width.is_finite() || width <= 0. { return self; }
        let value = (100. * (x / width).clamp(0., 1.)).round() as u8;
        if tint { Self { tint: value, ..self } } else { Self { reflection: value, ..self } }
    }
}
/// Dedicated rounded leaf: native material opacity and authored tint fade
/// together, but sibling telemetry/text never inherits that opacity.
pub fn native_hud_leaf(glass:HudGlass, base:u32, size:(f32,f32), radius:f32, opacity:f32)->Option<El> {
    if !glass.native_leaf_requested() || !size.0.is_finite() || !size.1.is_finite()
        || size.0<=0. || size.1<=0. || !radius.is_finite() || !opacity.is_finite() {
        return None;
    }
    Some(rune::el().key("hud-native-material").absolute(0.,0.).size(size.0,size.1)
        .radius(radius).fill(ca(base,glass.alpha())).dim(opacity.clamp(0.,1.))
        .system_material_with(rune::SystemMaterial::Backdrop,
            rune::MaterialParams::new().tint(ca(base,1.)).tint_opacity(0.08)
                .luminosity_opacity(0.48).saturation(1.0)))
}
#[cfg(test)]
mod hud_glass_tests {
    use super::*;
    #[test]
    fn atmosphere_scales_only_authored_glass_gradient_alpha() {
        let mut p = crate::palette::THEMES[0];
        assert_eq!(atmospheric_alpha(p, 0.1), 0.1);
        p.atmosphere = 0;
        assert_eq!(atmospheric_alpha(p, 0.1), 0.);
        p.atmosphere = 200;
        assert_eq!(atmospheric_alpha(p, 0.1), 0.2);
        assert_eq!(p.base, crate::palette::THEMES[0].base);
    }
    #[test]
    fn default_and_legacy_glass_are_clear_but_new_explicit_density_is_preserved() {
        assert_eq!(Glass::DEFAULT.tint(), 0.);
        assert_eq!(Glass::DEFAULT.sigma(), 0.);
        assert_eq!(Glass::decode("[1,0,2]").unwrap().sigma(),12.);
        assert_eq!(Glass::decode("[1,1,2]"), Some(Glass::DEFAULT));
        assert_eq!(Glass::decode(r#"{"blur_px":12,"tint_percent":20,"reflection_percent":100,"refraction_percent":60}"#), Some(Glass::DEFAULT));
        assert_eq!(Glass::decode(r#"{"material_version":2,"blur_px":12,"tint_percent":20,"reflection_percent":100,"refraction_percent":60}"#), Some(Glass::LEGACY_DEFAULT));
        assert_eq!(Glass::decode("[1,2,2]"), Some(Glass::from_levels([1,2,2])));
        let root = std::env::temp_dir().join(format!("dewpoint-clear-glass-test-{}", std::process::id()));
        let path = root.join("glass.json");
        Glass::LEGACY_DEFAULT.save(&path).unwrap();
        assert_eq!(Glass::load(&path),Glass::LEGACY_DEFAULT);
        let hud = HudGlass { tint:14, ..HudGlass::CLEAR };
        let hud_path=root.join("hud-glass.json");
        hud.save(&hud_path).unwrap();
        assert_eq!(HudGlass::load(&hud_path),hud);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(hud_path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn neutral_material_paint_survives_palette_changes_and_respects_high_contrast() {
        use rune::{Cx,Env,Runtime,el};
        fn view(p:&Palette,_:&mut Cx<Palette>)->El {
            col().size(250.,200.).gap(6.)
                .child(panel(*p).key("panel").size(200.,60.))
                .child(chrome(*p).key("chrome").size(200.,60.))
                .child(lens(el(),*p).key("selected").size(200.,28.))
                .child(el().key("inset").size(200.,28.).fill(p.inset_surface()))
        }
        for theme in [crate::palette::THEMES[0],crate::palette::THEMES[12]] {
            let mut rt=Runtime::new(theme,view,(250.,200.),Env::new(true,1.));
            rt.frame(0.);
            for key in ["panel","chrome","selected","inset"] {
                let e=rt.elements().into_iter().find(|e|e.key.as_deref()==Some(key)).unwrap();
                assert_eq!(e.fill.r,e.fill.g,"{key} adds chroma");
                assert_eq!(e.fill.g,e.fill.b,"{key} adds chroma");
                if matches!(key,"panel"|"chrome"){assert_eq!(e.fill.a,0.,"clear backing is transparent");}
            }
            rt.update(|p,tx|{p.high_contrast=true;tx.instant();});rt.frame(0.3);rt.frame(0.6);
            for key in ["panel","chrome"] {
                let e=rt.elements().into_iter().find(|e|e.key.as_deref()==Some(key)).unwrap();
                assert_eq!(e.fill.a,1.,"high contrast {key} keeps an opaque base");
            }
        }
    }
    #[test]
    fn hud_glass_presets_are_distinct_and_clear_is_transparent() {
        assert!(HudGlass::CLEAR.alpha() < HudGlass::ACRYLIC.alpha());
        assert!(HudGlass::ACRYLIC.alpha() < HudGlass::MICA.alpha());
        assert_eq!(HudGlass::CLEAR.alpha(), 0.);
        assert_eq!(HudGlass::decode("[14,70,0]"), Some(HudGlass::CLEAR));
        assert_eq!(HudGlass::decode("[14,70,0,2]").unwrap().tint, 14);
        assert_eq!(HudGlass::MICA.light(), 0.2);
        assert_eq!(HudGlass::decode("[14,70]"), Some(HudGlass::CLEAR));
        assert_eq!(HudGlass::decode("[101,70]"), None);
        assert_eq!(HudGlass::decode("[14,256]"), None);
        assert_eq!(HudGlass::decode("[14,70,22]"), None);
    }
    #[test]
    fn hud_glass_slider_clamps_and_preserves_other_axis() {
        let g = HudGlass::CLEAR;
        assert_eq!(g.with_drag(true, 35., 100.), HudGlass { tint:35, reflection:70, native_blur_requested:false });
        assert_eq!(g.with_drag(false, -1., 100.).reflection, 0);
        assert_eq!(g.with_drag(false, 200., 100.).reflection, 100);
        assert_eq!(g.with_drag(true, f32::NAN, 100.), g);
        assert_eq!(g.with_drag(false, 20., 0.), g);
    }
    #[test]
    fn native_material_request_survives_style_and_sliders_but_migrates_old_file_off() {
        let old=HudGlass::decode("[14,70]").unwrap();
        assert!(!old.native_blur_requested);
        let new=HudGlass::decode("[14,70,1]").unwrap();
        assert!(new.native_blur_requested);
        assert_eq!(new.native_leaf_requested(),HudGlass::native_feature());
        assert!(!new.same_style(old));
        assert_eq!(old.tint,0);
        assert_eq!(new.tint,14);
        assert!(new.with_style(HudGlass::MICA).native_blur_requested);
        assert!(new.with_drag(false,50.,100.).native_blur_requested);
        assert!(!new.with_drag(true,0.,100.).native_leaf_requested());
        assert!(!new.with_drag(true,100.,100.).native_leaf_requested());
        assert!(HudGlass::decode("[14,70,2]").is_none());
    }

    #[cfg(all(target_os="windows",feature="native-hud-material"))]
    #[test]
    fn native_leaf_headless_fallback_is_scoped_and_exact() {
        use rune::{Cx,Env,Runtime,el};
        let requested=HudGlass {tint:14,native_blur_requested:true,..HudGlass::CLEAR};
        fn view(glass:&HudGlass,_:&mut Cx<HudGlass>)->El {
            let card=el().absolute(6.,6.).size(458.,76.).radius(22.);
            let card=if let Some(leaf)=native_hud_leaf(*glass,0x0b0a16,(458.,76.),22.,0.35) {
                card.child(leaf)
            } else {card.fill(ca(0x0b0a16,glass.alpha()*0.35))};
            el().w_full().h_full().child(card.child(el().key("telemetry").absolute(20.,20.)
                .size(16.,16.).fill(rune::Color::WHITE)))
        }
        let mut rt=Runtime::new(requested,view,(470.,88.),Env::new(true,1.));
        rt.set_transparent(true);
        rt.frame(0.);
        assert_eq!(rt.clear_color(),[0.;4]);
        let materials=rt.system_materials();
        assert_eq!(materials.len(),1);
        assert_eq!(materials[0].rect,[6.,6.,458.,76.]);
        assert_eq!(materials[0].radius,22.);
        assert!((materials[0].opacity-0.35).abs()<0.001);
        assert!(rt.instances().iter().any(|i|i.rect==materials[0].rect &&
            (i.fill[3]-0.14*0.35).abs()<0.001),"exact authored fallback alpha");
        assert_eq!(rt.elements().into_iter().find(|e|e.key.as_deref()==Some("telemetry")).unwrap().opacity,1.);
        assert!(native_hud_leaf(requested.with_drag(true,0.,100.),0,(458.,76.),22.,0.35).is_none());
    }

}

#[cfg(test)]
mod hover_paint_tests {
    use super::*;
    use rune::{Color, Cx, Env, Runtime, el, row};

    fn card_order(rt: &Runtime<()>, key: &str) -> usize {
        let rect = rt.elements().into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect;
        rt.instances().iter().rposition(|instance| {
            instance.rect.iter().zip(rect).all(|(a, b)| (*a - b).abs() < 0.5)
        }).unwrap_or_else(|| panic!("missing paint for {key}: {rect:?}"))
    }

    #[test]
    fn glass_material_and_contents_mount_on_first_input_frame() {
        fn view(shown: &bool, _: &mut Cx<bool>) -> El {
            let p = Palette { glass: Glass::DEFAULT, ..crate::palette::THEMES[0] };
            let mut body = col().size(400., 280.).gap(8.)
                .child(el().key("reveal").size(100., 30.).on_press(|shown: &mut bool| *shown = true));
            if *shown {
                body = body
                    .child(panel(p).key("new-panel").size(240., 80.)
                        .child(rune::text("New panel content").key("new-panel-text")))
                    .child(chrome(p).key("new-chrome").size(240., 80.)
                        .child(rune::text("New chrome content").key("new-chrome-text")))
                    // Prior behavior control: a regular material effect slot
                    // with Rune's default animated insertion.
                    .child(refract(col().radius(14.), p).key("default-fade").size(240., 60.));
            }
            body
        }
        let mut rt = Runtime::new(false, view, (400., 280.), Env::new(true, 1.));
        rt.frame(0.);
        let (x, y) = rt.find("reveal").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.);
        assert!(rt.state);
        let opacity = |rt: &Runtime<bool>, key: &str| -> Option<f32> {
            let rect = rt.elements().into_iter().find(|e|e.key.as_deref()==Some(key)).unwrap().rect;
            rt.effect_slots().find(|slot| crate::glass_optics::is_panel_mark(Some(slot.mark))
                && slot.rect.iter().zip(rect).all(|(a,b)| (*a-b).abs()<0.5))
                .map(|slot| slot.opacity)
        };
        for key in ["new-panel","new-chrome"] {
            assert!(opacity(&rt,key).is_some_and(|a| a >= 0.999), "{key} must submit its full lens on the first input frame: {:?}", opacity(&rt,key));
        }
        for key in ["new-panel-text","new-chrome-text"] {
            let node = rt.elements().into_iter().find(|e|e.key.as_deref()==Some(key)).unwrap();
            assert!(node.opacity >= 0.999, "{key} must land with its optical surface");
        }
        assert!(opacity(&rt,"default-fade").is_none_or(|a| a < 0.999),
            "control must still reproduce Rune's default delayed material insertion");
        // No deferred warmup, no repeated effect scheduling for the material;
        // same slot and final opacity once other ordinary motion settles.
        rt.frame(0.6);
        for key in ["new-panel","new-chrome","default-fade"] {
            assert!(opacity(&rt,key).is_some_and(|a| a >= 0.999), "{key} lost its lens");
        }
    }

    #[test]
    fn static_glass_card_does_not_reorder_or_scale_on_hover() {
        fn view(_: &(), _: &mut Cx<()>) -> El {
            let p = Palette { glass: Glass::from_levels([0, 0, 0]), ..crate::palette::THEMES[0] };
            row().size(400., 140.)
                .child(col().key("left-column").size(200., 140.).padding(12.)
                    .child(panel(p).key("hover-card").size(176., 116.)))
                .child(col().key("right-column").size(200., 140.).padding(12.)
                    .child(el().key("later-content").size(176., 116.).fill(Color::BLACK)))
        }

        let mut rt = Runtime::new((), view, (400., 140.), Env::new(true, 1.));
        rt.frame(0.);
        let baseline_card = card_order(&rt, "hover-card");
        let baseline_later = card_order(&rt, "later-content");
        assert!(baseline_card < baseline_later,
            "unhovered left column paints before later column subtree");
        let (x, y) = rt.find("hover-card").expect("card hit target");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        rt.frame(0.2);
        let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("hover-card")).unwrap();
        assert!((card.scale - 1.).abs() < 0.00001, "passive card stays at rest: {card:?}");
        assert!(card_order(&rt, "hover-card") < card_order(&rt, "later-content"),
            "passive card preserves its original paint order");
        rt.pointer_move(2., 2.);
        rt.frame(0.4);
        rt.frame(0.8);
        assert!(card_order(&rt, "hover-card") < card_order(&rt, "later-content"),
            "paint order stays stable after pointer leave");
    }

    #[test]
    fn shared_glass_panel_has_no_outer_shadow_or_hover_scale() {
        fn view(_: &(), _: &mut Cx<()>) -> El {
            let p = Palette { glass: Glass::from_levels([0, 0, 0]), ..crate::palette::THEMES[0] };
            col().size(260., 160.).padding(12.)
                .child(panel(p).key("glass-card").grow(1.).w_full())
        }
        let mut rt = Runtime::new((), view, (260., 160.), Env::new(true, 1.));
        rt.frame(0.);
        let pose = rt.presented_pose("glass-card").expect("glass card pose");
        assert!(!pose.shadows().is_empty(), "inset glass layers remain");
        assert!(pose.shadows().iter().all(|shadow| shadow.inset),
            "shared panel draws no outer contact or ambient shadow: {:?}", pose.shadows());
        let (x, y) = rt.find("glass-card").expect("glass card hit target");
        rt.pointer_move(x, y);
        rt.frame(0.0);
        rt.frame(0.2);
        let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("glass-card")).unwrap();
        assert!((card.scale - 1.).abs() < 0.00001,
            "panel does not rise or scale on pointer hover: {}", card.scale);
    }

    #[test]
    fn glass_card_hover_keeps_static_fill_and_reflective_border() {
        fn view(_: &(), _: &mut Cx<()>) -> El {
            // Full reflection is the strongest case for the old white flash.
            let p = Palette { glass: Glass::from_levels([0, 1, 2]), ..crate::palette::THEMES[0] };
            col().size(260., 160.).padding(12.)
                .child(panel(p).key("stable-glass").grow(1.).w_full())
        }
        let mut rt = Runtime::new((), view, (260., 160.), Env::new(true, 1.));
        let surface = |rt: &Runtime<()>| {
            let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("stable-glass")).unwrap();
            // Compare the emitted card-sized paint records, ignoring the tiny
            // intentional geometry lift. The element's authored border alone
            // would not detect a hovered solid-color override.
            let colors: Vec<_> = rt.instances().iter().filter(|instance| {
                (0..2).all(|axis| {
                    let rect = instance.rect;
                    ((rect[axis] + rect[axis+2]/2.) - (card.rect[axis] + card.rect[axis+2]/2.)).abs() < 0.5
                        && (rect[axis+2]-card.rect[axis+2]).abs() < card.rect[axis+2]*0.025
                })
            }).map(|instance| (instance.fill, instance.border)).collect();
            assert!(!colors.is_empty(), "glass card must still paint");
            (card.effective_fill, colors, card.scale)
        };
        rt.frame(0.);
        let (rest_fill, rest_colors, _) = surface(&rt);
        let (x,y) = rt.find("stable-glass").unwrap();
        rt.pointer_move(x,y);
        rt.frame(0.);
        rt.frame(0.2);
        let (hover_fill, hover_colors, hover_scale) = surface(&rt);
        assert!((hover_scale - 1.).abs() < 0.00001, "passive geometry stays static");
        assert_eq!(rest_fill, hover_fill, "hover does not brighten the glass fill");
        assert_eq!(rest_colors, hover_colors, "hover preserves the static glass paint colors");
    }

    #[test]
    fn opt_in_clickable_glass_can_still_paint_over_later_sibling() {
        fn view(_: &(), _: &mut Cx<()>) -> El {
            let p = Palette { glass: Glass::from_levels([0, 0, 0]), ..crate::palette::THEMES[0] };
            col().size(180., 100.)
                .child(panel(p).key("hover-card").absolute(10., 10.).size(100., 80.)
                    .role("button").focusable(true).on_press(|_: &mut ()| {})
                    .fill(Color::WHITE).hover_scale(1.1).paint_order(1)
                    .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT))
                .child(el().key("later-content").absolute(105., 10.).size(60., 80.).fill(Color::BLACK))
        }

        let mut rt = Runtime::new((), view, (180., 100.), Env::new(true, 1.));
        rt.frame(0.);
        let (x, y) = rt.find("hover-card").expect("card hit target");
        rt.pointer_move(x, y);
        rt.frame(0.);

        let card = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("hover-card")).unwrap();
        assert!(card.scale > 1., "hover scale is active: {card:?}");
        assert!(card.rect[0] + card.rect[2] > 105., "hovered card overlaps later content: {:?}", card.rect);
        assert!(card_order(&rt, "hover-card") > card_order(&rt, "later-content"),
            "hovered glass card must paint over later sibling content");
    }
}
