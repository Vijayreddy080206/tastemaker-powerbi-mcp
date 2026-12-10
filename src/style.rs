//! Design directions: complete looks, each drawn from a wide space of choices.
//!
//! A direction is not a template with a colour swapped. It fixes the page shape, the composition, the
//! paper, the ink, one accent, the typefaces and the rules between things, and every one of those
//! varies with the subject and the seed.
use crate::color::{contrast, distance_cvd, hue_gap, lab, lch, mix, pale, reach, word};
use crate::data::Table;
use serde::{Deserialize, Serialize};

/// The colours of one surface. Everything on it is readable against `bg`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Skin {
    pub bg: String,
    pub ink: String,
    /// Secondary text.
    pub soft: String,
    /// Hairlines.
    pub line: String,
    /// The one colour that means "look here".
    pub accent: String,
    /// Everything that is not the point.
    pub quiet: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Direction {
    pub id: String,
    pub archetype: String,
    pub name: String,
    pub why: String,
    pub width: f64,
    pub height: f64,
    /// Mirrors the composition.
    pub flip: bool,
    /// 0 to 1: how lopsided the composition is.
    pub ratio: f64,
    /// Thickness of the heaviest rule.
    pub heavy: f64,
    pub display: String,
    pub text: String,
    pub figures: String,
    pub base: Skin,
    /// A second surface, for designs that use a field of colour.
    pub field: Skin,
    pub data: Vec<String>,
}

impl Direction {
    /// A working report rather than a statement.
    pub fn calm(&self) -> bool {
        PRO.contains(&self.archetype.as_str())
    }
    /// The same design around a given colour, darkened if it could not be read otherwise.
    pub fn branded(mut self, hex: &str) -> anyhow::Result<Direction> {
        let hex = format!("#{}", hex.trim().trim_start_matches('#').to_uppercase());
        if hex.len() != 7 || !hex[1..].chars().all(|c| c.is_ascii_hexdigit()) {
            anyhow::bail!("a colour is written like #0B5CAB");
        }
        if self.calm() {
            let accent = reach(&hex, "#FFFFFF", 4.5);
            self.name = format!("{}, {} on {}", crate::data::cap(&self.archetype), if accent == hex { "your colour".into() } else { format!("your colour darkened to {accent}") }, if self.cards() { "light grey with white panels" } else { "white" });
            (self.base, self.field, self.data) = (calm_skin(&self.base.bg, &accent), calm_skin(&self.field.bg, &accent), calm_series(&accent));
        } else {
            self.base.accent = reach(&hex, &self.base.bg, 3.8);
        }
        Ok(self)
    }
    /// White panels on a grey page, rather than open paper.
    pub fn cards(&self) -> bool {
        self.calm() && self.field.bg != self.base.bg
    }
}

/// Muted colours that would not look out of place in an annual report: (name, lightness, chroma, hue).
const SOBER: [(&str, f64, f64, f64); 10] = [
    ("navy", 0.37, 0.075, 258.0),
    ("steel blue", 0.47, 0.08, 246.0),
    ("petrol", 0.42, 0.065, 220.0),
    ("teal", 0.45, 0.068, 193.0),
    ("forest green", 0.42, 0.065, 158.0),
    ("olive", 0.47, 0.06, 122.0),
    ("bronze", 0.5, 0.075, 72.0),
    ("burgundy", 0.4, 0.1, 14.0),
    ("plum", 0.4, 0.072, 335.0),
    ("graphite", 0.38, 0.012, 260.0),
];

/// Which of them suit a subject. Others still appear, less often.
fn sober(about: &str) -> &'static [usize] {
    match about {
        "health" => &[1, 2, 3, 4],
        "education" => &[0, 1, 2, 4],
        "finance" => &[0, 2, 4, 9],
        "people" => &[2, 3, 8, 9],
        "retail" => &[0, 1, 2, 4, 7],
        "travel" => &[1, 2, 3],
        "energy" => &[2, 4, 5],
        _ => &[0, 1, 2, 4, 9],
    }
}

fn calm_skin(bg: &str, accent: &str) -> Skin {
    let h = lab(accent).hue();
    Skin { bg: bg.into(), ink: lch(0.26, 0.016, h), soft: reach(&lch(0.5, 0.012, h), bg, 4.9), line: mix(bg, &lch(0.3, 0.02, h), 0.14), accent: accent.into(), quiet: pale(bg, accent, 0.34) }
}

