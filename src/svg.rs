//! Drawings Power BI has no chart for, made by DAX measures that return an SVG picture.
//!
//! They redraw with every filter like any other visual. All coordinates are whole numbers, because
//! a decimal turned into text takes a comma in half the world and breaks the picture there.
use crate::color::mix;
use crate::data::{cap, Table};
use crate::insight::who;
use crate::live::{cq, dq, filter, region, tq, written_dax, Metric};
use crate::style::Skin;

/// A DAX text expression built from fixed and calculated pieces.
struct Draw {
    parts: Vec<String>,
    fixed: String,
}

impl Draw {
    fn new(w: i64, h: i64) -> Draw {
        Draw { parts: vec![], fixed: format!("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' viewBox='0 0 {w} {h}'>") }
    }
    fn put(&mut self, s: &str) {
        self.fixed += s;
    }
    fn calc(&mut self, dax: &str) {
        self.parts.push(dq(&self.fixed));
        self.fixed.clear();
        self.parts.push(dax.to_string());
    }
    fn done(mut self) -> String {
        self.fixed += "</svg>";
        self.parts.push(dq(&self.fixed));
        self.parts.join("\n    & ")
    }
}

/// A colour inside a picture address, where # has another meaning.
fn ink(hex: &str) -> String {
    hex.replace('#', "%23")
}

/// Fixed text inside a picture address.
fn safe(s: &str) -> String {
    s.replace('%', "%25").replace('&', "%26amp;").replace('<', "%26lt;").replace('#', "%23")
}

/// Text from the data inside a picture address.
fn safe_dax(x: &str) -> String {
    format!("SUBSTITUTE(SUBSTITUTE({x}, \"&\", \"%26amp;\"), \"#\", \"%23\")")
}

/// Pictures cannot use the DIN that Power BI ships, but Windows has a near twin.
fn face(f: &str) -> String {
    match f {
        "DIN" => "Bahnschrift, Arial Narrow, Arial".into(),
        f => format!("{f}, Arial"),
    }
}

/// The number as words for a picture, in the metric's own format.
fn shown(t: &Table, m: &Metric, x: &str) -> String {
    match m {
        Metric::Rate(..) | Metric::Share => format!("SUBSTITUTE(FORMAT({x}, \"0%\"), \"%\", \"%25\")"),
        Metric::Count => written_dax(x, 0, m.most(t), region()),
        Metric::Sum(_) => format!("\"{}\" & {}", m.money(t), written_dax(x, 0, m.most(t), region())),
        _ => format!("\"{}\" & {}", m.money(t), written_dax(x, 2, m.most(t), region())),
    }
}

