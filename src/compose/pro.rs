//! Layouts for working reports: neutral, quiet, and several pages long.
//!
//! A report has the pages its readers need: often one. Others are named after the questions they answer. An
//! analysis, a detail table and a page that explains the numbers can be added.
use super::*;
use crate::data::{long_date, plain, Column};
use crate::insight::difference;

pub type Rooms = Vec<(String, String)>;

/// Space between panels, and inside them when they are cards.
pub struct Gaps {
    pub between: f64,
    inside: f64,
}

pub fn gaps(d: &Direction) -> Gaps {
    if d.cards() {
        Gaps { between: 16.0, inside: 18.0 }
    } else {
        Gaps { between: 38.0, inside: 0.0 }
    }
}

/// The surface of a panel: a white card on a grey page, or open space under a hairline.
pub fn surface(p: &mut Painter, id: &str, r: R, rule: bool) -> R {
    let k = &p.d.base;
    if p.d.cards() {
        p.fill(&format!("card-{id}"), r, &k.bg);
        return r.inset(gaps(p.d).inside, 15.0);
    }
    let mut a = r;
    // The line under the tabs does for the panels right below it.
    if rule && (r.y - p.from).abs() > 1.0 {
        let line = a.top(1.0);
        p.fill(&format!("rule-{id}"), line, &k.line);
        a.top(12.0);
    }
    a
}

/// A panel: what it shows, in what terms, and the chart.
fn panel(p: &mut Painter, id: &str, r: R, x: &Panel, size: f64) -> Result<()> {
    let (t, d, k) = (p.t, p.d, &p.d.base);
    let mut a = surface(p, id, r, true);
    let mut x = x.clone();
    let (what, group) = describe(t, &x.chart)?;
    let plain_words = format!("{what} by {group}");
    x.title = x.title.or(&plain_words);
    let (ty, th) = p.fit(&x.title, &Type::new(&d.display, 12.0, &k.ink).heavy(&d.display), a.w, 2, 10.5)?;
    let by = t.find(&x.chart.by)?;
    let col = &t.cols[by];
    let mut under = x.note.or("");
    if ["bars", "deviation"].contains(&x.chart.kind.as_str()) && !col.ordered() {
        // As many bars as fit. A chart people have to scroll is not an overview.
        let n = x.chart.metrics.len().max(1) as f64;
        let room = a.h - th - 30.0 - if n > 1.0 { 26.0 } else { 0.0 };
        let fits = (room / if n > 1.0 { n * 17.0 + 10.0 } else { 25.5 }).floor().max(3.0) as usize;
        let m = Metric::parse(t, &x.chart.value)?;
        let enough = if thin(t, by, &m, &x.chart) { col.counts.iter().filter(|c| **c >= FEW).count() } else { col.levels.len() };
        let asked = x.chart.top.unwrap_or(col.levels.len());
        let show = asked.min(fits).min(enough.max(1));
        if show < col.levels.len() {
            x.chart.top = Some(show);
            if !under.is_empty() && show != asked {
                let was = under.source().to_string();
                let old = format!("top {asked}");
                under = Live::Plain(if was.to_lowercase().contains(&old) { was.replace(&old, &format!("top {show}")).replace(&format!("Top {asked}"), &format!("Top {show}")) } else { format!("{was}, top {show} of {}", col.levels.len()) });
            }
        }
    }
    if under.is_empty() {
        under = note(t, &x)?;
    }
    let (ny, nh) = p.fit(&under, &Type::new(&d.text, 9.5, &k.soft), a.w, 1, 8.5)?;
    let alt = Live::from(
        format!(
            "{} of {plain_words}",
            match x.chart.kind.as_str() {
                "table" => "Table",
                "line" | "area" => "Line chart",
                "scatter" => "Scatter chart",
                "treemap" => "Treemap",
                "donut" => "Donut chart",
                "matrix" => "Heat table",
                _ => "Bar chart",
            }
        )
        .replace('{', "("),
    );
    if ["dots", "strip", "duel"].contains(&x.chart.kind.as_str()) {
        // Drawings are pictures, and pictures have no title of their own.
        p.flow(&format!("{id}-title"), &mut a, &x.title, &ty, 2, 10.5, 1.0)?;
        p.flow(&format!("{id}-note"), &mut a, &under, &ny, 1, 8.5, 8.0)?;
        return p.chart(id, a, &x.chart, k, size, &alt);
    }
    // Title and note belong to the chart: they move with it, and stay in focus mode.
    let line = |words: Value, y: &Type| one(json!({"show": yes(true), "text": words, "fontFamily": typeface(&y.family), "fontSize": num(y.size), "fontColor": pbir::paint(&y.color), "bold": yes(y.bold), "titleWrap": yes(true), "alignment": text("left")}));
    let (title, sub) = (p.phrase(&format!("{id}-title"), &x.title)?, p.phrase(&format!("{id}-note"), &under)?);
    p.frame = Some(json!({"title": line(title, &ty), "subTitle": line(sub, &ny)}));
    p.head = th + nh + 2.0;
    let done = p.chart(id, a, &x.chart, k, size, &alt);
    (p.frame, p.head) = (None, 0.0);
    done
}

