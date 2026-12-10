//! Picks a few directions that suit the story, differ from past reports, and differ from each other,
//! and draws them small so a person can choose by eye.
use crate::color::{hue_gap, lab};
use crate::compose::{build, suits, Words, PAGE};
use crate::learn::affinity;
use crate::memory::{alike, pages, print, Memory, Print};
use crate::pbir::Report;
use crate::story::Story;
use crate::style::{domain, hash, make, Direction, ALL, BOLD, PRO};
use anyhow::{bail, Result};
use image::{Rgb, RgbImage};
use serde_json::Value;

pub struct Offer {
    pub direction: Direction,
    pub report: Report,
    /// The most similar report in memory, and how alike they are.
    pub like: Option<(String, f64)>,
    score: f64,
    print: Print,
}

/// Above this, a new page would remind people of an old one. Working reports share white paper and
/// plain charts by nature, so they are allowed to be closer.
pub fn too_alike(d: &Direction) -> f64 {
    if d.calm() {
        0.86
    } else {
        0.62
    }
}

#[allow(clippy::too_many_arguments)]
pub fn offers(words: &Words, s: &Story, mem: &Memory, n: usize, only: Option<&str>, bold: bool, accent: Option<&str>, salt: u64) -> Result<Vec<Offer>> {
    let t = words.t;
    let about = domain(t);
    if let Some(k) = only.filter(|k| !ALL.contains(k)) {
        bail!("there is no style called \"{k}\"; use one of: {}", ALL.join(", "));
    }
    let from: &[&str] = if only.is_some() {
        &ALL
    } else if bold {
        &BOLD
    } else {
        &PRO
    };
    let mut all: Vec<Offer> = vec![];
    for kind in from.iter().filter(|k| only.is_none_or(|o| o == **k)) {
        let fit = suits(kind, t, s);
        if fit == 0.0 {
            continue;
        }
        for i in 0..18u64 {
            // Small seeds make ids people can retype.
            let seed = (hash(&t.name) ^ salt.wrapping_mul(0x9E37_79B9)).wrapping_add(i * 7919) % 65521;
            let mut direction = make(kind, about, seed);
            if let Some(a) = accent {
                direction = direction.branded(a)?;
            }
            let report = build(words, s, &direction)?;
            let Some(p) = pages(&report).first().map(|p| print(p, "")) else { continue };
            let like = mem.nearest(&p, "").map(|(r, v)| (r.name.clone(), v));
            let near = like.as_ref().map_or(0.0, |l| l.1);
            if near > too_alike(&direction) {
                continue;
            }
            let score = 0.45 * fit + 0.35 * (1.0 - near) + 0.2 * affinity(&direction, &mem.taste);
            all.push(Offer { direction, report, like, score, print: p });
        }
    }
    let mut out: Vec<Offer> = vec![];
    while out.len() < n && !all.is_empty() {
        let worth = |o: &Offer| {
            let near = out.iter().map(|p| alike(&p.print, &o.print).0).fold(0.0, f64::max);
            let repeat = out.iter().any(|p| p.direction.archetype == o.direction.archetype) && only.is_none();
            let hue = |d: &Direction| lab(&d.base.accent).hue();
            let same_colour = accent.is_none() && out.iter().any(|p| hue_gap(hue(&p.direction), hue(&o.direction)) < 25.0);
            let same_paper = out.last().is_some_and(|p| p.direction.cards() == o.direction.cards());
            o.score - 0.5 * near - if repeat { 1.0 } else { 0.0 } - if same_colour { 0.25 } else { 0.0 } - if same_paper && o.direction.calm() { 0.08 } else { 0.0 }
        };
        let best = (0..all.len()).max_by(|&a, &b| worth(&all[a]).total_cmp(&worth(&all[b]))).expect("not empty");
        out.push(all.swap_remove(best));
    }
    if out.is_empty() {
        bail!("every design I tried looks too much like an earlier report; ask for another style, or clear the memory");
    }
    Ok(out)
}

