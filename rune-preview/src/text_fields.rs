//! App-owned text field defaults. All Rune editors use the same alignment
//! semantics for their glyphs, placeholder, caret, selection, and hit testing.
use rune::{Align, El, TextEdit, TextStyle};

/// Ordinary short fields are horizontally start-aligned and vertically centered.
/// Callers may still explicitly override horizontal alignment (hex, coordinates,
/// profile fields and wake phrase). No SDK-wide default or editing behavior changes.
pub(crate) fn single_line(edit: &TextEdit, style: TextStyle) -> El {
    rune::text_input(edit, style).single_line().align(Align::Start)
        .align_y(Align::Center).px(10.).radius(7.)
        .focus_ring(1.5,1.,rune::Color::WHITE)
}

/// Real multiline editors begin at the top of an inset content box, not in the
/// center of their viewport. Preserve natural wrapping and editing behavior.
pub(crate) fn multiline(edit: &TextEdit, style: TextStyle) -> El {
    rune::text_input(edit, style).align(Align::Start).align_y(Align::Start).padding(10.).radius(7.)
        .focus_ring(1.5,1.,rune::Color::WHITE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Color, Cx, Env, Runtime, col};

    struct Fixture { name: TextEdit, code: TextEdit, search: TextEdit, description: TextEdit }

    fn view(s: &Fixture, _: &mut Cx<Fixture>) -> El {
        let style = TextStyle::new(14., 400.).lh(20.);
        col().w_full().h_full().gap(10.).padding(12.)
            .child(single_line(&s.name, style).key("name").size(230., 38.).color(Color::WHITE)
                .on_edit(|s: &mut Fixture| &mut s.name))
            .child(single_line(&s.code, style).key("code").size(230., 34.).px(8.)
                .align(Align::Center).color(Color::WHITE).on_edit(|s: &mut Fixture| &mut s.code))
            .child(single_line(&s.search, style).key("search").size(230., 36.)
                .py(8.).placeholder("Search settings", Color::WHITE).color(Color::WHITE)
                .on_edit(|s: &mut Fixture| &mut s.search))
            .child(multiline(&s.description, style).key("description").size(230., 100.)
                .color(Color::WHITE).on_edit(|s: &mut Fixture| &mut s.description))
    }

    fn fixture() -> Fixture { Fixture {
        name: TextEdit::new("Curve name"), code: TextEdit::new("D3F57C"),
        search: TextEdit::new(""), description: TextEdit::new("Description\nSecond line"),
    } }

    #[test]
    fn app_text_fields_align_native_headless_glyphs_caret_and_hit_test() {
        for dpi in [1., 1.25] {
            let mut rt = Runtime::new(fixture(), view, (280., 300.), Env::new(true, dpi));
            rt.frame(0.);
            let elements = rt.elements();
            let bounds = rt.core().presented_ink_bounds_by_path();
            let el = |key: &str| elements.iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
            for key in ["name", "code", "search"] {
                let r = el(key).rect;
                let caret = rt.input_caret(key).expect("actual caret geometry");
                assert!(((caret[1]+caret[3]*0.5)-(r[1]+r[3]*0.5)).abs() <= 1.5,
                    "{dpi} {key}: caret not vertically centered {caret:?} in {r:?}");
                if key != "search" {
                    let ink = bounds[&el(key).path];
                    assert!((ink[1]+ink[3]*0.5-r[3]*0.5).abs() <= 1.5,
                        "{dpi} {key}: text not vertically centered {ink:?}");
                    if key == "name" { assert!((ink[0]-10.).abs() <= 1.5); }
                    else { assert!((ink[0]+ink[2]*0.5-r[2]*0.5).abs() <= 1.5); }
                }
            }
            let ink = bounds[&el("description").path];
            assert!((ink[0]-10.).abs() <= 1.5 && (ink[1]-10.).abs() <= 1.5,
                "{dpi} multiline top inset {ink:?}");
            let r = el("name").rect;
            let x = r[0]+34.;
            let middle = r[1]+r[3]*0.5;
            let off = rt.text_offset_at("name", x, middle).expect("center hit");
            rt.pointer_down(x,middle); rt.pointer_up(x,middle); rt.frame(0.1);
            assert_eq!(rt.state.name.focus, off, "click lands at the displayed character");
        }
    }

    #[test]
    fn empty_search_placeholder_paints_in_centered_content_band() {
        use rune::render::cpu_boot::{self, Scene, Target};
        let (w,h) = (280_u32,300_u32);
        let mut rt = Runtime::new(fixture(), view, (w as f32,h as f32), Env::new(true,1.));
        rt.frame(0.);
        let r = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("search")).unwrap().rect;
        let spatial = rt.spatial_nodes().to_vec();
        let buffers = rt.paint_buffers_mut();
        let scene = Scene::new(buffers.instances, buffers.atlas, buffers.images, (w,h), [0.;4]).spatial_nodes(&spatial);
        let mut px = vec![0; (w*h*4) as usize];
        cpu_boot::paint(&scene, &mut Target::new(&mut px,w,h), 1).expect("native CPU paint");
        let mut lit = Vec::new();
        for y in r[1].ceil() as u32..(r[1]+r[3]).floor() as u32 {
            for x in (r[0]+8.).ceil() as u32..(r[0]+r[2]-8.).floor() as u32 {
                let i=((y*w+x)*4) as usize;
                if px[i]>16 || px[i+1]>16 || px[i+2]>16 { lit.push(y as f32); }
            }
        }
        assert!(lit.len()>20, "placeholder glyphs are actually drawn");
        let low=lit.iter().copied().fold(f32::INFINITY,f32::min);
        let high=lit.iter().copied().fold(f32::NEG_INFINITY,f32::max);
        assert!(low>=r[1]+5. && high<=r[1]+r[3]-5. && ((low+high)*0.5-(r[1]+r[3]*0.5)).abs()<=5.,
            "centered placeholder ink range {low}..{high}, field {r:?}");
    }
}