/// The height a panel needs to show every row of its table.
fn whole(p: &Painter, x: &Panel, w: f64, size: f64) -> Result<f64> {
    let d = p.d;
    let (w, around) = if d.cards() { (w - 2.0 * gaps(d).inside, 30.0) } else { (w, 13.0) };
    let (_, title) = p.fit(&x.title, &Type::new(&d.display, 12.0, "").heavy(&d.display), w, 2, 10.5)?;
    let (_, under) = p.fit(&note(p.t, x)?, &Type::new(&d.text, 9.5, ""), w, 1, 8.5)?;
    let t = p.plan(&x.chart, w, size)?;
    Ok(around + title + 1.0 + under + 8.0 + t.head + t.foot + t.rows as f64 * t.row + 8.0)
}

/// The line under a title: what the writer gave, or what is shown and by what.
fn note(t: &Table, x: &Panel) -> Result<Live> {
    if !x.note.is_empty() {
        return Ok(x.note.clone());
    }
    let (what, by) = describe(t, &x.chart)?;
    let col = &t.cols[t.find(&x.chart.by)?];
    let top = x.chart.top.filter(|n| !col.ordered() && *n < col.levels.len()).map(|n| format!(", top {n} of {}", col.levels.len())).unwrap_or_default();
    Ok(format!("{what}, by {by}{top}").into())
}

/// What a chart shows, and by what: ("Average order", "season").
fn describe(t: &Table, c: &Chart) -> Result<(String, String)> {
    let name = |m: &str| -> Result<String> { Ok(cap(Metric::parse(t, m)?.name(t).trim_start_matches("% "))) };
    let many = c.metrics.len() > 1 && c.kind != "table";
    let what = if many { c.metrics.iter().map(|m| name(m)).collect::<Result<Vec<_>>>()?.join(" and ") } else { name(&c.value)? };
    let split = c.split.as_ref().map(|s| format!(" and {}", plain(s))).unwrap_or_default();
    Ok((what, group(t, t.find(&c.by)?) + &split))
}

/// What a column groups by, in a reader's words.
fn group(t: &Table, i: usize) -> String {
    let c = &t.cols[i];
    match &c.of {
        _ if c.role == Role::Time => "month".into(),
        Some((of, _)) => plain(&t.cols[*of].name),
        None => plain(&c.name),
    }
}

/// The figures people look for first, in one line, each with something to judge it by.
fn figures(p: &mut Painter, r: R, briefs: &[Brief], upright: bool) -> Result<()> {
    let (d, k) = (p.d, &p.d.base);
    let a = surface(p, "figures", r, false);
    let n = briefs.len().max(1);
    let cells = if upright { a.rows(n, 0.0) } else { a.cols(n, 0.0) };
    for (i, (b, c)) in briefs.iter().zip(cells).enumerate() {
        let mut c = c;
        if i > 0 {
            let line = if upright { R::new(c.x, c.y, c.w, 1.0) } else { R::new(c.x, c.y + 2.0, 1.0, c.h - 4.0) };
            p.fill(&format!("rule-figure-{i}"), line, &k.line);
        }
        if upright {
            // Name and note on the left, the figure on the right, like a line in a statement.
            let y = Type::new(&d.figures, 16.0, &k.ink).heavy(&d.figures);
            let w = (run(&p.words.of(&b.figure)?, &y.family, y.size, y.bold) + 12.0).min(c.w * 0.5);
            let (name, h1) = p.fit(&b.text, &Type::new(&d.text, 10.5, &k.ink), c.w - w, 1, 8.5)?;
            let (note, h2) = p.fit(&b.note, &Type::new(&d.text, 9.0, &k.soft), c.w - w, 2, 8.0)?;
            let h2 = if b.note.is_empty() { 0.0 } else { h2 };
            let mut right = c.right(w);
            right.top(((c.h - tall(1, y.size)) / 2.0).max(1.0));
            p.say(&format!("fact-{}-figure", i + 1), right, &b.figure.or("\u{2013}"), &y.right())?;
            c.top(((c.h - h1 - h2) / 2.0).max(2.0));
            let r = c.top(h1);
            p.say(&format!("fact-{}", i + 1), r, &b.text, &name)?;
            if c.h >= h2 {
                p.say(&format!("fact-{}-note", i + 1), c, &b.note, &note)?;
            }
            continue;
        }
        if i > 0 {
            c.left(20.0);
        }
        c.right(14.0);
        if let Some(m) = b.trend.as_ref().filter(|_| c.w > 190.0) {
            if let Some(time) = p.t.cols.iter().position(|x| x.role == Role::Time) {
                let m = Metric::parse(p.t, m)?;
                p.metric(&m)?;
                let mut s = c.right(78.0);
                s.top(20.0);
                s.h = 34.0;
                let dax = svg::spark(p.t, time, &m, (78, 34), k);
                p.picture(&format!("fact-{}-trend", i + 1), s, dax, &b.text)?;
                c.right(8.0);
            }
        }
        p.flow(&format!("fact-{}", i + 1), &mut c, &b.text, &Type::new(&d.text, 10.0, &k.soft), 1, 8.5, 0.0)?;
        p.flow(&format!("fact-{}-figure", i + 1), &mut c, &b.figure.or("\u{2013}"), &Type::new(&d.figures, 22.0, &k.ink).heavy(&d.figures), 1, 13.0, 0.0)?;
        p.flow(&format!("fact-{}-note", i + 1), &mut c, &b.note, &Type::new(&d.text, 9.5, &k.soft), 2, 8.0, 0.0)?;
    }
    Ok(())
}