/// One colour in steps, then two quiet neighbours for the rare chart that needs more.
fn calm_series(accent: &str) -> Vec<String> {
    let h = lab(accent).hue();
    let tint = |t: f64| pale("#FFFFFF", accent, t);
    vec![accent.into(), tint(0.55), lch(0.55, 0.012, h), tint(0.3), lch(0.5, 0.055, h + 120.0), lch(0.62, 0.05, h + 200.0)]
}

fn make_calm(kind: &str, about: &str, seed: u64) -> Direction {
    let mut r = Rng::new(seed ^ hash(kind));
    let pick = if r.unit() < 0.92 { r.pick(sober(about)) } else { (r.next() % 10) as usize };
    let (name, l, c, h) = SOBER[pick];
    let accent = lch(l + r.between(-0.015, 0.015), c, h + r.between(-5.0, 5.0));
    let cards = r.unit() < 0.5;
    let base = calm_skin("#FFFFFF", &accent);
    let field = if cards { calm_skin(&lch(r.between(0.955, 0.97), 0.0035, h), &accent) } else { base.clone() };
    let faces = r.pick(&[["Segoe UI Semibold", "Segoe UI", "Segoe UI Semibold"], ["Calibri", "Calibri", "Calibri"], ["Arial", "Arial", "Arial"], ["Segoe UI Semibold", "Segoe UI", "DIN"], ["Georgia", "Segoe UI", "Segoe UI Semibold"]]);
    let data = calm_series(&accent);
    let (flip, ratio) = (r.unit() < 0.5, r.unit());
    Direction {
        id: format!("{kind}-{seed:x}"),
        archetype: kind.into(),
        name: format!("{}, {name} on {}", crate::data::cap(kind), if cards { "light grey with white panels" } else { "white" }),
        why: reason(kind).into(),
        width: 1440.0,
        height: 810.0,
        flip,
        ratio,
        heavy: 1.0,
        display: faces[0].into(),
        text: faces[1].into(),
        figures: faces[2].into(),
        base,
        field,
        data,
    }
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }
}

pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// Layouts for work: neutral paper, one muted colour, several pages.
pub const PRO: [&str; 7] = ["executive", "analyst", "briefing", "scorecard", "mosaic", "columns", "sidebar"];
/// Layouts for attention: a single bold page for a talk, a post or a newsletter.
pub const BOLD: [&str; 6] = ["broadsheet", "poster", "ledger", "duel", "atlas", "memo"];
pub const ALL: [&str; 13] = ["executive", "analyst", "briefing", "scorecard", "mosaic", "columns", "sidebar", "broadsheet", "poster", "ledger", "duel", "atlas", "memo"];

/// What the data is about, from the words in its headers.
pub fn domain(t: &Table) -> &'static str {
    domain_of(&format!("{} {}", t.name, t.cols.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(" ")))
}

pub fn domain_of(words: &str) -> &'static str {
    let words = words.to_lowercase();
    let topics: [(&str, &[&str]); 8] = [
        ("health", &["patient", "disease", "hospital", "diagnos", "blood", "bmi", "medical", "dose", "symptom"]),
        ("education", &["student", "school", "college", "cgpa", "exam", "grade", "course", "placement", "internship"]),
        ("finance", &["loan", "credit", "balance", "portfolio", "aum", "invest", "interest", "bank", "account", "stock"]),
        ("people", &["employee", "attrition", "salary", "department", "hire", "job role", "tenure"]),
        ("sport", &["match", "team", "player", "wicket", "goal", "season wins", "runs", "league"]),
        ("retail", &["purchase", "order", "product", "item", "customer", "discount", "shipping", "sales", "store"]),
        ("travel", &["flight", "hotel", "airline", "trip", "passenger", "booking"]),
        ("energy", &["energy", "power", "temperature", "emission", "climate", "rainfall", "solar", "wind"]),
    ];
    topics.iter().map(|(d, w)| (w.iter().filter(|x| words.contains(**x)).count(), *d)).max_by_key(|x| x.0).filter(|x| x.0 > 0).map(|x| x.1).unwrap_or("general")
}

/// Hues that suit a subject. Health avoids alarm red; finance stays sober.
fn hues(domain: &str) -> &'static [f64] {
    match domain {
        "health" => &[165.0, 200.0, 232.0, 262.0, 340.0],
        "education" => &[25.0, 85.0, 150.0, 255.0, 345.0],
        "finance" => &[20.0, 75.0, 155.0, 195.0, 250.0],
        "people" => &[45.0, 170.0, 225.0, 320.0, 350.0],
        "sport" => &[30.0, 95.0, 145.0, 255.0],
        "retail" => &[12.0, 35.0, 80.0, 155.0, 240.0, 350.0],
        "travel" => &[45.0, 190.0, 230.0, 260.0],
        "energy" => &[60.0, 95.0, 135.0, 215.0],
        _ => &[15.0, 45.0, 90.0, 150.0, 200.0, 250.0, 330.0],
    }
}

