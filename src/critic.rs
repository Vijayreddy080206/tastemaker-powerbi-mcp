//! Looks for the habits that make a report look generated, and for plain mistakes.
//!
//! The score is a count of known habits, not a proof of who made the page. Zero means none of them
//! was found.
use crate::color::{contrast, lab};
use crate::memory::{is_data, is_number, Item, Page};
use crate::style::stock;
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Serialize)]
pub struct Tell {
    pub sign: &'static str,
    pub points: f64,
    pub seen: String,
    pub fix: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Verdict {
    pub page: String,
    /// 0 to 100.
    pub score: f64,
    pub tells: Vec<Tell>,
}

/// Colours of the most used web toolkit, which language models reach for by default.
const TOOLKIT: &str = "F8FAFC F1F5F9 E2E8F0 CBD5E1 94A3B8 64748B 475569 334155 1E293B 0F172A F9FAFB F3F4F6 E5E7EB D1D5DB 9CA3AF 6B7280 4B5563 374151 1F2937 111827 FAFAF9 F5F5F4 E7E5E4 D6D3D1 A8A29E 78716C 57534E 44403C 292524 1C1917 EEF2FF E0E7FF C7D2FE A5B4FC 818CF8 6366F1 4F46E5 4338CA 3730A3 312E81 1E1B4B 34D399 10B981 059669 047857 93C5FD 60A5FA 3B82F6 2563EB 1D4ED8 1E40AF 38BDF8 0EA5E9 0284C7 22D3EE 06B6D4 0891B2 FBBF24 F59E0B D97706 B45309 FB923C F97316 EA580C F87171 EF4444 DC2626 B91C1C FB7185 F43F5E E11D48 9F1239 881337 2DD4BF 14B8A6 0D9488 0F766E A78BFA 8B5CF6 7C3AED";
const FACTORY: &str = "118DFF 12239E E66C37 6B007B E044A7 744EC2 D9B300 D64550";

fn same(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Whether a title only names its fields ("Revenue by region") instead of saying something.
fn only_names(t: &str) -> bool {
    let low = format!(" {} ", t.to_lowercase());
    let digits = t.chars().any(|c| c.is_ascii_digit());
    let joins = [" by ", " vs ", " vs. ", " per ", " over ", " split ", " breakdown ", " distribution ", " overview ", " trend ", " share "].iter().any(|w| low.contains(w));
    joins || (!digits && t.split_whitespace().count() <= 4)
}

pub fn judge(p: &Page) -> Verdict {
    let mut out: Vec<Tell> = vec![];
    let mut tell = |sign, points, seen: String, fix| out.push(Tell { sign, points, seen, fix });
    let data: Vec<&Item> = p.items.iter().filter(|i| is_data(&i.kind)).collect();
    let cards: Vec<&Item> = data.iter().copied().filter(|i| is_number(&i.kind)).collect();
    let charts: Vec<&Item> = data.iter().copied().filter(|i| !is_number(&i.kind)).collect();

    let lined = |f: &dyn Fn(&Item, &Item) -> bool| cards.iter().map(|a| cards.iter().filter(|b| same(a.w, b.w, 6.0) && same(a.h, b.h, 6.0) && f(a, b)).count()).max().unwrap_or(0);
    let (row, stack) = (lined(&|a, b| same(a.y, b.y, 10.0)), lined(&|a, b| same(a.x, b.x, 10.0)));
    if row.max(stack) >= 3 {
        let way = if row >= stack { "row" } else { "column" };
        tell("identical number cards", 22.0, format!("{} cards of the same size in a {way}", row.max(stack)), "Show one number large, or set the numbers as text in a column or a line.");
    }

    // A drawing made by a measure is a chart too.
    let areas: Vec<f64> = p.items.iter().filter(|i| (is_data(&i.kind) && !is_number(&i.kind)) || i.kind == "image").map(|i| i.w * i.h).collect();
    if areas.len() >= 3 {
        let (top, mid) = (areas.iter().copied().fold(0.0, f64::max), median(areas.clone()));
        if top < mid * 1.6 {
            tell("no focal point", 14.0, format!("the largest of {} charts is only {:.1} times the middle one", areas.len(), top / mid.max(1.0)), "Make the chart that carries the message at least twice the size of the others.");
        }
    }

    let framed = data.iter().filter(|i| i.framed).count();
    if data.len() >= 4 && framed * 10 >= data.len() * 7 {
        let round = data.iter().filter(|i| i.framed && i.round).count();
        tell("everything in a box", if round * 2 > framed { 14.0 } else { 10.0 }, format!("{framed} of {} visuals sit in their own box{}", data.len(), if round * 2 > framed { " with rounded corners" } else { "" }), "Drop the boxes. Separate things with space and an occasional hairline.");
    }

    let dark = |i: &&Item| i.fill.as_ref().is_some_and(|f| lab(f).l < 0.5);
    let banner = p.items.iter().filter(dark).find(|i| (i.w >= p.w * 0.9 && i.y < 20.0 && (36.0..p.h * 0.18).contains(&i.h)) || (i.h >= p.h * 0.9 && (120.0..p.w * 0.26).contains(&i.w)));
    if let Some(b) = banner {
        tell("dark banner or sidebar", 10.0, format!("a {:.0} by {:.0} block of {}", b.w, b.h, b.fill.clone().unwrap_or_default()), "Let the headline stand on the page itself.");
    }

    let mut used: Vec<&String> = p.items.iter().flat_map(|i| &i.colors).chain(&p.theme).chain(std::iter::once(&p.bg)).collect();
    used.sort();
    used.dedup();
    let from = |list: &str| used.iter().filter(|c| list.contains(c.trim_start_matches('#'))).map(|c| c.as_str()).collect::<Vec<_>>();
    let (kit, factory) = (from(TOOLKIT), from(FACTORY));
    if kit.len() >= 3 {
        tell("toolkit colours", 14.0, format!("{} colours straight from a web toolkit, such as {}", kit.len(), kit[..3].join(", ")), "Mix a palette for this subject instead of taking the default greys.");
    }
    if factory.len() >= 3 {
        tell("factory colours", 8.0, format!("Power BI's own default colours: {}", factory[..3].join(", ")), "Set a theme of your own.");
    }
    let accents = p.items.iter().flat_map(|i| &i.colors).filter(|c| lab(c).chroma() > 0.08);
    if let Some(s) = accents.into_iter().find_map(|c| stock(&p.bg, c)) {
        tell("a colour pair everyone has seen", 12.0, s.into(), "Keep the paper or the accent, and change the other.");
    }

    if p.fonts.iter().all(|f| f.starts_with("Segoe UI")) {
        tell("default typeface", 3.0, "only Segoe UI".into(), "Pair a display face with a text face that suits the subject.");
    }

    let titles: Vec<&Item> = charts.iter().copied().filter(|i| i.title.is_some() || i.live).collect();
    let names: Vec<&str> = titles.iter().filter(|i| !i.live).filter_map(|i| i.title.as_deref()).filter(|t| only_names(t)).collect();
    if names.len() >= 2 && names.len() * 10 >= titles.len() * 6 {
        tell("titles that say nothing", 14.0, format!("{} of {} only name their fields, such as \"{}\"", names.len(), titles.len(), names[0]), "Write what the chart shows: \"Clothing brings in nearly half\", not \"Revenue by category\".");
    }

    let round = data.iter().filter(|i| ["pieChart", "donutChart", "gauge"].contains(&i.kind.as_str())).count();
    if round > 1 {
        tell("pie, donut or gauge", 5.0, format!("{round} on the page"), "Bars can be compared; slices cannot.");
    }
    let drawn: Vec<&str> = p
        .items
        .iter()
        .filter(|i| crate::memory::is_data(&i.kind) && !crate::memory::is_number(&i.kind))
        .map(|i| match i.kind.as_str() {
            "barChart" | "clusteredBarChart" | "columnChart" | "clusteredColumnChart" => "bars",
            k => k,
        })
        .collect();
    let bars = drawn.iter().filter(|k| **k == "bars").count();
    if bars >= 4 && bars * 5 >= drawn.len() * 4 {
        tell("the same chart over and over", 16.0, format!("{bars} of {} charts are bars", drawn.len()), "Ask what each chart is for. Parts of a whole, two numbers together, a spread and a trend each have a form of their own.");
    }
    if data.iter().any(|i| i.kind.contains("ComboChart")) {
        tell("two scales in one chart", 5.0, "a combo chart".into(), "Two scales can be made to show anything. Use two small charts.");
    }

    let claims = |w: &str| w.split_whitespace().count() >= 4 || w.contains(['%', '$']);
    let typed: Vec<&Item> = p.items.iter().filter(|i| !i.live && !is_data(&i.kind) && claims(&i.words) && i.words.split(|c: char| !c.is_ascii_digit() && c != ',').any(|w| w.len() >= 2 && w.chars().any(|c| c.is_ascii_digit()) && !is_plain(w))).collect();
    if let Some(i) = typed.iter().find(|i| !i.words.to_lowercase().contains("source")) {
        let s: String = i.words.chars().take(60).collect();
        tell("typed numbers", 8.0, format!("\"{}\" will be wrong after the next refresh", s.trim()), "Use live text, so the number is calculated.");
    }

    if same(p.w, 1280.0, 1.0) && same(p.h, 720.0, 1.0) {
        tell("default page", 3.0, "1280 by 720".into(), "Choose the page shape for the content.");
    }
    if p.pane {
        tell("filter pane left open", 3.0, "it takes a fifth of the screen".into(), "Hide it and place the filters that matter.");
    }

    let mut hits = vec![];
    for (i, a) in data.iter().enumerate() {
        for b in &data[i + 1..] {
            let (dx, dy) = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x), (a.y + a.h).min(b.y + b.h) - a.y.max(b.y));
            if dx > 4.0 && dy > 4.0 {
                hits.push(format!("{} and {}", a.id, b.id));
            }
        }
    }
    if !hits.is_empty() {
        tell("overlapping visuals", 10.0, hits[..hits.len().min(3)].join("; "), "Move them apart.");
    }
    let off: Vec<&str> = p.items.iter().filter(|i| i.x < -1.0 || i.y < -1.0 || i.x + i.w > p.w + 1.0 || i.y + i.h > p.h + 1.0).map(|i| i.id.as_str()).collect();
    if !off.is_empty() {
        tell("off the page", 8.0, off[..off.len().min(3)].join(", "), "Bring them back inside the page.");
    }