/// Title, takeaway, filters and tabs: the same on every page. Returns the space left for content.
fn header(p: &mut Painter, rooms: &Rooms, at: usize, filters: bool) -> Result<R> {
    let d = p.d;
    // One page needs no tabs.
    let none = vec![];
    let rooms = if rooms.len() < 2 { &none } else { rooms };
    let (a, mut bar) = masthead(p, rooms, at, if filters { p.s.filters.len().min(3) } else { 0 })?;
    if filters {
        p.slicers(&mut bar, &d.field, 154.0, 3)?;
    }
    Ok(a)
}

/// The same without the filters. Returns the space for content, and the space for that many filters.
pub fn masthead(p: &mut Painter, rooms: &Rooms, at: usize, filters: usize) -> Result<(R, R)> {
    let (s, d) = (p.s, p.d);
    let surface = &d.field;
    let mut a = R::new(0.0, 0.0, d.width, d.height).inset(36.0, 0.0);
    a.top(22.0);
    let mut head = a.top(58.0);
    let bar = head.right(filters as f64 * 172.0);
    if filters > 0 {
        head.right(24.0);
    }
    p.flow("title", &mut head, &s.kicker, &Type::new(&d.display, 19.0, &surface.ink).heavy(&d.display), 1, 14.0, 1.0)?;
    let says = p.says.take().unwrap_or_else(|| s.headline.clone()).or(&if p.t.many.is_empty() { String::new() } else { format!("{{count}} {}", p.t.many) });
    let (y, _) = p.fit(&says, &Type::new(&d.text, 11.5, &surface.soft), head.w, 1, 9.5)?;
    p.say(&if at == 0 { "standfirst".to_string() } else { format!("standfirst-{}", at + 1) }, head, &says, &y)?;

    a.top(10.0);
    let mut tabs = a.top(if rooms.is_empty() { 0.0 } else { 26.0 });
    tabs_in(p, &mut tabs, rooms, at)?;
    let r = a.top(1.0);
    p.fill("rule-tabs", r, &surface.line);
    a.top(if d.cards() { 16.0 } else { 18.0 });
    a.bottom(14.0);
    p.foot(&mut a, surface)?;
    a.bottom(if d.cards() { 12.0 } else { 14.0 });
    p.from = a.y;
    Ok((a, bar))
}

fn tabs_in(p: &mut Painter, tabs: &mut R, rooms: &Rooms, at: usize) -> Result<()> {
    let (d, k) = (p.d, &p.d.base);
    let surface = &d.field;
    for (i, (id, name)) in rooms.iter().enumerate() {
        let here = i == at;
        let y = Type::new(&d.text, 10.5, if here { &surface.ink } else { &surface.soft });
        let y = if here { y.bold() } else { y };
        let w = run(name, &y.family, y.size, true) + 10.0;
        let mut r = tabs.left(w);
        tabs.left(20.0);
        if here {
            p.fill("tab-here", R::new(r.x, r.y + 24.0, w - 8.0, 2.0), &k.accent);
        }
        r.h = 22.0;
        p.say(&format!("tab-{}", i + 1), r, &name.as_str().into(), &y)?;
        if !here {
            p.link_last(id, name);
        }
    }
    Ok(())
}

/// Showpieces drawn as plain charts: the same comparison, without the performance.
fn plainly(t: &Table, mut x: Panel) -> Panel {
    if x.chart.kind == "dots" {
        x.chart.kind = "bars".into();
        x.chart.highlight = None;
        if x.chart.metrics.is_empty() {
            let mut flags: Vec<usize> = vec![];
            for i in (0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Flag) {
                if flags.len() < 3 && !flags.iter().any(|&o| one_to_one(&t.cols[o], &t.cols[i])) {
                    flags.push(i);
                }
            }
            let keys = flags.iter().filter_map(|&i| Metric::parse(t, &format!("rate:{}", t.cols[i].name)).ok()).map(|m| m.key(t));
            x.chart.metrics = keys.collect();
        }
    }
    x
}

