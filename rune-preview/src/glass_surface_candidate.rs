use crate::{ca, mix, palette::Palette};
use rune::{BackdropBlur, El, col};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glass(pub [u8; 3]);

impl Glass {
    pub const DEFAULT: Self = Self([1, 1, 2]);

    pub fn decode(json: &str) -> Option<Self> {
        let levels = serde_json::from_str::<[u8; 3]>(json).ok()?;
        levels.iter().all(|v| *v <= 2).then_some(Self(levels))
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
        std::fs::write(&tmp, serde_json::to_vec(&self.0)?)?;
        std::fs::rename(tmp, path)
    }

    pub fn sigma(self) -> f32 {
        [0., 12., 26.][self.0[0] as usize]
    }

    pub fn tint(self) -> f32 {
        [0.04, 0.20, 0.51][self.0[1] as usize]
    }

    pub fn light(self) -> f32 {
        [0.12, 0.58, 1.][self.0[2] as usize]
    }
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

fn atmospheric_alpha(p: Palette, alpha: f32) -> f32 {
    alpha * (p.atmosphere as f32 / 100.).clamp(0., 2.)
}

pub fn panel(p: Palette) -> El {
    let g = p.glass;
    let l = g.light();
    let pearl = p.pearl();
    // Passive cards are static glass; neither their color nor geometry is a
    // pointer affordance. Real controls opt into feedback independently.
    let surface = col()
        .radius(24.)
        .fill(ca(mix(p.base, 0x060914, 0.70), (g.tint()+0.09).min(1.)))
        .linear_gradient(
            2.45,
            [
                (0., ca(pearl, 0.06 + 0.12 * l)),
                (0.07, ca(pearl, 0.03 + 0.06 * l)),
                (0.18, ca(p.tint, atmospheric_alpha(p, 0.05 + 0.07 * l))),
                (0.42, ca(mix(p.base, 0x060914, 0.50), 0.05)),
                (0.70, ca(p.blooms[0], atmospheric_alpha(p, 0.03 + 0.02 * l))),
                (0.89, ca(p.secondary, atmospheric_alpha(p, 0.035 + 0.03 * l))),
                (1., ca(pearl, 0.035 + 0.08 * l)),
            ],
        )
        .border_linear_gradient(
            1.,
            2.2,
            [
                (0., ca(pearl, 0.14 + 0.34 * l)),
                (0.14, ca(pearl, 0.08 + 0.10 * l)),
                (0.34, ca(p.tint, atmospheric_alpha(p, 0.06))),
                (0.58, ca(p.secondary, atmospheric_alpha(p, 0.08 + 0.06 * l))),
                (0.82, ca(p.primary, atmospheric_alpha(p, 0.05 + 0.05 * l))),
                (1., ca(pearl, 0.10 + 0.22 * l)),
            ],
        )
        .box_shadow(inset_shadow(0., 1.2, 1.4, ca(pearl, 0.10 + 0.28 * l)))
        .box_shadow(inset_shadow(0., 2., 6., ca(0x030512, 0.08 + 0.06 * l)))
        .box_shadow(inset_shadow(0., -1.2, 2.6, ca(p.primary, 0.05 + 0.10 * l)));
    // The shared large-card material uses Rune's actual sampled backdrop lens.
    // The strongest frost choice retains its original blur-only path: a wide
    // optical sampling halo there would cost more without perceptible refraction.
    if let Some(data) = crate::glass_optics::panel_data(g) {
        surface
            .effect(crate::glass_optics::PANEL_MARK)
            .effect_data(data)
            .effect_backdrop(true)
            .effect_backdrop_bounded(true)
            .effect_backdrop_coalesce(true)
            .effect_bleed(crate::glass_optics::sample_bleed(data))
            .effect_applies_opacity(true)
            .effect_fallback(rune::Color::TRANSPARENT)
    } else {
        surface.backdrop_blur(BackdropBlur::new(g.sigma()).saturate(1.34).contrast(1.018))
    }
}

pub fn lens(node: El, p: Palette) -> El {
    let l = p.glass.light();
    let pearl = p.pearl();
    let hover_enter = rune::Curve::tween(0.15, rune::Easing::EASE_OUT);
    let hover_exit = rune::Curve::tween(0.24, rune::Easing::EASE_IN_OUT);
    let node = node
        .fill(ca(p.primary, 0.125 + 0.035 * l))
        .linear_gradient(
            2.75,
            [
                (0., ca(pearl, 0.06 + 0.20 * l)),
                (0.18, ca(p.primary, 0.07 + 0.08 * l)),
                (0.48, ca(p.tint, 0.045 + 0.03 * l)),
                (0.80, ca(p.secondary, 0.035 + 0.04 * l)),
                (1., ca(p.primary, 0.12 + 0.10 * l)),
            ],
        )
        .border_linear_gradient(
            1.,
            2.10,
            [
                (0., ca(pearl, 0.18 + 0.48 * l)),
                (0.16, ca(pearl, 0.12 + 0.22 * l)),
                (0.40, ca(p.tint, 0.08)),
                (0.66, ca(p.primary, 0.12 + 0.06 * l)),
                (0.88, ca(pearl, 0.10 + 0.28 * l)),
                (1., ca(pearl, 0.14 + 0.34 * l)),
            ],
        )
        .box_shadow(inset_shadow(0.5, 1.2, 1.4, ca(pearl, 0.12 + 0.30 * l)))
        .box_shadow(inset_shadow(0., 2.5, 7., ca(0x030512, 0.08 + 0.05 * l)))
        .box_shadow(inset_shadow(-0.8, -1.4, 3., ca(p.primary, 0.10 + 0.14 * l)))
        .shadow(2., 7., ca(0x030615, 0.20 + 0.06 * l))
        .hover_border(ca(pearl, 0.28 + 0.34 * l))
        .hover_brightness(1.03)
        .hover_scale(1.005)
        .paint_order(1)
        .hover_motion(hover_enter, hover_exit)
        .hover_motion_within(hover_enter, hover_exit);
    if p.glass.sigma() > 0. {
        node.backdrop_blur(BackdropBlur::new(p.glass.sigma() * 0.55).saturate(1.42).contrast(1.02))
    } else {
        node
    }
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
    pub const CLEAR: Self = Self { tint: 14, reflection: 70, native_blur_requested:false };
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
        let (tint,reflection,native)=if let Ok([tint,reflection])=serde_json::from_str::<[u8;2]>(json) {
            (tint,reflection,0)
        } else {
            let [tint,reflection,native]=serde_json::from_str::<[u8;3]>(json).ok()?;
            (tint,reflection,native)
        };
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
        std::fs::write(&tmp, serde_json::to_vec(&[self.tint,self.reflection,u8::from(self.native_blur_requested)])?)?;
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
    fn hud_glass_presets_are_distinct_and_clear_is_transparent() {
        assert!(HudGlass::CLEAR.alpha() < HudGlass::ACRYLIC.alpha());
        assert!(HudGlass::ACRYLIC.alpha() < HudGlass::MICA.alpha());
        assert_eq!(HudGlass::CLEAR.alpha(), 0.14);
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
        assert!(new.same_style(old));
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
        let requested=HudGlass {native_blur_requested:true,..HudGlass::CLEAR};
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
    fn static_glass_card_does_not_reorder_or_scale_on_hover() {
        fn view(_: &(), _: &mut Cx<()>) -> El {
            let p = Palette { glass: Glass([0, 0, 0]), ..crate::palette::THEMES[0] };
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
            let p = Palette { glass: Glass([0, 0, 0]), ..crate::palette::THEMES[0] };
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
            let p = Palette { glass: Glass([0, 1, 2]), ..crate::palette::THEMES[0] };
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
            let p = Palette { glass: Glass([0, 0, 0]), ..crate::palette::THEMES[0] };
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