/// Colour pairs so common in generated design that they give it away.
pub fn stock(bg: &str, accent: &str) -> Option<&'static str> {
    let (p, a) = (lab(bg), lab(accent));
    let within = |h: f64, lo: f64, hi: f64| (lo..hi).contains(&h);
    if p.l > 0.9 && p.chroma() > 0.009 && within(p.hue(), 55.0, 112.0) && within(a.hue(), 22.0, 62.0) && a.chroma() > 0.08 {
        Some("cream paper with a terracotta accent")
    } else if p.l > 0.92 && p.chroma() < 0.02 && within(a.hue(), 268.0, 308.0) && a.chroma() > 0.11 {
        Some("indigo or violet on white")
    } else if p.l < 0.3 && a.l > 0.72 && a.chroma() > 0.12 && within(a.hue(), 105.0, 215.0) {
        Some("neon green or cyan on black")
    } else {
        None
    }
}

/// A full set of readable colours for a surface.
pub fn skin(bg: &str, hue: f64, chroma: f64) -> Skin {
    let dark = contrast("#FFFFFF", bg) > contrast("#000000", bg);
    let ink = reach(&if dark { lch(0.965, 0.012, lab(bg).hue()) } else { lch(0.21, 0.03, hue) }, bg, if dark { 7.0 } else { 10.0 });
    let accent = reach(&lch(if dark { 0.78 } else { 0.52 }, chroma, hue), bg, if dark { 4.5 } else { 3.8 });
    Skin { bg: bg.into(), soft: reach(&mix(bg, &ink, 0.66), bg, 4.9), line: mix(bg, &ink, 0.2), quiet: mix(bg, &ink, if dark { 0.36 } else { 0.31 }), accent, ink }
}

/// Series colours that stay apart for colour-blind readers too.
fn series(k: &Skin, hue: f64) -> Vec<String> {
    let mut out = vec![k.accent.clone()];
    for (turn, l) in [(0.0, 0.0), (165.0, 0.45), (60.0, 0.7), (215.0, 0.6), (300.0, 0.38), (110.0, 0.55)] {
        let first = if l == 0.0 { mix(&k.bg, &k.ink, 0.62) } else { reach(&lch(l, 0.1, hue + turn), &k.bg, 1.9) };
        let shades = std::iter::once(first).chain((0..9).map(|i| lch(0.34 + 0.055 * i as f64, 0.1, hue + turn)));
        if let Some(c) = shades.into_iter().find(|c| contrast(c, &k.bg) > 1.8 && out.iter().all(|o| distance_cvd(o, c) > 0.07)) {
            out.push(c);
        }
    }
    out
}

