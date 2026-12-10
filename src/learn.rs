//! Learns what a person likes from pictures of designs they like, and from ones they do not.
use crate::color::{contrast, hue_gap, lab, lab_of, linear, Lab};
use crate::style::{Direction, Rng};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Taste {
    pub name: String,
    pub liked: bool,
    /// What a person or an AI said about it, in words.
    #[serde(default)]
    pub notes: String,
    pub paper: String,
    pub ink: String,
    pub accent: String,
    /// How much of the picture is not background, 0 to 1.
    pub busy: f64,
    /// Width over height.
    pub shape: f64,
}

struct Group {
    at: Lab,
    share: f64,
    hex: String,
}

/// The main colours of a picture, the largest first.
fn groups(px: &[(Lab, [u8; 3])], k: usize) -> Vec<Group> {
    let d = |a: Lab, b: Lab| (a.l - b.l).powi(2) + (a.a - b.a).powi(2) + (a.b - b.b).powi(2);
    // Start far apart, so a small strong accent gets a group of its own.
    let mut r = Rng::new(7);
    let mut seeds = vec![px[(r.unit() * px.len() as f64) as usize].0];
    while seeds.len() < k {
        let Some(far) = px.iter().map(|p| (p.0, seeds.iter().map(|s| d(p.0, *s)).fold(f64::MAX, f64::min))).max_by(|a, b| a.1.total_cmp(&b.1)) else { break };
        seeds.push(far.0);
    }
    let mut sums = vec![];
    for _ in 0..12 {
        sums = vec![(0.0, 0.0, 0.0, 0.0, [0f64; 3]); seeds.len()];
        for (c, rgb) in px {
            let i = (0..seeds.len()).min_by(|&a, &b| d(*c, seeds[a]).total_cmp(&d(*c, seeds[b]))).unwrap_or(0);
            let s = &mut sums[i];
            s.0 += c.l;
            s.1 += c.a;
            s.2 += c.b;
            s.3 += 1.0;
            (0..3).for_each(|j| s.4[j] += rgb[j] as f64);
        }
        for (s, v) in seeds.iter_mut().zip(&sums) {
            if v.3 > 0.0 {
                *s = Lab { l: v.0 / v.3, a: v.1 / v.3, b: v.2 / v.3 };
            }
        }
    }
    let mut out: Vec<Group> = seeds
        .iter()
        .zip(&sums)
        .filter(|(_, v)| v.3 > 0.0)
        .map(|(s, v)| {
            let c = v.4.map(|x| (x / v.3).round() as u8);
            Group { at: *s, share: v.3 / px.len() as f64, hex: format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]) }
        })
        .collect();
    out.sort_by(|a, b| b.share.total_cmp(&a.share));
    out
}

pub fn look(path: &Path, liked: bool, notes: &str) -> Result<Taste> {
    let img = image::open(path).with_context(|| format!("cannot read the picture {}", path.display()))?;
    let shape = img.width() as f64 / img.height().max(1) as f64;
    let small = img.thumbnail(220, 220).to_rgb8();
    let px: Vec<(Lab, [u8; 3])> = small.pixels().map(|p| (lab_of(linear(&format!("#{:02X}{:02X}{:02X}", p[0], p[1], p[2]))), p.0)).collect();
    let g = groups(&px, 9);
    let paper = g.first().context("the picture is empty")?;
    let ink = g.iter().max_by(|a, b| contrast(&a.hex, &paper.hex).total_cmp(&contrast(&b.hex, &paper.hex))).unwrap_or(paper);
    let accent = g.iter().skip(1).filter(|c| c.share > 0.002).max_by(|a, b| a.at.chroma().total_cmp(&b.at.chroma())).unwrap_or(ink);
    Ok(Taste { name: path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), liked, notes: notes.into(), paper: paper.hex.clone(), ink: ink.hex.clone(), accent: accent.hex.clone(), busy: ((1.0 - paper.share) * 100.0).round() / 100.0, shape: (shape * 100.0).round() / 100.0 })
}

/// How close a direction is to what this person likes, 0 to 1. Half when nothing is known.
pub fn affinity(d: &Direction, taste: &[Taste]) -> f64 {
    if taste.is_empty() {
        return 0.5;
    }
    let bg = lab(if d.archetype == "poster" { &d.field.bg } else { &d.base.bg });
    let accent = lab(&d.base.accent);
    let close = |t: &Taste| {
        let (p, a) = (lab(&t.paper), lab(&t.accent));
        let paper = (-((p.l - bg.l).powi(2) + (p.a - bg.a).powi(2) + (p.b - bg.b).powi(2)).sqrt() / 0.14).exp();
        let hue = 1.0 - hue_gap(a.hue(), accent.hue()) / 180.0;
        let strength = 1.0 - ((a.chroma() - accent.chroma()).abs() / 0.2).min(1.0);
        let dense = match d.archetype.as_str() {
            "poster" | "memo" => 0.15,
            "ledger" | "atlas" => 0.45,
            _ => 0.3,
        };
        0.45 * paper + 0.25 * hue + 0.15 * strength + 0.15 * (1.0 - (t.busy - dense).abs())
    };
    let best = |liked: bool| taste.iter().filter(|t| t.liked == liked).map(&close).fold(0.0, f64::max);
    (0.5 + 0.5 * best(true) - 0.5 * best(false)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::make;

    #[test]
    fn a_picture_gives_up_its_colours() {
        let mut img = image::RgbImage::from_pixel(400, 250, image::Rgb([250, 235, 225]));
        for (x, y, p) in img.enumerate_pixels_mut() {
            if y < 60 && x < 300 && (x / 3) % 2 == 0 {
                *p = image::Rgb([25, 25, 35]);
            }
            if (150..200).contains(&y) && x < 120 {
                *p = image::Rgb([180, 30, 60]);
            }
        }
        let f = std::env::temp_dir().join(format!("tm_pic_{}.png", std::process::id()));
        img.save(&f).unwrap();
        let t = look(&f, true, "").unwrap();
        std::fs::remove_file(f).ok();
        assert!(crate::color::distance(&t.paper, "#FAEBE1") < 0.03, "{t:?}");
        assert!(crate::color::distance(&t.accent, "#B41E3C") < 0.06, "{t:?}");
    }

    #[test]
    fn liking_pulls_and_disliking_pushes() {
        let d = make("broadsheet", "retail", 5);
        let t = |liked| Taste { name: "x".into(), liked, notes: String::new(), paper: d.base.bg.clone(), ink: d.base.ink.clone(), accent: d.base.accent.clone(), busy: 0.3, shape: 1.6 };
        assert!(affinity(&d, &[t(true)]) > 0.9 && affinity(&d, &[t(false)]) < 0.1);
        assert_eq!(affinity(&d, &[]), 0.5);
    }
}
