#![allow(dead_code)]
#[path="../palette.rs"] mod palette;
#[path="../read_views.rs"] mod read_views;
#[path="history.rs"] mod history;
#[path="achievements.rs"] mod achievements;
use palette::Palette;
use rune::tok::Family;
use rune::{Color,El,TextStyle,text,col,el};
fn c(v: u32) -> Color {
    let ch = |n| rune::color::srgb_decode(((v >> n) & 255u32) as f32 / 255.0);
    Color {
        r: ch(16),
        g: ch(8),
        b: ch(0),
        a: 1.0,
    }
}
fn ca(v: u32, opacity: f32) -> Color {
    c(v).alpha(opacity)
}
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |n| {
        ((((a >> n) & 255u32) as f32 * (1.0 - t) + ((b >> n) & 255u32) as f32 * t).round() as u32)
            << n
    };
    ch(16) | ch(8) | ch(0)
}
const TEXT: u32 = 0xf7f7fc;
const MUTED: u32 = 0xc4ccde;
const DIM: u32 = 0xaab4c8;
fn label(txt: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    text(txt.into())
        .font(TextStyle::new(size, weight))
        .color(c(color))
}
fn mono(txt: impl Into<String>, size: f32, color: u32) -> El {
    text(txt.into())
        .font(TextStyle::new(size, 700.0).mono())
        .color(c(color))
}
fn panel(p: Palette) -> El {
    col()
        .radius(18.0)
        .fill(ca(mix(p.tint, 0xffffff, 0.12), 23.0 / 255.0))
        .border(1.0, ca(mix(p.tint, 0xffffff, 0.2), 48.0 / 255.0))
}
fn pill(txt: impl Into<String>, color: u32) -> El {
    el().h(24.0)
        .radius(12.0)
        .px(9.0)
        .center()
        .fill(ca(color, 0.12))
        .child(label(txt, 11.0, 600.0, color))
}
fn icon(glyph: &str, size: f32, color: u32, filled: bool) -> El {
    text(glyph)
        .font(TextStyle::new(size, 400.0).family(Family::Named(if filled {
            "Phosphor-Fill"
        } else {
            "Phosphor"
        })))
        .color(c(color))
}
fn tile(glyph: &str, color: u32, size: f32) -> El {
    el().size(size, size)
        .radius(11.0)
        .center()
        .fill(ca(color, 0.15))
        .child(
            if glyph
                .chars()
                .next()
                .is_some_and(|ch| (0xe000..=0xf8ff).contains(&(ch as u32)))
            {
                icon(glyph, size * 0.48, color, false)
            } else {
                label(glyph, size * 0.48, 600.0, color)
            },
        )
}

struct PreviewBridge(dewpoint_core::snapshot::Snapshot);
impl PreviewBridge{fn snapshot(&self)->dewpoint_core::snapshot::Snapshot{self.0.clone()}}
struct State{
    bridge:PreviewBridge,
    history_filter:read_views::SessionFilter,
    achievement_filter:read_views::AchievementFilter,
    selected_session:Option<String>,
    page:usize,
}
impl State{fn page(&mut self,i:usize){self.page=i;}}