fn overview(p: &mut Painter, rooms: &Rooms) -> Result<()> {
    let (s, d) = (p.s, p.d);
    let rail = d.archetype == "analyst";
    let mut a = if d.archetype == "sidebar" { R::new(0.0, 0.0, d.width, d.height) } else { header(p, rooms, 0, !rail)? };
    let g = gaps(d).between;
    let support: Vec<Panel> = s.support.iter().take(3).map(|x| plainly(p.t, x.clone())).collect();
    let support = &support[..];
    let briefs = &s.briefs[..s.briefs.len().min(5)];
    let mut lead = plainly(p.t, s.lead.clone());
    if lead.title.is_empty() || lead.title.source() == s.headline.source() {
        // The finding stands at the top of the page. Here it would only be said twice.
        let (what, by) = describe(p.t, &lead.chart)?;
        let col = p.t.find(&lead.chart.by)?;
        lead.title = match s.lead.chart.highlight.as_deref() {
            Some(h) if p.t.level(col, h).is_ok() => format!("{what}: {h} stands out"),
            Some(h) if h.starts_with(['<', '>']) => format!("{what}: the change comes at {}", h.trim_start_matches(['<', '>', '='])),
            _ if lead.chart.metrics.len() > 1 => format!("{what} differ by {by}"),
            _ => format!("{what} by {by}"),
        }
        .into();
        if lead.note.is_empty() {
            lead.note = format!("{{count}} {}", p.t.many).into();
        }
    }
    let small = s.table.clone().map(|mut t| {
        // Beside other panels there is room for the name, the figure and its bar.
        t.chart.metrics = vec![t.chart.value.clone()];
        t.chart.totals = false;
        t
    });
    let strip = if d.cards() { 116.0 } else { 88.0 };
    match d.archetype.as_str() {
        // A tall main chart, with figures as tiles and smaller charts fitted around it.
        "mosaic" => {
            let mut left = a.side(a.w * 0.56, d.flip);
            a.side(g, d.flip);
            let r = a.top(if d.cards() { 204.0 } else { 176.0 });
            tiles(p, "fact", r, &briefs[..briefs.len().min(4)], 2, &d.base, true)?;
            a.top(g.min(24.0));
            if support.len() > 2 {
                let low = left.bottom(left.h * 0.33);
                left.bottom(g.min(24.0));
                panel(p, "support-3", low, &support[2], 10.0)?;
            }
            panel(p, "lead", left, &lead, 10.5)?;
            let two = &support[..support.len().min(2)];
            for (i, (x, r)) in two.iter().zip(a.rows(two.len().max(1), g.min(24.0))).enumerate() {
                panel(p, &format!("support-{}", i + 1), r, x, 10.0)?;
            }
            Ok(())
        }
        // Three columns, each headed by a figure and read from top to bottom.
        "columns" => {
            let cols = a.cols(3, g);
            let mut stacks: Vec<Vec<(String, Panel)>> = vec![vec![("lead".into(), lead)], vec![], vec![]];
            for (i, x) in support.iter().enumerate() {
                stacks[[1, 2, 1][i]].push((format!("support-{}", i + 1), x.clone()));
            }
            if support.len() < 3 {
                stacks[2].extend(small.map(|t| ("table".to_string(), t)));
            }
            for (i, (mut c, stack)) in cols.into_iter().zip(stacks).enumerate() {
                if let Some(b) = briefs.get(i) {
                    let r = c.top(if d.cards() { 104.0 } else { 88.0 });
                    tiles(p, &format!("fact-{}", i + 1), r, std::slice::from_ref(b), 1, &d.base, true)?;
                    c.top(g.min(20.0));
                }
                for ((id, x), r) in stack.iter().zip(c.rows(stack.len().max(1), g.min(24.0))) {
                    panel(p, id, r, x, 10.0)?;
                }
            }
            Ok(())
        }
        // The message and the figures on a quiet field of colour, the evidence beside it.
        "sidebar" => {
            let band = a.side(312.0, d.flip);
            let tint = mix("#FFFFFF", &pale("#FFFFFF", &d.base.accent, 0.5), 0.3);
            p.fill("field", band, &tint);
            let tone = Skin { soft: reach(&d.base.soft, &tint, 5.0), line: mix(&tint, &d.base.accent, 0.3), bg: tint, ..d.base.clone() };
            let mut b = band.inset(26.0, 30.0);
            // Measured for a narrower column than it gets, so a word that turns out wider never costs a line.
            let head = s.headline.or(&format!("{{count}} {}", p.t.many));
            let (y, h) = p.fit(&s.kicker, &Type::new(&d.display, 20.0, &tone.ink).heavy(&d.display), b.w - 34.0, 3, 14.0)?;
            let r = b.top(h + 12.0);
            p.say("fact-title", r, &s.kicker, &y)?;
            let (y, h) = p.fit(&head, &Type::new(&d.text, 12.0, &tone.soft), b.w - 34.0, 7, 10.0)?;
            let r = b.top(h + 14.0);
            p.say("standfirst", r, &head, &y)?;
            b.top(14.0);
            b.h = b.h.min(briefs.len() as f64 * 98.0);
            tiles(p, "fact", b, briefs, 1, &tone, false)?;
            let mut a = a.inset(30.0, 0.0);
            a.top(20.0);
            let mut top = a.top(50.0);
            p.slicers(&mut top, &d.field, 154.0, 3)?;
            if rooms.len() > 1 {
                top.top(18.0);
                tabs_in(p, &mut top, rooms, 0)?;
            }
            a.top(14.0);
            a.bottom(14.0);
            p.foot(&mut a, &d.field)?;
            a.bottom(12.0);
            p.from = a.y;
            let low = a.bottom(a.h * 0.45);
            a.bottom(g.min(24.0));
            panel(p, "lead", a, &lead, 10.5)?;
            row(p, low, support, 1, g)
        }
        // Filters and figures in a rail, for people who slice all day.
        "analyst" => {
            let mut side = a.side(226.0, d.flip);
            a.side(g.max(22.0), d.flip);
            for (i, f) in s.filters.iter().take(4).enumerate() {
                let r = side.top(50.0);
                p.slicer(&format!("filter-{}", i + 1), r, f, &d.field)?;
                side.top(6.0);
            }
            side.top(10.0);
            figures(p, side, briefs, true)?;
            let low = a.bottom(a.h * 0.42);
            a.bottom(g.min(26.0));
            panel(p, "lead", a, &lead, 10.5)?;
            row(p, low, support, 1, g)
        }
        // One chart carries the argument, with the points that support it beside it.
        "briefing" => {
            let low = a.bottom(a.h * 0.38);
            a.bottom(g.min(26.0));
            let points = a.side(a.w * 0.3, !d.flip);
            a.side(g, !d.flip);
            panel(p, "lead", a, &lead, 11.0)?;
            figures(p, points, briefs, true)?;
            row(p, low, support, 1, g)
        }
        // The full ranking first, for reviews that go line by line.
        "scorecard" if s.table.is_some() => {
            let r = a.top(strip);
            figures(p, r, briefs, false)?;
            a.top(g.min(24.0));
            let side = a.side(a.w * 0.37, !d.flip);
            a.side(g, !d.flip);
            if let Some(t) = &s.table {
                // A short ranking leaves the lower half to two more charts.
                let more = &support[support.len().min(1)..];
                let halves = a.rows(2, g.min(24.0));
                if whole(p, t, a.w, 9.5)? <= halves[0].h + 4.0 && !more.is_empty() {
                    panel(p, "table", halves[0], t, 9.5)?;
                    row(p, halves[1], &more[..more.len().min(2)], 2, g)?;
                } else {
                    panel(p, "table", a, t, 9.5)?;
                }
            }
            let both: Vec<Panel> = std::iter::once(lead).chain(support.iter().take(1).cloned()).collect();
            for (i, (x, r)) in both.iter().zip(side.rows(both.len(), g.min(24.0))).enumerate() {
                panel(p, if i == 0 { "lead" } else { "support-1" }, r, x, 10.0)?;
            }
            Ok(())
        }
        // Figures, then the main chart with a second beside it, then the breakdowns.
        _ => {
            let r = a.top(strip);
            figures(p, r, briefs, false)?;
            a.top(g.min(24.0));
            let low = a.bottom(a.h * 0.46);
            a.bottom(g.min(24.0));
            match support.first() {
                Some(x) => {
                    let side = a.side(a.w * (0.34 + 0.06 * d.ratio), !d.flip);
                    a.side(g, !d.flip);
                    panel(p, "lead", a, &lead, 10.5)?;
                    panel(p, "support-1", side, x, 10.0)?;
                }
                None => panel(p, "lead", a, &lead, 10.5)?,
            }
            let mut rest: Vec<Panel> = support.iter().skip(1).cloned().collect();
            rest.extend(small);
            row(p, low, &rest[..rest.len().min(3)], 2, g)
        }
    }
}