    out.sort_by(|a, b| b.points.total_cmp(&a.points));
    Verdict { page: p.name.clone(), score: out.iter().fold(0.0, |s, t| s + t.points).min(100.0), tells: out }
}

/// Years, and the ten or hundred in "out of every 100", are not figures from the data.
fn is_plain(w: &str) -> bool {
    matches!(w, "10" | "100") || (w.len() == 4 && (w.starts_with("19") || w.starts_with("20")))
}

/// Checks a photograph of a page for visuals that came out empty.
pub fn inspect(photo: &Path, p: &Page) -> anyhow::Result<Vec<String>> {
    let img = image::open(photo)?.to_rgb8();
    let (sx, sy) = (img.width() as f64 / p.w, img.height() as f64 / p.h);
    let mut out = vec![];
    for i in p.items.iter().filter(|i| is_data(&i.kind) || i.kind == "image" || i.live) {
        // A table without rows still shows its header, so look below that.
        let head = if ["tableEx", "pivotTable"].contains(&i.kind.as_str()) { (i.h * 0.3).min(64.0) } else { 0.0 };
        let (x0, y0) = ((i.x * sx).max(0.0) as u32, ((i.y + head) * sy).max(0.0) as u32);
        let (x1, y1) = ((((i.x + i.w) * sx) as u32).min(img.width()), (((i.y + i.h) * sy) as u32).min(img.height()));
        if x1 <= x0 + 4 || y1 <= y0 + 4 {
            continue;
        }
        let first = img.get_pixel(x0 + 1, y0 + 1).0;
        let (mut n, mut marks) = (0u32, 0u32);
        for y in (y0..y1).step_by(2) {
            for x in (x0..x1).step_by(2) {
                n += 1;
                let q = img.get_pixel(x, y).0;
                marks += u32::from((0..3).map(|c| (q[c] as i32 - first[c] as i32).abs()).sum::<i32>() > 40);
            }
        }
        if (marks as f64) < n as f64 * 0.002 {
            out.push(format!("\"{}\" ({}) looks empty in the photograph", i.id, i.kind));
        }
    }
    Ok(out)
}