/// A hundred dots per group, filled to its rate. Nothing shows "none of them" as plainly.
#[allow(clippy::too_many_arguments)]
pub fn dots(t: &Table, by: usize, order: &[usize], m: &Metric, (w, h): (i64, i64), k: &Skin, figures: &str, body: &str) -> String {
    let c = &t.cols[by];
    let n = order.len().max(1) as i64;
    let gap = (w / 24).max(24);
    let each = (w - gap * (n - 1)) / n;
    // The count goes above the dots, or beside them when that leaves room for larger dots.
    let head = (h / 5).clamp(54, 96);
    let beside = (each * 34 / 100).max(150);
    let above = [(10, 10), (20, 5), (25, 4)].map(|(x, y)| (x, (each / x).min((h - head) / y), false));
    let next = [(10, 10), (20, 5)].map(|(x, y)| (x, ((each - beside) / x).min((h - 4) / y), true));
    let (cols, pitch, aside) = above.into_iter().chain(next).max_by_key(|g| g.1).unwrap_or((10, 10, false));
    let pitch = pitch.max(5);
    let r = (pitch * 38 / 100).max(2);
    let empty = mix(&k.bg, &k.ink, 0.17);
    let mut vars = String::new();
    let mut d = Draw::new(w, h);
    for (i, &level) in order.iter().enumerate() {
        let x = i as i64 * (each + gap);
        vars += &format!("VAR n{i} = ROUND(100 * CALCULATE({}, {}), 0) + 0\n", cq(&m.name(t)), filter(t, by, level));
        let group = safe(&who(c, &c.levels[level]));
        let top = if aside { 0 } else { head * 72 / 100 };
        if aside {
            let big = (beside * 46 / 100).min(h * 40 / 100);
            let small = (big / 4).clamp(13, 22);
            let tx = x + cols * pitch + pitch / 2;
            d.put(&format!("<text x='{tx}' y='{}' font-family='{}' font-size='{big}' font-weight='bold' fill='{}'>", big * 74 / 100, face(figures), ink(&k.ink)));
            d.calc(&format!("FORMAT(n{i}, \"0\")"));
            d.put(&format!("</text><g font-family='{}' font-size='{small}' fill='{}'><text x='{tx}' y='{}'>in 100</text><text x='{tx}' y='{}'>{group}</text></g>", face(body), ink(&k.soft), big * 74 / 100 + small * 15 / 10, big * 74 / 100 + small * 27 / 10));
        } else {
            let (big, small) = (head / 2, (head * 21 / 100).clamp(13, 19));
            d.put(&format!("<text x='{x}' y='{}' font-family='{}' font-size='{big}' font-weight='bold' fill='{}'>", head * 46 / 100, face(figures), ink(&k.ink)));
            d.calc(&format!("FORMAT(n{i}, \"0\")"));
            d.put(&format!("<tspan font-family='{}' font-weight='normal' font-size='{small}' fill='{}' dx='8'>in 100 {group}</tspan></text>", face(body), ink(&k.soft)));
        }
        d.calc(&format!("CONCATENATEX(GENERATESERIES(0, 99), \"<circle cx='\" & {} + MOD([Value], {cols}) * {pitch} & \"' cy='\" & {} + INT([Value] / {cols}) * {pitch} & \"' r='{r}' fill='\" & IF([Value] < n{i}, \"{}\", \"{}\") & \"'/>\", \"\", [Value])", x + r + 1, top + r + 1, ink(&k.accent), ink(&empty)));
    }
    format!("{vars}RETURN\n    {}", d.done())
}