/// Figures as tiles: name, number, and something to judge it by.
fn tiles(p: &mut Painter, id: &str, r: R, briefs: &[Brief], across: usize, k: &Skin, card: bool) -> Result<()> {
    let d = p.d;
    let a = if card { surface(p, id, r, false) } else { r };
    let down = briefs.len().div_ceil(across).max(1);
    for (i, (b, c)) in briefs.iter().zip(a.rows(down, 10.0).into_iter().flat_map(|r| r.cols(across, 22.0))).enumerate() {
        let mut c = c;
        if i >= across {
            p.fill(&format!("rule-{id}-{i}"), R::new(c.x, c.y - 5.0, c.w, 1.0), &k.line);
        }
        p.flow(&format!("{id}-{}", i + 1), &mut c, &b.text, &Type::new(&d.text, 10.0, &k.soft), 1, 8.5, 0.0)?;
        p.flow(&format!("{id}-{}-figure", i + 1), &mut c, &b.figure.or("\u{2013}"), &Type::new(&d.figures, 20.0, &k.ink).heavy(&d.figures), 1, 12.0, 0.0)?;
        if c.h >= 18.0 {
            let most = if c.h > 34.0 { 2 } else { 1 };
            p.flow(&format!("{id}-{}-note", i + 1), &mut c, &b.note.or(""), &Type::new(&d.text, 9.0, &k.soft), most, 8.0, 0.0)?;
        }
    }
    Ok(())
}

