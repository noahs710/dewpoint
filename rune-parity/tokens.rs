// Source-derived, backend-independent appearance tokens. Colors are straight sRGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u8,pub u8,pub u8,pub u8);
pub const fn rgb(hex:u32)->Color { Color((hex>>16) as u8,(hex>>8) as u8,hex as u8,255) }
pub const WHITE:Color=rgb(0xffffff);
pub const BLACK:Color=rgb(0);
pub const TEXT:Color=rgb(0xf7f7fc);
pub const MUTED:Color=rgb(0xc4ccde);
pub const DIM:Color=rgb(0xaab4c8);
pub const INK:Color=rgb(0x0c1105);
pub const GOLD:Color=rgb(0xffd36e);
pub const PINK:Color=rgb(0xff8dc7);
pub const RED:Color=rgb(0xff6b7d);
pub const GREEN:Color=rgb(0x5fe6a0);
pub const BLUE:Color=rgb(0x6fa0ff);
pub const SILVER:Color=rgb(0xcbd3e8);
pub const BRONZE:Color=rgb(0xe6a074);
pub const PLATINUM:Color=rgb(0xc9bfff);
pub const MAGENTA:Color=rgb(0xff5cb0);
#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
 pub id:&'static str,pub name:&'static str,pub detail:&'static str,pub primary:Color,pub secondary:Color,pub iris:Color,pub base:Color,pub bottom:Color,pub tint:Color,pub blooms:[Color;3]
}
macro_rules! palette {
 ($id:literal,$name:literal,$detail:literal,$p:expr,$s:expr,$i:expr,$base:expr,$bottom:expr,$tint:expr,$b1:expr,$b2:expr,$b3:expr)=> {
 ThemePalette{id:$id,name:$name,detail:$detail,primary:rgb($p),secondary:rgb($s),iris:rgb($i),base:rgb($base),bottom:rgb($bottom),tint:rgb($tint),blooms:[rgb($b1),rgb($b2),rgb($b3)]}
 };
}
pub static THEMES:[ThemePalette;16]=[
    palette!("aurora", "Dewpoint Aurora", "Signature lime / cool ink", 0xd3f57c, 0x79e8e4, 0xbca3ff, 0x06060c, 0x0b0a16, 0xe0ebff, 0x6270e8, 0x48b0be, 0xa978d5),
    palette!("nord", "Nordic Frost", "Nord-inspired glacial blue", 0x88d8e2, 0xb9dcea, 0xaebdeb, 0x0b1220, 0x162334, 0xd4e9f7, 0x5687a8, 0x598faa, 0x7b89b1),
    palette!("tokyo-night", "Tokyo Night", "Indigo city after rain", 0x9ebaff, 0x84e4f5, 0xd0adff, 0x0b1020, 0x171731, 0xe2ddff, 0x5369d7, 0x468aa6, 0x8857c7),
    palette!("mocha", "Mocha Dream", "Catppuccin-inspired pastels", 0xf5c2e7, 0x9ce6d4, 0xcbb0ff, 0x161222, 0x231a33, 0xf0dff7, 0xb67bbf, 0x63a7a0, 0x8064b0),
    palette!("dracula", "Night Ritual", "Dracula-inspired violet and mint", 0xc6a5ff, 0x82edbf, 0xff9edd, 0x100b1e, 0x1f1734, 0xf0e1ff, 0x744cb0, 0x53a08c, 0xae548e),
    palette!("solarized", "Solarized Deep", "Petrol glass and mellow amber", 0xf6d28d, 0x8cdad6, 0xaab7ff, 0x061b20, 0x0c272f, 0xd6eadf, 0x35848a, 0x426f8d, 0xb18a4b),
    palette!("gruvbox", "Retro Ember", "Gruvbox-inspired vintage warmth", 0xf9c377, 0xa6dcab, 0xe1a6d5, 0x1a120d, 0x2a1f15, 0xf5e6cf, 0xb47148, 0x6e9b69, 0xb48f48),
    palette!("oceanic", "Oceanic Glass", "Material-inspired midnight teal", 0x8cf2dd, 0x91cff8, 0xb8baff, 0x06141b, 0x10272f, 0xcee9eb, 0x387ca1, 0x40b39d, 0x5968b1),
    palette!("graphite", "Graphite", "Monochrome architectural glass", 0xe4e8ee, 0xc9d8e7, 0xc6c9d8, 0x0c0d10, 0x1a1c23, 0xe4e9ed, 0x606e86, 0x657580, 0x79808e),
    palette!("rose", "Rose Quartz", "Dusty rose and warm champagne", 0xffb8d3, 0xffdead, 0xe6baff, 0x190b17, 0x281827, 0xffe0ec, 0xc26389, 0xc88970, 0x9764b3),
    palette!("forest", "Forest Mist", "Botanical green and soft sage", 0xb5f1a1, 0x84d8c6, 0xe0dfa4, 0x08150f, 0x17281b, 0xe2f3df, 0x6aa85a, 0x399782, 0x869655),
    palette!("ember", "Ember Glass", "Burnished copper and honey", 0xffbc7c, 0xffdab0, 0xffa4b9, 0x190d0b, 0x2c1817, 0xffe8d8, 0xbc613f, 0xb68a48, 0xb35569),
    palette!("vaporwave", "Vaporwave", "Neon magenta / digital cyan", 0xffa5ea, 0x7ff1f1, 0xc3acff, 0x130b24, 0x25143b, 0xf3dcff, 0xbc48b6, 0x4eabb7, 0x7c56d1),
    palette!("lavender", "Lavender Haze", "Soft lilac and moonlight", 0xe1c1ff, 0xaedfdc, 0xc2b5fb, 0x121021, 0x221c34, 0xeddefa, 0x875fc5, 0x6aa9b2, 0x9d7ab3),
    palette!("sapphire", "Sapphire", "Electric blue / icy cyan", 0x9dc4ff, 0x7fe6ff, 0xa8b6ff, 0x070e21, 0x101d37, 0xe0edff, 0x3c6acb, 0x398fac, 0x5b70c5),
    palette!("jade", "Jade & Gold", "Polished jade and warm metal", 0xa7f2cc, 0xf2da8a, 0xa9d9ec, 0x081714, 0x162b25, 0xe0f0df, 0x3a9d75, 0xb59b4c, 0x5194a1),
];
pub fn theme(key:&str)-> &'static ThemePalette { THEMES.iter().find(|t|t.id==key).unwrap_or(&THEMES[0]) }
pub fn mix(a:Color,b:Color,t:f32)->Color {
 let t=t.clamp(0.,1.);
 let l=|a:u8,b:u8| (a as f32+(b as f32-a as f32)*t).round().clamp(0.,255.) as u8;
 Color(l(a.0,b.0),l(a.1,b.1),l(a.2,b.2),l(a.3,b.3))
}
pub fn alpha(c:Color,a:f32)->Color {Color(c.0,c.1,c.2,((c.3 as f32/255.)*a.clamp(0.,1.)*255.).round() as u8)}
pub fn tinted_glass(p:&ThemePalette, opacity:u8, whitening:f32)->Color {
 let c=mix(p.tint,WHITE,whitening); Color(c.0,c.1,c.2,opacity)
}
impl ThemePalette {
 pub fn glass_fill(&self)->Color {tinted_glass(self,23,0.12)}
 pub fn glass_fill_hi(&self)->Color {tinted_glass(self,34,0.23)}
 pub fn glass_border(&self)->Color {tinted_glass(self,48,0.20)}
 pub fn glass_border_soft(&self)->Color {tinted_glass(self,25,0.08)}
 pub fn field_fill(&self)->Color {alpha(mix(self.base,BLACK,0.22),0.58)}
 pub fn hud_fill(&self)->Color {mix(self.bottom,self.tint,0.035)}
 pub fn window_fill(&self)->Color {mix(self.bottom,self.tint,0.075)}
 pub fn temp_color(&self,t:f32)->Color {
 let t=t.clamp(0.,1.);
 if t<0.33 {mix(self.secondary,self.primary,t/0.33)} else if t<0.68 {mix(self.primary,GOLD,(t-0.33)/0.35)} else {mix(GOLD,PINK,(t-0.68)/0.32)}
 }
}
// All dimensions are logical points, not pixels. Insets are L,T,R,B.
pub const MAIN_SIZE:[f32;2]=[1440.,900.];
pub const MAIN_MIN:[f32;2]=[1180.,760.];
pub const SIDEBAR_WIDTH:f32=244.;
pub const SIDEBAR_PANEL_INSET:f32=10.;
pub const SIDEBAR_CONTENT_INSET:[f32;2]=[12.,14.];
pub const SIDEBAR_RADIUS:f32=28.;
pub const SIDEBAR_FILL:Color=Color(9,11,23,148);
pub const SIDEBAR_FOOTER_HEIGHT:f32=128.;
pub const SIDEBAR_HINTS_HEIGHT:f32=116.;
pub const TOPBAR_HEIGHT:f32=84.;
pub const TOPBAR_INSETS:[f32;4]=[24.,14.,26.,4.];
pub const CONTENT_INSETS:[f32;4]=[26.,8.,26.,18.];
pub const CARD_RADIUS:f32=24.;
pub const HUD_CARD_RADIUS:f32=22.;
pub const WINDOW_RADIUS:f32=22.;
pub const MENU_RADIUS:f32=16.;
pub const WIDGET_RADIUS:f32=12.;
pub const ITEM_SPACING:[f32;2]=[12.,12.];
pub const BUTTON_PADDING:[f32;2]=[16.,9.];
pub const BUTTON_HEIGHT:f32=40.;
pub const CHIP_HEIGHT:f32=30.;
pub const TOGGLE_SIZE:[f32;2]=[44.,24.];
pub const TOGGLE_KNOB_RADIUS:f32=8.4;
pub const SLIDER_RAIL_HEIGHT:f32=5.;
pub const SLIDER_WIDTH:f32=180.;
pub const LIVE_CHART_PADS:[f32;4]=[42.,16.,18.,28.];
pub const LIVE_CHART_X_STEPS:[f64;7]=[5.,10.,15.,20.,30.,40.,60.];
pub const LIVE_CHART_Y_STEP:f64=100.;
pub const LIVE_CHART_TRACE_WIDTH:f32=2.5;
pub const LIVE_CHART_GLOW_WIDTH:f32=6.;
pub const CHART_GRID_MAJOR:Color=Color(255,255,255,24);
pub const CHART_GRID_MINOR:Color=Color(255,255,255,12);
pub const HUD_DEFAULT:[f32;2]=[470.,88.];
pub const HUD_MIN:[f32;2]=[300.,72.];
pub const HUD_FULL_MIN:[f32;2]=[480.,142.];
pub const HUD_COMPACT_MIN:[f32;2]=[390.,84.];
pub const HUD_CHIPS_MIN_WIDTH:f32=620.;
pub const HUD_COMPACT_BATTERY_MIN_WIDTH:f32=430.;
pub const HUD_SCORE_BARS_MIN_HEIGHT:f32=200.;
pub const HUD_SUBLABEL_MIN_HEIGHT:f32=106.;
pub const FONT_ASSETS:[(&str,&str);8]=[
 ("Inter","Inter-Regular.ttf"),("InterMedium","Inter-Medium.ttf"),("InterSemiBold","Inter-SemiBold.ttf"),("SpaceGrotesk","SpaceGrotesk-Medium.ttf"),("SpaceGroteskSemi","SpaceGrotesk-SemiBold.ttf"),("SpaceGroteskBold","SpaceGrotesk-Bold.ttf"),("JetBrainsMono","JetBrainsMono-Medium.ttf"),("JetBrainsMonoBold","JetBrainsMono-Bold.ttf")
];
pub const TEXT_STYLES:[(&str,&str,f32);5]=[("Heading","InterSemiBold",22.),("Body","Inter",14.),("Button","InterSemiBold",13.5),("Small","Inter",12.),("Monospace","JetBrainsMono",12.5)];
#[derive(Debug,PartialEq,Eq)]
pub enum HudTier{Micro,Tiny,Compact,Full}
pub fn hud_tier(w:f32,h:f32)->HudTier {
 if w<300.||h<72. {HudTier::Micro} else if w>=480.&&h>=142. {HudTier::Full} else if w>=390.&&h>=84. {HudTier::Compact} else {HudTier::Tiny}
}
#[cfg(test)]
mod tests {
 use super::*;
 #[test] fn catalogue(){assert_eq!(THEMES.len(),16); for (i,p) in THEMES.iter().enumerate(){assert_eq!(theme(p.id).primary,p.primary);assert!(THEMES[..i].iter().all(|q|q.id!=p.id&&q.primary!=p.primary));}assert_eq!(theme("unknown").id,"aurora");}
 #[test] fn glass(){let t=theme("aurora");assert_eq!(t.glass_fill(),Color(228,237,255,23));assert_eq!(t.glass_border().3,48);assert_eq!(t.field_fill().3,148);assert_eq!(alpha(Color(8,6,3,128),0.5),Color(8,6,3,64));}
 #[test] fn gradient(){let t=theme("aurora");assert_eq!(t.temp_color(0.),t.secondary);assert_eq!(t.temp_color(0.33),t.primary);assert_eq!(t.temp_color(0.68),GOLD);assert_eq!(t.temp_color(1.),PINK);}
 #[test] fn hud(){assert_eq!(hud_tier(299.,88.),HudTier::Micro);assert_eq!(hud_tier(300.,72.),HudTier::Tiny);assert_eq!(hud_tier(390.,84.),HudTier::Compact);assert_eq!(hud_tier(480.,142.),HudTier::Full);}
}// Exact logical-coordinate wallpaper calculation for each original 64x40 mesh vertex.
// A backend may build the same 65x41 grid or sample at its mesh vertices; arbitrary
// continuous samples differ from original triangle interpolation between vertices.
pub const BACKGROUND_GRID:[usize;2]=[64,40];
pub fn background_vertex(theme:&ThemePalette,w:f32,h:f32,i:usize,j:usize)->Option<Color>{
 if w<40.||h<40.||!w.is_finite()||!h.is_finite()||i>64||j>40{return None;}
 let u=i as f32/64.;let v=j as f32/40.;
 let min_side=w.min(h).max(300.);
 let rgb=|c:Color| [c.0 as f32/255.,c.1 as f32/255.,c.2 as f32/255.];
 let a=rgb(theme.base);let z=rgb(theme.bottom);
 let mut c=[a[0]+(z[0]-a[0])*v,a[1]+(z[1]-a[1])*v,a[2]+(z[2]-a[2])*v];
 let blooms=[(0.18,0.,0.79,0.21),(0.98,0.78,0.80,0.13),(0.73,0.,0.68,0.12)];
 for (idx,(cu,cv,r,s)) in blooms.into_iter().enumerate() {
  let dx=(u-cu)*w/(r*min_side);let dy=(v-cv)*h/(r*min_side);let d2=dx*dx+dy*dy;
  if d2>9. { continue; }
  let t=s*(-(d2*2.5)).exp();let b=rgb(theme.blooms[idx]);
  for k in 0..3 { c[k]+=(b[k]-c[k])*t; }
 }
 let q=|x:f32| (x.clamp(0.,1.)*255.).round() as u8;
 Some(Color(q(c[0]),q(c[1]),q(c[2]),255))
}
#[cfg(test)]
#[test]
fn background_contract(){
 let t=theme("aurora");
 assert_eq!(background_vertex(t,39.,900.,0,0),None);
 assert_eq!(background_vertex(t,1440.,900.,65,0),None);
 assert_eq!(background_vertex(t,1440.,900.,12,0).unwrap().3,255);
 assert_ne!(background_vertex(t,1440.,900.,12,0),background_vertex(t,1440.,900.,12,40));
 assert_ne!(background_vertex(t,1440.,900.,12,0),background_vertex(theme("nord"),1440.,900.,12,0));
}