/// Every group as a dot on one scale, with the ends and the average named.
pub fn strip(t: &Table, by: usize, m: &Metric, (w, h): (i64, i64), k: &Skin, body: &str) -> String {
    let c = &t.cols[by];
    let (col, me) = (format!("{}{}", tq(&t.name), cq(&c.name)), cq(&m.name(t)));
    let big = c.counts.iter().filter(|n| **n >= 5).count();
    let enough = if big >= 3 { 5 } else { 1 };
    let named = big <= 8;
    let pad = 14;
    let size = (h / 8).clamp(12, 16);
    let (mid, r, lane) = (h * 54 / 100, (h / 18).clamp(5, 9), if named { (h / 5).clamp(14, 44) } else { (h / 9).clamp(9, 18) });
    let x = |v: &str| format!("({pad} + INT(DIVIDE({v} - low, high - low, 0) * {}))", w - 2 * pad);
    let mut d = Draw::new(w, h);
    d.put(&format!("<g font-family='{}' font-size='{size}'><line x1='{pad}' x2='{}' y1='{mid}' y2='{mid}' stroke='{}'/>", face(body), w - pad, ink(&k.line)));
    d.put("<line x1='");
    d.calc(&x("typical"));
    d.put("' x2='");
    d.calc(&x("typical"));
    d.put(&format!("' y1='{}' y2='{}' stroke='{}' stroke-width='2'/>", size + 6, h - 4, ink(&k.line)));
    d.calc(&format!("CONCATENATEX(ranked, \"<circle cx='\" & {} & \"' cy='\" & {} + MOD([@r], 3) * {lane} & \"' r='{r}' fill='\" & IF([@v] = high || [@v] = low, \"{}\", \"{}\") & \"'/>\", \"\")", x("[@v]"), mid - lane, ink(&k.accent), ink(&k.quiet)));
    let foot = h - 6;
    if named {
        // Each name stands on the side of its dot that has room.
        d.calc(&format!(
            "CONCATENATEX(ranked, VAR at_x = {} RETURN \"<text fill='{}' y='\" & {} + MOD([@r], 3) * {lane} & \"' x='\" & IF(at_x > {half}, at_x - {gap} & \"' text-anchor='end'>\", at_x + {gap} & \"'>\") & {} & \" \" & {} & \"</text>\", \"\")",
            x("[@v]"),
            ink(&k.ink),
            mid - lane + size / 3,
            safe_dax(&col),
            shown(t, m, "[@v]"),
            half = w / 2,
            gap = r + 6
        ));
        d.put("<g>");
    } else {
        d.put(&format!("<text x='0' y='{foot}' fill='{}'>", ink(&k.ink)));
        d.calc(&format!("{} & \" \" & {}", safe_dax("lowest"), shown(t, m, "low")));
        d.put(&format!("</text><text x='{w}' y='{foot}' text-anchor='end' fill='{}'>", ink(&k.ink)));
        d.calc(&format!("{} & \" \" & {}", safe_dax("highest"), shown(t, m, "high")));
        d.put("</text><g>");
    }
    d.put(&format!("<text y='{size}' fill='{}' text-anchor='middle' x='", ink(&k.soft)));
    d.calc(&x("typical"));
    d.put("'>average ");
    d.calc(&shown(t, m, "typical"));
    d.put("</text></g></g>");
    format!(
        "VAR each_one = FILTER(ADDCOLUMNS(VALUES({col}), \"@v\", {me}), NOT ISBLANK([@v]) && NOT ISBLANK({col}) && CALCULATE(COUNTROWS({})) >= {enough})\nVAR low = MINX(each_one, [@v])\nVAR high = MAXX(each_one, [@v])\nVAR typical = {me}\nVAR lowest = MAXX(TOPN(1, each_one, [@v], ASC), {col})\nVAR highest = MAXX(TOPN(1, each_one, [@v], DESC), {col})\nVAR ranked = ADDCOLUMNS(each_one, \"@r\", RANKX(each_one, [@v], , ASC, Dense))\nRETURN\n    {}",
        tq(&t.name),
        d.done()
    )
}