/// One direction of the given kind. The same seed always gives the same one.
pub fn make(kind: &str, about: &str, seed: u64) -> Direction {
    if PRO.contains(&kind) {
        return make_calm(kind, about, seed);
    }
    let mut r = Rng::new(seed ^ hash(kind));
    let mut d = None;
    for _ in 0..80 {
        let near = r.pick(hues(about)) + r.between(-9.0, 9.0);
        let hue = if r.unit() < 0.75 { near } else { r.between(0.0, 360.0) }.rem_euclid(360.0);
        let paper = |r: &mut Rng, of: &[(f64, f64, f64)]| {
            let (l, c, h) = r.pick(of);
            lch(l + r.between(-0.006, 0.006), c, h + r.between(-6.0, 6.0))
        };
        // Old-style numerals (Georgia, Corbel, Candara) make "0%" look like "o%", so figures never use them.
        let (base, field, size, faces): (Skin, Skin, (f64, f64), [&str; 3]) = match kind {
            "broadsheet" => {
                let bg = paper(&mut r, &[(0.93, 0.034, 44.0), (0.945, 0.004, 110.0), (0.987, 0.002, 100.0), (0.955, 0.017, 156.0), (0.95, 0.017, 238.0)]);
                (skin(&bg, hue, 0.16), skin(&lch(0.31, 0.07, hue), hue + 40.0, 0.12), r.pick(&[(1440.0, 1080.0), (1600.0, 1040.0), (1400.0, 1120.0)]), r.pick(&[["Georgia", "Calibri", "Cambria"], ["Times New Roman", "Arial", "Times New Roman"], ["Cambria", "Calibri", "Cambria"], ["Georgia", "Trebuchet MS", "Cambria"]]))
            }
            "poster" => {
                let bright = (70.0..110.0).contains(&hue);
                let bg = if bright { lch(0.84, 0.165, hue) } else { lch(r.between(0.37, 0.5), r.between(0.13, 0.19), hue) };
                let rest = lch(0.972, 0.008, hue + 180.0);
                // Yellow darkened enough to read on white turns to mud, so a bright field lends its opposite instead.
                let lead = if bright { skin(&rest, hue + 170.0, 0.12) } else { skin(&rest, hue, 0.17) };
                (
                    lead,
                    skin(&bg, hue + 180.0, 0.09),
                    r.pick(&[(1600.0, 900.0), (1200.0, 1200.0), (1080.0, 1350.0), (1500.0, 1000.0)]),
                    r.pick(&[["Arial Black", "Arial", "Arial Black"], ["DIN", "DIN", "DIN"], ["Verdana", "Verdana", "Verdana"], ["Times New Roman", "Arial", "Times New Roman"], ["Trebuchet MS", "Trebuchet MS", "Trebuchet MS"]]),
                )
            }
            "ledger" => {
                let dark = r.unit() < 0.4;
                let bg = if dark { paper(&mut r, &[(0.235, 0.022, 238.0), (0.24, 0.025, 165.0), (0.23, 0.012, 60.0)]) } else { paper(&mut r, &[(0.955, 0.022, 150.0), (0.965, 0.01, 245.0), (0.952, 0.013, 18.0)]) };
                let lit = if dark { r.pick(&[75.0, 45.0, 232.0, 345.0]) } else { hue };
                (
                    skin(&bg, lit, 0.13),
                    skin(&mix(&bg, if dark { "#FFFFFF" } else { "#000000" }, 0.05), lit, 0.13),
                    r.pick(&[(1680.0, 945.0), (1600.0, 900.0), (1760.0, 990.0)]),
                    r.pick(&[["Consolas", "Consolas", "Consolas"], ["Tahoma", "Tahoma", "Consolas"], ["Calibri", "Calibri", "Consolas"], ["Courier New", "Courier New", "Courier New"]]),
                )
            }
            "duel" => {
                let other = hue + r.between(105.0, 205.0);
                let (deep, pale) = (lch(r.between(0.3, 0.38), r.between(0.08, 0.125), hue), lch(r.between(0.895, 0.93), r.between(0.04, 0.07), other));
                let (mut right, mut left) = (skin(&pale, hue, 0.14), skin(&deep, other, 0.1));
                right.accent = reach(&deep, &pale, 4.5);
                left.accent = mix(&pale, &deep, 0.06);
                (right, left, r.pick(&[(1600.0, 900.0), (1440.0, 960.0), (1520.0, 1000.0)]), r.pick(&[["DIN", "Calibri", "DIN"], ["Arial Black", "Arial", "Arial Black"], ["Cambria", "Calibri", "Cambria"], ["Trebuchet MS", "Trebuchet MS", "Trebuchet MS"]]))
            }
            "atlas" => {
                let bg = paper(&mut r, &[(0.978, 0.003, 100.0), (0.935, 0.013, 250.0), (0.28, 0.035, 262.0), (0.94, 0.02, 95.0)]);
                (skin(&bg, hue, 0.14), skin(&lch(0.34, 0.06, hue), hue + 150.0, 0.1), r.pick(&[(1600.0, 1000.0), (1500.0, 1100.0), (1680.0, 1050.0)]), r.pick(&[["Arial", "Arial", "Arial"], ["Trebuchet MS", "Trebuchet MS", "Trebuchet MS"], ["Calibri", "Calibri", "DIN"], ["Verdana", "Verdana", "Verdana"]]))
            }
            _ => {
                let bg = paper(&mut r, &[(0.992, 0.002, 95.0), (0.974, 0.01, 250.0), (0.97, 0.012, 18.0), (0.965, 0.012, 155.0)]);
                (
                    skin(&bg, hue, 0.15),
                    skin(&lch(0.3, 0.06, hue), hue + 120.0, 0.1),
                    r.pick(&[(1000.0, 1414.0), (1080.0, 1480.0), (1040.0, 1380.0)]),
                    r.pick(&[["Cambria", "Cambria", "Cambria"], ["Times New Roman", "Times New Roman", "Times New Roman"], ["Georgia", "Calibri", "Cambria"], ["Calibri", "Calibri", "Calibri"]]),
                )
            }
        };
        let cliche = stock(&base.bg, &base.accent).is_some() || stock(&field.bg, &field.accent).is_some();
        // On tinted paper the accent has to leave the paper's own hue, or the page goes to mud.
        let muddy = lab(&base.bg).chroma() > 0.012 && hue_gap(lab(&base.bg).hue(), lab(&base.accent).hue()) < 24.0;
        let heavy = r.between(2.0, 7.0).round();
        let (flip, ratio) = (r.unit() < 0.5, r.unit());
        let surface = if kind == "poster" { &field } else { &base };
        let name = format!("{}, {} on {}", crate::data::cap(kind), word(if kind == "poster" { &field.ink } else { &base.accent }), word(&surface.bg));
        let data = series(&base, hue);
        d = Some(Direction { id: format!("{kind}-{seed:x}"), archetype: kind.into(), name, why: reason(kind).into(), width: size.0, height: size.1, flip, ratio, heavy, display: faces[0].into(), text: faces[1].into(), figures: faces[2].into(), base, field, data });
        if !cliche && !muddy {
            break;
        }
    }
    d.expect("at least one try was made")
}