/// A further page: its own question, its own charts, and a shape that follows how many there are.
fn sheet(p: &mut Painter, rooms: &Rooms, at: usize, g: &crate::story::Sheet) -> Result<()> {
    p.says = Some(g.headline.clone()).filter(|h| !h.is_empty());
    let mut a = header(p, rooms, at, true)?;
    let (gap, under) = (gaps(p.d).between, gaps(p.d).between.min(24.0));
    if !g.briefs.is_empty() {
        let briefs = &g.briefs[..g.briefs.len().min(5)];
        let r = a.top(if p.d.cards() { 108.0 } else { 78.0 });
        tiles(p, &format!("page-{}-fact", at + 1), r, briefs, briefs.len(), &p.d.base.clone(), true)?;
        a.top(under);
    }
    let n = g.charts.len();
    // Pages next to each other are not laid out alike.
    let places: Vec<R> = match (n, at % 2) {
        (1, _) => vec![a],
        (2, 1) => a.cols(2, gap),
        (2, _) => a.rows(2, under),
        (3, 1) => {
            let first = a.side(a.w * 0.56, false);
            a.side(gap, false);
            std::iter::once(first).chain(a.rows(2, under)).collect()
        }
        (_, 1) => {
            let first = a.top(a.h * 0.5);
            a.top(under);
            std::iter::once(first).chain(a.cols(n - 1, gap)).collect()
        }
        (3, _) => {
            let first = a.top(a.h * 0.54);
            a.top(under);
            std::iter::once(first).chain(a.cols(2, gap)).collect()
        }
        _ => {
            let low = a.bottom(a.h * 0.48);
            a.bottom(under);
            let mut v = a.cols(2, gap);
            v.extend(low.cols(n - 2, gap));
            v
        }
    };
    for (i, (x, r)) in g.charts.iter().zip(places).enumerate() {
        panel(p, &format!("page-{}-chart-{}", at + 1, i + 1), r, x, if i == 0 { 10.5 } else { 10.0 })?;
    }
    Ok(())
}

/// Panels side by side.
fn row(p: &mut Painter, a: R, panels: &[Panel], from: usize, g: f64) -> Result<()> {
    for (i, (x, r)) in panels.iter().zip(a.cols(panels.len().max(1), g)).enumerate() {
        let id = if x.chart.kind == "table" { "table".to_string() } else { format!("support-{}", from + i) };
        panel(p, &id, r, x, if x.chart.kind == "table" { 9.5 } else { 10.0 })?;
    }
    Ok(())
}

/// A column, whether the measure really differs between its groups, and which of them to point at.
type Driver = (usize, bool, Option<String>);

/// The groupings worth trying on the main measure, the ones that matter first.
fn drivers(t: &Table, m: &Metric, skip: Option<usize>) -> Vec<Driver> {
    let mut seen: Vec<usize> = vec![];
    for (i, c) in t.cols.iter().enumerate() {
        // Ranges speak for the number they were made from.
        let from = c.of.as_ref().map_or(i, |o| o.0);
        // More units bring more revenue, and nobody needs a chart to know it.
        let obvious = t.cols[from].role == Role::Amount && !matches!(m, Metric::Rate(..));
        let ok = c.groups() && (2..=14).contains(&c.levels.len()) && Some(from) != skip && (c.real() || c.of.is_some()) && !obvious;
        if ok && !seen.iter().any(|&j| t.cols[j].levels.len() == c.levels.len() && one_to_one(&t.cols[j], c)) {
            seen.push(i);
        }
    }
    let mut out: Vec<Driver> = seen.into_iter().filter_map(|i| difference(t, m, i).map(|(real, point)| (i, real, point))).collect();
    out.sort_by_key(|x| !x.1);
    out.truncate(6);
    out
}