/// A direction from its id, such as "duel-1f3a".
pub fn by_id(id: &str, about: &str) -> Result<Direction> {
    let parsed = id.rsplit_once('-').and_then(|(k, s)| Some((k, u64::from_str_radix(s, 16).ok()?)));
    match parsed {
        Some((k, seed)) if ALL.contains(&k) => Ok(make(k, about, seed)),
        _ => bail!("\"{id}\" is not a design; use an id from the proposals, such as duel-1f3a"),
    }
}

// ---- sketches -----------------------------------------------------------------------------------

fn rgb(hex: &str) -> Rgb<u8> {
    let at = |i: usize| hex.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(128);
    Rgb([at(1), at(3), at(5)])
}

fn rect(img: &mut RgbImage, x: f64, y: f64, w: f64, h: f64, c: Rgb<u8>) {
    let (x1, y1) = (((x + w).round() as i64).min(img.width() as i64), ((y + h.max(1.0)).round() as i64).min(img.height() as i64));
    for j in (y.round() as i64).max(0)..y1 {
        for i in (x.round() as i64).max(0)..x1 {
            img.put_pixel(i as u32, j as u32, c);
        }
    }
}

/// The pages side by side, text as lines and charts as blocks, in their real colours and proportions.
pub fn sheet(offers: &[Offer]) -> RgbImage {
    let (gap, high) = (36.0, 420.0);
    let wide: f64 = offers.iter().map(|o| high * o.direction.width / o.direction.height + gap).sum::<f64>() + gap;
    let mut img = RgbImage::from_pixel(wide as u32, (high + 2.0 * gap) as u32, Rgb([128, 128, 128]));
    let mut left = gap;
    for o in offers {
        let d = &o.direction;
        let k = high / d.height;
        rect(&mut img, left, gap, d.width * k, high, rgb(if d.calm() { &d.field.bg } else { &d.base.bg }));
        for (_, v) in o.report.files.iter().filter(|f| f.0.ends_with("visual.json") && f.0.contains(&format!("/{PAGE}/"))) {
            let p = |n: &str| v["position"][n].as_f64().unwrap_or(0.0) * k;
            let (x, y, w, h) = (left + p("x"), gap + p("y"), p("width"), p("height"));
            let on_field = !d.calm()
                && d.field.bg != d.base.bg
                && o.report.files.iter().any(|(f, b)| {
                    f.contains("/field/") && {
                        let q = |n: &str| b["position"][n].as_f64().unwrap_or(0.0);
                        let (cx, cy) = (p("x") / k + 4.0, p("y") / k + 4.0);
                        cx >= q("x") && cx < q("x") + q("width") && cy >= q("y") && cy < q("y") + q("height")
                    }
                });
            let skin = if on_field { &d.field } else { &d.base };
            let objects = &v["visual"]["objects"];
            let literal = |path: &str| objects.pointer(path).and_then(Value::as_str).map(|s| s.trim_matches('\'').to_string());
            match v["visual"]["visualType"].as_str().unwrap_or("") {
                "shape" if objects.get("text").is_some() => {
                    let size = literal("/text/1/properties/fontSize/expr/Literal/Value").and_then(|s| s.trim_end_matches('D').parse::<f64>().ok()).unwrap_or(10.0) * 4.0 / 3.0 * k;
                    let ink = literal("/text/1/properties/fontColor/solid/color/expr/Literal/Value").unwrap_or(skin.ink.clone());
                    let rows = (h / (size * 1.2)).floor().max(1.0) as usize;
                    for r in 0..rows {
                        let long = if size > 60.0 {
                            size * 0.6
                        } else if r + 1 == rows {
                            w * 0.62
                        } else {
                            w * 0.95
                        };
                        let right = literal("/text/1/properties/horizontalAlignment/expr/Literal/Value").is_some_and(|a| a == "right");
                        rect(&mut img, if right { x + w - long.min(40.0) } else { x }, y + size * (0.3 + 1.2 * r as f64), if right { long.min(40.0) } else { long }, (size * 0.5).max(1.0), rgb(&ink));
                    }
                }
                "shape" => {
                    if let Some(c) = literal("/fill/0/properties/fillColor/solid/color/expr/Literal/Value") {
                        rect(&mut img, x, y, w, h, rgb(&c));
                    }
                }
                "slicer" => rect(&mut img, x, y + h * 0.5, w, h * 0.4, rgb(&skin.line)),
                "tableEx" | "pivotTable" => {
                    for r in 0..(h / 9.0) as usize {
                        rect(&mut img, x, y + 4.0 + 9.0 * r as f64, w * 0.2, 2.0, rgb(&skin.soft));
                        rect(&mut img, x + w * 0.45, y + 3.0 + 9.0 * r as f64, w * (0.3 - 0.012 * r as f64).max(0.05), 4.0, rgb(&skin.accent));
                        rect(&mut img, x, y + 9.0 * r as f64, w, 1.0, rgb(&skin.line));
                    }
                }
                "image" if v["name"] == "duel" => {
                    let (mid, row) = (x + w / 2.0, h / 5.0);
                    for (r, (a, b)) in [(0.45, 0.95), (0.95, 0.93), (0.02, 0.4), (0.02, 0.63), (0.9, 0.95)].iter().enumerate() {
                        let (y, long) = (y + row * (r as f64 + 0.3), w * 0.36);
                        rect(&mut img, mid - 92.0 * k - long * a, y, long * a, row * 0.4, rgb(&d.field.accent));
                        rect(&mut img, mid + 92.0 * k, y, long * b, row * 0.4, rgb(&d.base.accent));
                    }
                }
                "image" => {
                    let step = (h / 10.0).clamp(5.0, 14.0);
                    let cols = (w / step) as usize;
                    for c in 0..cols {
                        for r in 0..(h / step) as usize {
                            let lit = c >= cols / 2 && r < 4;
                            rect(&mut img, x + c as f64 * step, y + r as f64 * step, step * 0.6, step * 0.6, rgb(if lit { &skin.accent } else { &skin.line }));
                        }
                    }
                }
                _ => {
                    for (r, long) in [0.85, 0.6, 0.36, 0.2].iter().enumerate() {
                        rect(&mut img, x + w * 0.12, y + h * (0.12 + 0.22 * r as f64), w * long, h * 0.13, rgb(if r == 0 { &skin.accent } else { &skin.quiet }));
                    }
                }
            }
        }
        left += d.width * k + gap;
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposals_are_varied_and_avoid_the_past() {
        let mut t = crate::live::tests::shop();
        let st = crate::insight::study(&mut t);
        let s = Story::with(&mut t, &st, None).unwrap();
        let w = Words::new(&t);
        let mut mem = Memory::default();
        let mut seen: Vec<String> = vec![];
        for round in 0..4 {
            let o = offers(&w, &s, &mem, 3, None, round % 2 == 1, None, round).unwrap();
            let kinds: std::collections::HashSet<_> = o.iter().map(|o| o.direction.archetype.clone()).collect();
            assert_eq!(kinds.len(), 3);
            for x in &o {
                assert!(!seen.contains(&x.direction.id), "{} offered twice", x.direction.id);
                assert!(x.like.as_ref().is_none_or(|l| l.1 <= too_alike(&x.direction)));
                assert_eq!(x.direction.calm(), round % 2 == 0);
                assert_eq!(by_id(&x.direction.id, domain(&t)).unwrap().name, x.direction.name);
                seen.push(x.direction.id.clone());
                mem.remember(&x.direction.id, &x.report);
            }
            assert!(sheet(&o).width() > 600);
        }
    }
}