/// Two groups back to back on a shared spine, one row per metric.
#[allow(clippy::too_many_arguments)]
pub fn duel(t: &Table, by: usize, (a, b): (usize, usize), metrics: &[Metric], (w, h): (i64, i64), spine: i64, left: &Skin, right: &Skin, figures: &str, body: &str) -> String {
    let n = metrics.len().max(1) as i64;
    let row = h / n;
    let bar = (row * 40 / 100).clamp(10, 46);
    let size = (row * 46 / 100).clamp(16, 44);
    let label = (row * 24 / 100).clamp(12, 18);
    let mid = w / 2;
    let room = mid - spine - size * 5;
    let mut vars = String::new();
    let mut d = Draw::new(w, h);
    for (i, m) in metrics.iter().enumerate() {
        let me = cq(&m.name(t));
        let y = i as i64 * row + row / 2;
        vars += &format!("VAR a{i} = CALCULATE({me}, {}) + 0\nVAR b{i} = CALCULATE({me}, {}) + 0\n", filter(t, by, a), filter(t, by, b));
        // A rate is drawn against 100%; anything else against the larger of the two.
        let full = if matches!(m, Metric::Rate(..)) { "1".to_string() } else { format!("MAX(a{i}, b{i})") };
        vars += &format!("VAR p{i} = INT({room} * DIVIDE(a{i}, {full}, 0))\nVAR q{i} = INT({room} * DIVIDE(b{i}, {full}, 0))\n");
        let base = y + size * 35 / 100;
        d.put(&format!("<rect y='{}' height='{bar}' fill='{}' x='", y - bar / 2, ink(&left.accent)));
        d.calc(&format!("({} - p{i})", mid - spine));
        d.put("' width='");
        d.calc(&format!("p{i}"));
        d.put(&format!("'/><text y='{base}' text-anchor='end' font-family='{}' font-weight='bold' font-size='{size}' fill='{}' x='", face(figures), ink(&left.ink)));
        d.calc(&format!("({} - p{i})", mid - spine - 12));
        d.put("'>");
        d.calc(&shown(t, m, &format!("a{i}")));
        d.put(&format!("</text><rect x='{}' y='{}' height='{bar}' fill='{}' width='", mid + spine, y - bar / 2, ink(&right.accent)));
        d.calc(&format!("q{i}"));
        d.put(&format!("'/><text y='{base}' font-family='{}' font-weight='bold' font-size='{size}' fill='{}' x='", face(figures), ink(&right.ink)));
        d.calc(&format!("({} + q{i})", mid + spine + 12));
        d.put("'>");
        d.calc(&shown(t, m, &format!("b{i}")));
        let name = cap(m.name(t).trim_start_matches("% "));
        let lines = wrap(&name, (2 * spine - 16) * 10 / (label * 5));
        let top = y + label * 35 / 100 - (lines.len() as i64 - 1) * label * 60 / 100;
        d.put("</text>");
        for (j, l) in lines.iter().enumerate() {
            d.put(&format!("<text x='{mid}' y='{}' text-anchor='middle' font-family='{}' font-size='{label}' fill='{}'>{}</text>", top + j as i64 * label * 120 / 100, face(body), ink(&right.ink), safe(l)));
        }
    }
    format!("{vars}RETURN\n    {}", d.done())
}

fn wrap(s: &str, room: i64) -> Vec<String> {
    let mut out = vec![String::new()];
    for w in s.split(' ') {
        let last = out.last_mut().expect("never empty");
        if !last.is_empty() && (last.len() + 1 + w.len()) as i64 > room {
            out.push(w.into());
        } else {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(w);
        }
    }
    out
}

/// A small line over the months, ending in a dot.
pub fn spark(t: &Table, time: usize, m: &Metric, (w, h): (i64, i64), k: &Skin) -> String {
    let month = format!("{}{}", tq(&t.name), cq(&crate::pbir::month_column(&t.cols[time].name)));
    let me = cq(&m.name(t));
    let x = format!("3 + INT(DIVIDE(DATEDIFF(first_m, {month}, MONTH), span_m, 0) * {})", w - 8);
    let y = format!("{} - INT(DIVIDE([@v] - low_m, high_m - low_m, 0) * {})", h - 4, h - 8);
    let mut d = Draw::new(w, h);
    d.put(&format!("<polyline fill='none' stroke='{}' stroke-width='2' stroke-linejoin='round' points='", ink(&mix(&k.bg, &k.accent, 0.7))));
    d.calc(&format!("CONCATENATEX(months, {x} & \",\" & {y}, \" \", {month}, ASC)"));
    d.put(&format!("'/><circle r='3' fill='{}' cx='{}' cy='", ink(&k.accent), w - 5));
    d.calc(&format!("MAXX(FILTER(months, {month} = last_m), {y})"));
    d.put("'/>");
    format!("VAR months = FILTER(ADDCOLUMNS(VALUES({month}), \"@v\", {me}), NOT ISBLANK([@v]) && NOT ISBLANK({month}))\nVAR low_m = MINX(months, [@v])\nVAR high_m = MAXX(months, [@v])\nVAR first_m = MINX(months, {month})\nVAR last_m = MAXX(months, {month})\nVAR span_m = DATEDIFF(first_m, last_m, MONTH)\nRETURN IF(COUNTROWS(months) > 1,\n    {})", d.done())
}