/// What the main measure depends on, and what it does not.
fn analysis(p: &mut Painter, rooms: &Rooms, at: usize, m: &Metric, groups: &[Driver]) -> Result<()> {
    let (t, d) = (p.t, p.d);
    let mut a = header(p, rooms, at, true)?;
    let g = gaps(d).between;
    let name = cap(m.name(t).trim_start_matches("% "));
    let real: Vec<String> = groups.iter().filter(|x| x.1).map(|x| group(t, x.0)).collect();
    let says = match real.len() {
        0 => format!("{name}: no difference between any of these groups is more than chance would give."),
        n if n == groups.len() => format!("{name}: a real difference in every one of these charts."),
        _ => format!("{name}: linked to {}. The other differences on this page are no more than chance would give.", list(&real)),
    };
    p.flow("analysis-says", &mut a, &says.into(), &Type::new(&d.text, 12.0, &d.field.ink), 2, 10.5, 14.0)?;
    // Every place is taken, with the ones that matter on top.
    let shape: &[usize] = match groups.len() {
        0..=2 => &[2],
        3 => &[1, 2],
        4 => &[2, 2],
        5 => &[2, 3],
        _ => &[3, 3],
    };
    let mut left = groups.iter().enumerate();
    for (r, n) in a.rows(shape.len(), g.min(24.0)).into_iter().zip(shape) {
        for (c, (i, (by, real, point))) in r.cols(*n, g).into_iter().zip(left.by_ref()) {
            let col = &t.cols[*by];
            let says = if *real { "A real difference" } else { "Within normal variation" };
            let top = (col.levels.len() > 8 && !col.ordered()).then_some(8);
            let x = Panel {
                title: format!("By {}", group(t, *by)).into(),
                note: if top.is_some() { format!("{says}. The highest 8 of {} are shown.", col.levels.len()) } else { says.into() }.into(),
                chart: Chart { kind: if col.ordered() { "columns" } else { "bars" }.into(), by: col.name.clone(), value: m.key(t), highlight: point.clone(), top, ..Default::default() },
            };
            panel(p, &format!("driver-{}", i + 1), c, &x, 9.5)?;
            if i + 1 == groups.len() {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn list(x: &[String]) -> String {
    match x {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The table in full. A short one is followed by the same figures by month and by other groups.
fn detail(p: &mut Painter, rooms: &Rooms, at: usize, table: &Panel) -> Result<()> {
    let t = p.t;
    let mut a = header(p, rooms, at, true)?;
    let main = t.find(&table.chart.by)?;
    let with = |by: usize, title: Live, note: Live| Panel { title, note, chart: Chart { by: t.cols[by].name.clone(), totals: true, ..table.chart.clone() } };
    let mut all = vec![with(main, table.title.clone(), table.note.clone())];
    let time = (0..t.cols.len()).find(|&i| t.cols[i].role == Role::Time && i != main);
    all.extend(time.map(|i| with(i, "By month".into(), "Latest month first".into())));
    let mut rest: Vec<usize> = (0..t.cols.len()).filter(|&i| i != main && matches!(t.cols[i].role, Role::Dim | Role::Geo | Role::Ordinal) && t.cols[i].groups() && t.cols[i].levels.len() <= 60 && t.cols[i].real() && !one_to_one(&t.cols[i], &t.cols[main])).collect();
    rest.sort_by_key(|&i| t.cols[i].role == Role::Ordinal);
    all.extend(rest.into_iter().map(|i| with(i, format!("By {}", plain(&t.cols[i].name)).into(), Live::default())));
    let mut n = 0;
    for x in &all {
        let need = whole(p, x, a.w, 10.5)?;
        // Another table is worth starting if it can show a handful of rows.
        if n > 0 && a.h < need.min(240.0) {
            continue;
        }
        n += 1;
        let r = a.top(need);
        panel(p, &if n == 1 { "detail".to_string() } else { format!("detail-{n}") }, r, x, 10.5)?;
        a.top(gaps(p.d).between.min(26.0));
        if n == 3 {
            break;
        }
    }
    Ok(())
}

/// What the numbers mean and where they come from, so nobody has to ask.
fn about(p: &mut Painter, rooms: &Rooms, at: usize) -> Result<()> {
    let (t, d) = (p.t, p.d);
    let a = header(p, rooms, at, false)?;
    let k = &d.base;
    let mut used: Vec<Metric> = vec![];
    for m in p.named.clone() {
        if !used.contains(&m) && m != Metric::Share {
            used.push(m);
        }
    }
    let file = t.path.file_name().and_then(|f| f.to_str()).unwrap_or("the file").to_string();
    let mut data = vec![("Source".to_string(), file), ("Rows".into(), format!("{{count}} {}", t.many))];
    if let Some(c) = t.cols.iter().find(|c| c.role == Role::Time) {
        data.push(("Period".into(), span(c)));
    }
    data.push(("If the file moves".into(), "In Power BI Desktop: Home, Transform data, Edit parameters, Data file.".into()));
    for n in t.notes().into_iter().take(4) {
        data.push(("Note".into(), n.replace('"', "").replace(" Show only one.", "")));
    }
    let help = [
        ("Filters", "Choose a value to limit every page to it. Clear it with the eraser."),
        ("Charts", "Click a bar to filter the rest of the page. Click it again to undo."),
        ("Sentences", "Numbers in sentences are calculated, so they follow the filters."),
        ("Differences", "\"A real difference\" means it would very rarely appear by chance, given how many comparisons were made. It was tested when the report was built."),
    ];
    let columns: [(&str, Vec<(String, String)>); 3] = [("Measures", used.iter().take(9).map(|m| (m.name(t).trim_start_matches("% ").to_string(), m.defined(t))).map(|(n, x)| (cap(&n), x)).collect()), ("Data", data), ("How to read this report", help.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect())];
    // Panels end where the longest of them ends.
    let mut cells = a.cols(3, gaps(d).between);
    if d.cards() {
        let w = cells[0].w - 2.0 * gaps(d).inside;
        let mut most: f64 = 0.0;
        for (_, rows) in &columns {
            let mut h = 30.0 + tall(1, 12.0) + 8.0;
            for (_, says) in rows {
                h += tall(1, 10.0) + p.fit(&says.as_str().into(), &Type::new(&d.text, 10.0, &k.soft), w, 5, 9.0)?.1 + 9.0;
            }
            most = most.max(h);
        }
        cells.iter_mut().for_each(|c| c.h = c.h.min(most + 6.0));
    }
    for (i, ((title, rows), r)) in columns.iter().zip(cells).enumerate() {
        let mut r = surface(p, &format!("about-{}", i + 1), r, true);
        p.flow(&format!("about-{}-title", i + 1), &mut r, &(*title).into(), &Type::new(&d.display, 12.0, &k.ink).heavy(&d.display), 1, 10.0, 8.0)?;
        for (j, (name, says)) in rows.iter().enumerate() {
            let (y, h) = p.fit(&says.as_str().into(), &Type::new(&d.text, 10.0, &k.soft), r.w, 5, 9.0)?;
            if r.h < h + 24.0 {
                break;
            }
            p.flow(&format!("about-{}-{}-name", i + 1, j + 1), &mut r, &name.as_str().into(), &Type::new(&d.text, 10.0, &k.ink).bold(), 1, 9.0, 0.0)?;
            p.flow(&format!("about-{}-{}-text", i + 1, j + 1), &mut r, &says.as_str().into(), &y, 5, 9.0, 9.0)?;
        }
    }
    Ok(())
}

fn span(c: &Column) -> String {
    let days = c.num.iter().copied().filter(|v| !v.is_nan());
    let (a, b) = days.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    format!("{} to {}", long_date(a as i64), long_date(b as i64))
}

/// Draws the whole report and returns its pages.
pub fn paint(p: &mut Painter) -> Result<Rooms> {
    let (t, s) = (p.t, p.s);
    // The analysis follows the lead chart if that is a rate or an average, and the main amount otherwise.
    let lead = Metric::parse(t, &s.lead.chart.value)?;
    let main = match lead {
        Metric::Rate(..) | Metric::Avg(_) => Some(lead.clone()),
        _ => (0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Amount).map(Metric::Avg).find(|m| !m.money(t).is_empty()).or_else(|| (0..t.cols.len()).find(|&i| t.cols[i].numeric()).map(Metric::Avg)),
    };
    let own = match &main {
        Some(Metric::Rate(c, _)) | Some(Metric::Avg(c)) => Some(*c),
        _ => None,
    };
    let groups = main.as_ref().map(|m| drivers(t, m, own)).unwrap_or_default();
    let want = |x: &str| s.extras.iter().any(|e| e == x);
    let mut rooms: Rooms = vec![(PAGE.into(), if s.page.trim().is_empty() { "Summary".into() } else { s.page.trim().into() })];
    let mut add = |name: &str| {
        rooms.push((format!("page{}", rooms.len() + 1), name.into()));
        rooms.len() - 1
    };
    let sheets: Vec<usize> = s.pages.iter().map(|g| add(g.name.trim())).collect();
    let at_analysis = (want("analysis") && groups.len() >= 3).then(|| add("Analysis"));
    let at_detail = (want("detail") && s.table.is_some()).then(|| add("Detail"));
    let at_about = want("about").then(|| add("About"));

    overview(p, &rooms)?;
    for (i, g) in sheets.into_iter().zip(&s.pages) {
        p.turn(&rooms[i].0);
        sheet(p, &rooms, i, g)?;
    }
    if let (Some(i), Some(m)) = (at_analysis, &main) {
        p.turn(&rooms[i].0);
        analysis(p, &rooms, i, m, &groups)?;
    }
    if let (Some(i), Some(x)) = (at_detail, &s.table) {
        p.turn(&rooms[i].0);
        detail(p, &rooms, i, x)?;
    }
    if let Some(i) = at_about {
        p.turn(&rooms[i].0);
        about(p, &rooms, i)?;
    }
    if rooms.len() == 1 && s.page.trim().is_empty() {
        rooms[0].1 = p.words.of(&s.kicker)?;
    }
    Ok(rooms)
}
