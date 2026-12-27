// Native Rune visual preview of Achievements. Definitions below belong to Dewpoint;
// all progress is deliberately zero and detached from persisted/user data.
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use rune::{El, ScrollSpec, col, el, row};
const CATEGORIES: [&str; 5] = ["Sessions", "Skill", "Curves", "Lighting", "Collector"];
struct Def {
    name: &'static str,
    description: &'static str,
    tier: &'static str,
    category: &'static str,
    goal: f64,
}
const DEFINITIONS: &[Def] = &[
    Def {
        name: "First Light",
        description: "Complete your first scored dab session.",
        tier: "Bronze",
        category: "Sessions",
        goal: 1.0,
    },
    Def {
        name: "Getting Warm",
        description: "Complete 10 dab sessions.",
        tier: "Bronze",
        category: "Sessions",
        goal: 10.0,
    },
    Def {
        name: "Connoisseur",
        description: "Complete 50 dab sessions.",
        tier: "Gold",
        category: "Sessions",
        goal: 50.0,
    },
    Def {
        name: "Centurion",
        description: "Complete 100 dab sessions.",
        tier: "Platinum",
        category: "Sessions",
        goal: 100.0,
    },
    Def {
        name: "Hour of Vapor",
        description: "Spend 60 minutes in active sessions.",
        tier: "Silver",
        category: "Sessions",
        goal: 60.0,
    },
    Def {
        name: "Marathon",
        description: "Finish a session lasting 85 seconds or longer.",
        tier: "Silver",
        category: "Sessions",
        goal: 85.0,
    },
    Def {
        name: "Quick Draw",
        description: "Finish a full session in 25 seconds or less.",
        tier: "Silver",
        category: "Sessions",
        goal: 1.0,
    },
    Def {
        name: "Night Owl",
        description: "Complete a session between 10 PM and 5 AM.",
        tier: "Bronze",
        category: "Sessions",
        goal: 1.0,
    },
    Def {
        name: "Early Bird",
        description: "Complete a session between 5 AM and 9 AM.",
        tier: "Bronze",
        category: "Sessions",
        goal: 1.0,
    },
    Def {
        name: "On a Roll",
        description: "Dab on 3 consecutive days.",
        tier: "Silver",
        category: "Sessions",
        goal: 3.0,
    },
    Def {
        name: "Week of Clouds",
        description: "Dab on 7 consecutive days.",
        tier: "Gold",
        category: "Sessions",
        goal: 7.0,
    },
    Def {
        name: "S Rank",
        description: "Score 90 or higher in a single session.",
        tier: "Silver",
        category: "Skill",
        goal: 90.0,
    },
    Def {
        name: "Perfectionist",
        description: "Score 95 or higher for an S+ grade.",
        tier: "Platinum",
        category: "Skill",
        goal: 95.0,
    },
    Def {
        name: "Consistent Heat",
        description: "Earn 5 sessions graded S or better.",
        tier: "Gold",
        category: "Skill",
        goal: 5.0,
    },
    Def {
        name: "Steady Hand",
        description: "Hold chamber temperature within a 6°F spread for a whole session.",
        tier: "Silver",
        category: "Skill",
        goal: 1.0,
    },
    Def {
        name: "Terp Purist",
        description: "Complete a session that never exceeds 470°F.",
        tier: "Silver",
        category: "Skill",
        goal: 1.0,
    },
    Def {
        name: "Cloud Chaser",
        description: "Average 520°F or hotter across a completed session.",
        tier: "Silver",
        category: "Skill",
        goal: 1.0,
    },
    Def {
        name: "Full Extraction",
        description: "Keep 90% of a session inside the 430-560°F vapor band.",
        tier: "Gold",
        category: "Skill",
        goal: 1.0,
    },
    Def {
        name: "Temp Storm",
        description: "Push the chamber to 570°F or higher.",
        tier: "Gold",
        category: "Skill",
        goal: 1.0,
    },
    Def {
        name: "Alchemist",
        description: "Earn 1000 lifetime XP.",
        tier: "Gold",
        category: "Skill",
        goal: 1000.0,
    },
    Def {
        name: "Curve Curious",
        description: "Run a heat curve session to completion.",
        tier: "Bronze",
        category: "Curves",
        goal: 1.0,
    },
    Def {
        name: "Governor",
        description: "Complete 10 heat curve sessions.",
        tier: "Gold",
        category: "Curves",
        goal: 10.0,
    },
    Def {
        name: "Curve Wizard",
        description: "Score 90 or higher while running a heat curve.",
        tier: "Platinum",
        category: "Curves",
        goal: 1.0,
    },
    Def {
        name: "Architect",
        description: "Save your own custom heat curve.",
        tier: "Bronze",
        category: "Curves",
        goal: 1.0,
    },
    Def {
        name: "Curve Collector",
        description: "Own 5 custom heat curves.",
        tier: "Silver",
        category: "Curves",
        goal: 5.0,
    },
    Def {
        name: "Ambassador",
        description: "Share a curve using a share code.",
        tier: "Bronze",
        category: "Curves",
        goal: 1.0,
    },
    Def {
        name: "Remix",
        description: "Import a curve from a share code.",
        tier: "Bronze",
        category: "Curves",
        goal: 1.0,
    },
    Def {
        name: "Tinkerer",
        description: "Save an edited device profile.",
        tier: "Bronze",
        category: "Collector",
        goal: 1.0,
    },
    Def {
        name: "Light Show",
        description: "Try 4 different lantern effects.",
        tier: "Silver",
        category: "Lighting",
        goal: 4.0,
    },
    Def {
        name: "Glow Getter",
        description: "Keep the lantern running for 60 minutes.",
        tier: "Gold",
        category: "Lighting",
        goal: 60.0,
    },
    Def {
        name: "Dual Wielder",
        description: "Connect to 2 different Puffco devices.",
        tier: "Silver",
        category: "Collector",
        goal: 2.0,
    },
    Def {
        name: "Daily Ritual",
        description: "Complete a daily challenge.",
        tier: "Silver",
        category: "Sessions",
        goal: 1.0,
    },
    Def {
        name: "Seven Day Ritual",
        description: "Complete 7 daily challenges.",
        tier: "Gold",
        category: "Sessions",
        goal: 7.0,
    },
];
fn tier_color(t: &str) -> u32 {
    match t {
        "Bronze" => 0xe6a074,
        "Silver" => 0xcbd3e8,
        "Gold" => 0xffd36e,
        _ => 0xc9bfff,
    }
}
fn stat(name: &str, val: impl Into<String>, accent: u32) -> El {
    row()
        .h(28.0)
        .gap(6.0)
        .px(12.0)
        .center_y()
        .radius(14.0)
        .fill(ca(0xffffff, 12.0 / 255.0))
        .border(1.0, ca(0xffffff, 0.10))
        .child(el().size(5.0, 5.0).radius(2.5).fill(ca(accent, 1.0)))
        .child(label(name, 11.5, 400.0, MUTED))
        .child(mono(val, 12.0, TEXT))
}
fn track() -> El {
    el().w_full()
        .h(6.0)
        .radius(3.0)
        .fill(ca(0xffffff, 26.0 / 255.0))
}
fn chip(name: impl Into<String>, selected: bool, p: Palette) -> El {
    el().h(30.0)
        .px(14.0)
        .radius(15.0)
        .center()
        .fill(ca(
            if selected { p.primary } else { 0xffffff },
            if selected { 0.13 } else { 0.05 },
        ))
        .border(
            1.0,
            ca(
                if selected { p.primary } else { 0xffffff },
                if selected { 0.52 } else { 0.10 },
            ),
        )
        .child(label(
            name,
            12.5,
            500.0,
            if selected { p.primary } else { MUTED },
        ))
}
fn card(d: &Def) -> El {
    let t = tier_color(d.tier);
    col()
        .grow(1.0)
        .h(164.0)
        .radius(20.0)
        .padding(16.0)
        .gap(8.0)
        .fill(ca(0xffffff, 0.04))
        .border(1.0, ca(0xffffff, 26.0 / 255.0))
        .child(
            row().gap(12.0).center_y().child(tile("◇", t, 44.0)).child(
                col()
                    .gap(3.0)
                    .grow(1.0)
                    .child(label(d.tier.to_uppercase(), 10.5, 600.0, DIM))
                    .child(label(d.name, 14.5, 600.0, TEXT)),
            ),
        )
        .child(label(d.description, 12.0, 400.0, MUTED))
        .child(el().grow(1.0))
        .child(track())
        .child(
            row()
                .w_full()
                .center_y()
                .child(label(format!("0 / {}", d.goal), 11.0, 400.0, MUTED))
                .child(el().grow(1.0))
                .child(mono("0%", 11.0, TEXT)),
        )
}
pub fn view(p: Palette) -> El {
    let n = DEFINITIONS.len();
    let mut cats = row()
        .gap(8.0)
        .w_full()
        .center_y()
        .child(chip(format!("All  {n}"), true, p));
    for cat in CATEGORIES {
        let count = DEFINITIONS.iter().filter(|d| d.category == cat).count();
        cats = cats.child(chip(format!("{cat}  {count}"), false, p));
    }
    cats = cats.child(el().grow(1.0)).child(label(
        format!("0 of {n} unlocked • 0%"),
        12.0,
        400.0,
        MUTED,
    ));
    let mut page = col()
        .key("achievements-page")
        .grow(1.0)
        .w_full()
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(
            row()
                .w_full()
                .center_y()
                .child(pill("PREVIEW • zero progress fixture", p.secondary))
                .child(el().grow(1.0))
                .child(mono("No data linked", 11.0, DIM)),
        )
        .child(
            panel(p).w_full().radius(24.0).padding(20.0).child(
                row()
                    .gap(10.0)
                    .center_y()
                    .child(
                        el().size(132.0, 132.0).center().child(
                            el().size(100.0, 100.0)
                                .radius(50.0)
                                .border(8.0, ca(p.tint, 34.0 / 255.0))
                                .center()
                                .child(
                                    col()
                                        .gap(3.0)
                                        .center()
                                        .child(label("LEVEL", 10.5, 600.0, MUTED))
                                        .child(mono("1", 30.0, TEXT)),
                                ),
                        ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .gap(6.0)
                            .child(label("Level 1 • Newcomer", 23.0, 600.0, TEXT))
                            .child(label(
                                "0 XP total • Level progression preview",
                                12.5,
                                400.0,
                                MUTED,
                            ))
                            .child(track())
                            .child(el().h(2.0))
                            .child(
                                row()
                                    .gap(8.0)
                                    .child(stat("Sessions", "0", p.primary))
                                    .child(stat("Best score", "–", 0xffd36e))
                                    .child(stat("Day streak", "0", 0xff8dc7))
                                    .child(stat("Active days", "0", p.secondary))
                                    .child(stat("Achievements", format!("0/{n}"), p.iris)),
                            ),
                    ),
            ),
        )
        .child(cats);
    for cat in CATEGORIES {
        let items: Vec<_> = DEFINITIONS.iter().filter(|d| d.category == cat).collect();
        if items.is_empty() {
            continue;
        }
        page = page.child(label(
            format!("{cat} • 0/{}", items.len()),
            12.0,
            600.0,
            MUTED,
        ));
        for chunk in items.chunks(3) {
            let mut line = row().w_full().gap(12.0);
            for d in chunk {
                line = line.child(card(d));
            }
            for _ in chunk.len()..3 {
                line = line.child(el().grow(1.0));
            }
            page = page.child(line);
        }
    }
    page
}