/// Whether one of Power BI's own message bars lies over the top of a page in a photograph.
pub fn covered(photo: &Path, p: &Page) -> anyhow::Result<bool> {
    let im = image::open(photo)?.to_rgb8();
    let paper = crate::color::linear(&p.bg);
    let near = |a: &image::Rgb<u8>, b: &[u8; 3]| a.0.iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= 1);
    // The bar is an even grey from edge to edge, just below the top, and not the colour of the page.
    let y = (24.0 * im.height() as f64 / p.h.max(1.0)) as u32;
    let tone = im.get_pixel(im.width() * 3 / 5, y.min(im.height() - 1)).0;
    let even = (0..im.width()).filter(|x| near(im.get_pixel(*x, y.min(im.height() - 1)), &tone)).count() as f64 / im.width() as f64;
    let hex = format!("#{:02X}{:02X}{:02X}", tone[0], tone[1], tone[2]);
    let apart = crate::color::linear(&hex).iter().zip(paper).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    Ok(even > 0.7 && apart > 0.02 && tone.iter().all(|t| *t > 225))
}

/// Text that would be hard to read, for pages made elsewhere.
pub fn faint(p: &Page) -> Vec<String> {
    let mut out = vec![];
    for i in p.items.iter().filter(|i| i.kind == "textbox" && !i.words.trim().is_empty()) {
        let under = p.items.iter().rev().find(|b| b.fill.is_some() && b.id != i.id && b.x <= i.x + 1.0 && b.y <= i.y + 1.0 && b.x + b.w >= i.x + i.w * 0.6 && b.y + b.h >= i.y + i.h * 0.6);
        let bg = i.fill.clone().or(under.and_then(|b| b.fill.clone())).unwrap_or(p.bg.clone());
        if let Some(c) = i.colors.iter().filter(|c| Some(*c) != i.fill.as_ref()).find(|c| contrast(c, &bg) < 3.0) {
            out.push(format!("\"{}\" uses {c} on {bg}: contrast {:.1}, and 4.5 is the least for text", i.id, contrast(c, &bg)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::{build, Words};
    use crate::memory::pages;
    use crate::pbir::Report;
    use crate::style::{make, ALL};
    use serde_json::json;

    #[test]
    fn our_own_pages_keep_the_rules() {
        let mut t = crate::live::tests::shop();
        let st = crate::insight::study(&mut t);
        let s = crate::story::Story::with(&mut t, &st, None).unwrap();
        let w = Words::new(&t);
        for kind in ALL {
            for seed in 0..40 {
                let d = make(kind, "retail", seed);
                let v = judge(&pages(&build(&w, &s, &d).unwrap())[0]);
                // The titles of the automatic story are for a writer to replace, and columns are equal on purpose.
                let v = Verdict { score: v.tells.iter().filter(|x| x.sign != "titles that say nothing" && !(kind == "columns" && x.sign == "no focal point")).map(|x| x.points).sum(), ..v };
                assert!(v.score <= 14.0, "{}: {:#?}", d.id, v.tells);
            }
        }
    }

    #[test]
    fn the_standard_generated_page_is_caught() {
        let lit = |s: &str| json!({"expr": {"Literal": {"Value": s}}});
        let mut files = vec![("definition/pages/p/page.json".to_string(), json!({"displayName": "Sales", "width": 1280, "height": 720}))];
        let mut put = |id: &str, kind: &str, at: [i32; 4], title: &str, fill: &str| {
            let c = json!({"title": [{"properties": {"text": lit(&format!("'{title}'"))}}], "border": [{"properties": {"show": lit("true"), "radius": lit("8D")}}]});
            let o = json!({"fill": [{"properties": {"fillColor": {"solid": {"color": lit(&format!("'{fill}'"))}}}}]});
            files.push((format!("definition/pages/p/visuals/{id}/visual.json"), json!({"name": id, "position": {"x": at[0], "y": at[1], "width": at[2], "height": at[3]}, "visual": {"visualType": kind, "objects": o, "visualContainerObjects": c}})));
        };
        put("top", "shape", [0, 0, 1280, 64], "", "#0F172A");
        for i in 0..4 {
            put(&format!("k{i}"), "card", [16 + i * 316, 78, 302, 104], "Total", "#475569");
        }
        for (i, t) in ["Revenue by Category", "Revenue by Season", "Share by Gender", "Orders by State"].iter().enumerate() {
            let i = i as i32;
            put(&format!("c{i}"), if i == 2 { "donutChart" } else { "columnChart" }, [16 + (i % 2) * 630, 196 + (i / 2) * 262, 618, 248], t, "#CBD5E1");
        }
        let v = judge(&pages(&Report { files, measures: vec![] })[0]);
        assert!(v.score > 85.0, "{v:#?}");
    }

    #[test]
    fn titles_are_told_apart() {
        for t in ["Revenue by Product Category", "Top Revenue Products", "Monthly Trend"] {
            assert!(only_names(t), "{t}");
        }
        for t in ["Clothing brings in nearly half of all revenue", "The season hardly changes what people spend", "45% of orders are for clothing"] {
            assert!(!only_names(t), "{t}");
        }
    }
}