fn reason(kind: &str) -> &'static str {
    match kind {
        "executive" => "The figures in one line, the main chart beside a second, and the breakdowns below. The safest choice for a management review.",
        "analyst" => "Filters and figures in a side rail, charts in the open. For people who slice the data all day.",
        "briefing" => "One chart carries the argument, with the supporting points beside it. For decisions and meetings.",
        "scorecard" => "The full ranking first, with the figures above it. For reviews that go line by line.",
        "mosaic" => "A tall main chart with figures and smaller charts fitted around it. For one page that has to show several sides of a subject.",
        "columns" => "Three columns, each headed by a figure. For subjects with two or three themes of equal weight.",
        "sidebar" => "Message and figures on a quiet field of colour, the evidence beside it. For reports with a clear point and a brand colour.",
        "broadsheet" => "Reads like a newspaper page: one headline carries the finding, and the rest is arranged around it by importance.",
        "poster" => "One number, very large. For a finding strong enough to stand alone on a screen or a slide.",
        "ledger" => "A dense working page with a full ranked table, for people who come back every day to look things up.",
        "duel" => "Two groups face each other row by row, so the gap between them is the picture.",
        "atlas" => "A wall of comparable charts with a guide beside it, for exploring a pattern across many groups.",
        _ => "A written memo with numbered figures, to be read from top to bottom or printed.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_direction_can_be_read() {
        for kind in ALL {
            for seed in 0..150 {
                let d = make(kind, "retail", seed);
                for k in [&d.base, &d.field] {
                    assert!(contrast(&k.ink, &k.bg) >= 4.5, "{} ink {}", d.id, contrast(&k.ink, &k.bg));
                    assert!(contrast(&k.soft, &k.bg) >= 4.4, "{} soft {}", d.id, contrast(&k.soft, &k.bg));
                }
                assert!(contrast(&d.base.accent, &d.base.bg) >= 3.0, "{} accent", d.id);
                assert!(stock(&d.base.bg, &d.base.accent).is_none(), "{} is a stock pair: {} {}", d.id, d.base.bg, d.base.accent);
                assert!(d.data.len() >= 4, "{} has {} series colours", d.id, d.data.len());
            }
        }
    }

    #[test]
    fn working_reports_stay_quiet() {
        for kind in PRO {
            for seed in 0..200 {
                let d = make(kind, "finance", seed);
                assert!(lab(&d.field.bg).l > 0.94 && lab(&d.field.bg).chroma() < 0.008, "{} has coloured paper {}", d.id, d.field.bg);
                assert!(lab(&d.base.accent).chroma() < 0.115 && lab(&d.base.accent).l < 0.56, "{} is loud: {}", d.id, d.base.accent);
                assert!(contrast(&d.base.accent, &d.base.bg) > 4.5, "{}", d.id);
            }
        }
    }

    #[test]
    fn a_brand_colour_is_taken_up() {
        let d = make("executive", "retail", 3).branded("0b5cab").unwrap();
        assert_eq!(d.base.accent, "#0B5CAB");
        let d = make("scorecard", "retail", 3).branded("#FFD500").unwrap();
        assert!(contrast(&d.base.accent, "#FFFFFF") >= 4.5 && d.name.contains("darkened"));
        assert!(make("executive", "retail", 3).branded("blue").is_err());
    }

    #[test]
    fn the_usual_suspects_are_recognised() {
        assert!(stock("#F7F1E5", "#C8401E").is_some());
        assert!(stock("#FFFFFF", "#4F46E5").is_some());
        assert!(stock("#0B0F14", "#22E59A").is_some());
        assert!(stock("#FBE3D6", "#7A1230").is_none());
    }
}