/// A bar for one table cell, against the largest row in view.
pub fn cell_bar(t: &Table, by: usize, m: &Metric, (w, h): (i64, i64), k: &Skin) -> String {
    let c = &t.cols[by];
    let me = cq(&m.name(t));
    let name = crate::pbir::axis(c);
    let mut rows = format!("{}{}", tq(&t.name), cq(&name));
    if crate::pbir::sorted_apart(c) {
        rows += &format!(", {}{}", tq(&t.name), cq(&crate::pbir::order_column(&c.name)));
    }
    let mut d = Draw::new(w, h);
    d.put(&format!("<rect y='{}' height='{}' fill='{}' width='", h / 4, h / 2, ink(&k.accent)));
    d.calc(&format!("INT({w} * DIVIDE({me}, MAXX(ALLSELECTED({rows}), {me}), 0))"));
    d.put("'/>");
    format!("IF(HASONEVALUE({}{}) && NOT ISBLANK({me}),\n    {})", tq(&t.name), cq(&name), d.done())
}

/// For any model: a measure as a bar in a table cell, with a mark for a target if there is one. `one` is the
/// column that makes the rows, `all` that column and the one it is sorted by.
pub fn model_bar(value: &str, target: Option<&str>, one: &str, all: &str, k: &Skin) -> String {
    let (w, h) = (130, 16);
    let v = cq(value);
    let mut d = Draw::new(w, h);
    let most = target.map_or(v.clone(), |t| format!("MAX({v}, {})", cq(t)));
    if target.is_some() {
        d.put(&format!("<rect y='4' height='8' width='{w}' fill='{}'/>", ink(&mix(&k.bg, &k.ink, 0.08))));
    }
    d.put(&format!("<rect y='4' height='8' fill='{}' width='", ink(&k.accent)));
    d.calc(&format!("INT({w} * DIVIDE(MAX({v}, 0), widest_n, 0))"));
    d.put("'/>");
    if let Some(t) = target {
        d.put(&format!("<rect y='1' height='14' width='2' fill='{}' x='", ink(&k.ink)));
        d.calc(&format!("INT({} * DIVIDE(MAX({}, 0), widest_n, 0))", w - 2, cq(t)));
        d.put("'/>");
    }
    format!("VAR widest_n = MAXX(ALLSELECTED({all}), {most})\nRETURN\n    IF(HASONEVALUE({one}) && NOT ISBLANK({v}),\n    {})", d.done())
}

/// For any model: a measure as a small line over a column of dates or numbers.
pub fn model_line(value: &str, over: &str, k: &Skin) -> String {
    let (w, h) = (130, 24);
    let x = format!("3 + INT(DIVIDE({over} - first_x, last_x - first_x, 0) * {})", w - 8);
    let y = format!("{} - INT(DIVIDE([@v] - low_n, high_n - low_n, 0) * {})", h - 4, h - 8);
    let mut d = Draw::new(w, h);
    d.put(&format!("<polyline fill='none' stroke='{}' stroke-width='2' stroke-linejoin='round' points='", ink(&mix(&k.bg, &k.accent, 0.7))));
    d.calc(&format!("CONCATENATEX(all_points, {x} & \",\" & {y}, \" \", {over}, ASC)"));
    d.put(&format!("'/><circle r='3' fill='{}' cx='{}' cy='", ink(&k.accent), w - 5));
    d.calc(&format!("MAXX(FILTER(all_points, {over} = last_x), {y})"));
    d.put("'/>");
    format!(
        "VAR all_points = FILTER(ADDCOLUMNS(VALUES({over}), \"@v\", {}), NOT ISBLANK([@v]) && NOT ISBLANK({over}))\nVAR low_n = MINX(all_points, [@v])\nVAR high_n = MAXX(all_points, [@v])\nVAR first_x = MINX(all_points, {over})\nVAR last_x = MAXX(all_points, {over})\nRETURN\n    IF(COUNTROWS(all_points) > 1,\n    {})",
        cq(value),
        d.done()
    )
}
