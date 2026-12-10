//! Finds what is worth saying about a table, and what is only noise.
//!
//! Every grouping is tested against every yes/no column and every number. A difference is reported
//! only if it would survive having looked in that many places; the rest is listed as quiet, so
//! nobody writes a headline about it.
use crate::data::{civil, one_to_one, plain, Column, Kind, Role, Table, NONE};
use crate::live::{add_ranges, add_tally, parse_filter, thousands, Filter, Live, Metric, Test};
use crate::stats;
use crate::story::Chart;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub id: String,
    /// recipe (thresholds that work together), step (a rate jumps at a point), gap (it differs), level (an average differs), share (one group dominates), trend, link
    pub kind: &'static str,
    /// 0 to 100: how much a reader should care.
    pub score: f64,
    pub says: String,
    /// The same finding as live text, ready to be reworded.
    pub live: Live,
    pub metric: String,
    pub by: String,
    pub high: String,
    pub low: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart: Option<Chart>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Study {
    pub findings: Vec<Finding>,
    /// Comparisons that look like something and are not.
    pub quiet: Vec<String>,
    /// Problems in the data itself.
    pub notes: Vec<String>,
}

/// A measure's name at the start of a sentence: "% discount applied" is "Discount applied".
fn spoken(t: &Table, m: &Metric) -> String {
    crate::data::cap(m.name(t).trim_start_matches("% "))
}

/// "Female" reads as "women"; other groups keep their name.
pub fn who(c: &Column, level: &str) -> String {
    // A lone "M" may be a shirt size: it means men only where there is an "F" as well.
    let has = |a: &str, b: &str| c.levels.iter().any(|l| l.eq_ignore_ascii_case(a) || l.eq_ignore_ascii_case(b));
    let people = has("female", "f") && has("male", "m");
    match level.to_lowercase().as_str() {
        "female" | "f" if people => "women".into(),
        "male" | "m" if people => "men".into(),
        _ if c.yes.as_deref() == Some(level) => format!("those with {}", plain(&c.name)),
        _ if c.yes.is_some() => format!("those without {}", plain(&c.name)),
        _ if c.levels.iter().all(|l| l.parse::<f64>().is_ok()) => format!("{} {level}", plain(&c.name)),
        _ => level.into(),
    }
}

/// The column that counts how many conditions of a recipe a row meets.
pub const TALLY: &str = "Conditions met";

/// Studies a table. When several thresholds work together, a column counting them is added to it, and
/// numbers with many values get a column of ranges that charts can group by.
pub fn study(t: &mut Table) -> Study {
    let mut s = survey(t);
    recipe(t, &mut s);
    ranges(t, &s);
    s
}

fn ranges(t: &mut Table, s: &Study) {
    let place = |t: &Table, c: usize| s.findings.iter().position(|f| f.by == t.cols[c].name).unwrap_or(usize::MAX);
    let mut all: Vec<usize> = (0..t.cols.len()).filter(|&c| t.cols[c].numeric() && t.cols[c].levels.is_empty()).collect();
    all.sort_by_key(|&c| place(t, c));
    let mut done: Vec<usize> = vec![];
    for c in all {
        // Two numbers that say the same thing need one set of ranges.
        if done.iter().any(|&o| alike(&t.cols[o], &t.cols[c])) {
            continue;
        }
        let limit = s.findings.iter().find(|f| f.kind == "step" && f.by == t.cols[c].name).and_then(|f| f.high.trim_start_matches(['<', '>', '=']).parse().ok());
        if add_ranges(t, c, limit).is_some() {
            done.push(c);
        }
    }
}

fn survey(t: &Table) -> Study {
    // A column that repeats another adds nothing but a second copy of every finding.
    let mut groups: Vec<usize> = vec![];
    for (i, c) in t.cols.iter().enumerate() {
        if c.groups() && c.levels.len() <= 60 && !groups.iter().any(|&j| t.cols[j].levels.len() == c.levels.len() && one_to_one(&t.cols[j], c)) {
            groups.push(i);
        }
    }
    let flags: Vec<usize> = groups.iter().copied().filter(|&i| t.cols[i].role == Role::Flag).collect();
    let numbers: Vec<usize> = (0..t.cols.len()).filter(|&i| t.cols[i].numeric()).collect();
    let tests = ((flags.len() + numbers.len()) * groups.len()).max(1) as f64;

    let mut out: Vec<Finding> = vec![];
    let mut quiet: Vec<(f64, String)> = vec![];

    for &f in &flags {
        for &g in &groups {
            if f != g {
                gap(t, f, g, tests, &mut out, &mut quiet);
            }
        }
    }
    for &f in &flags {
        for &n in numbers.iter().filter(|&&n| t.cols[n].levels.is_empty()) {
            cliff(t, f, n, tests, &mut out);
        }
    }
    for &n in &numbers {
        for &g in &groups {
            if n != g {
                level(t, n, g, tests, &mut out, &mut quiet);
            }
        }
    }
    for &g in &groups {
        share(t, g, &mut out);
    }
    trend(t, &mut out);
    let mut notes = t.notes();
    link(t, &numbers, &mut out, &mut notes);

    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    // A by B and B by A are one finding.
    let mut seen: Vec<(String, String)> = vec![];
    out.retain(|f| {
        let m = f.metric.split(':').nth(1).unwrap_or("").split('=').next().unwrap_or("").to_string();
        let pair = (f.by.clone(), m.clone());
        let twin = (m, f.by.clone());
        let fresh = f.kind == "share" || !seen.contains(&twin);
        seen.push(pair);
        fresh
    });
    for (i, f) in out.iter_mut().enumerate() {
        f.id = format!("f{}", i + 1);
        f.score = (f.score * 10.0).round() / 10.0;
    }
    quiet.sort_by(|a, b| b.0.total_cmp(&a.0));
    Study { findings: out.into_iter().take(24).collect(), quiet: quiet.into_iter().take(8).map(|q| q.1).collect(), notes }
}

/// The groups big enough to compare, as (level, size, value).
fn spread(sizes: &[f64], values: &[f64], rows: usize) -> Option<(usize, usize)> {
    let floor = (rows as f64 / 200.0).max(20.0);
    let ok: Vec<usize> = (0..sizes.len()).filter(|&i| sizes[i] >= floor).collect();
    let hi = ok.iter().copied().max_by(|&a, &b| values[a].total_cmp(&values[b]))?;
    let lo = ok.iter().copied().min_by(|&a, &b| values[a].total_cmp(&values[b]))?;
    (hi != lo).then_some((hi, lo))
}

fn chart_for(c: &Column, metric: &str, highlight: &str) -> Chart {
    let kind = if c.levels.len() <= 3 && metric.starts_with("rate") {
        "dots"
    } else if c.ordered() {
        "columns"
    } else {
        "bars"
    };
    Chart { kind: kind.into(), by: c.name.clone(), value: metric.into(), highlight: Some(highlight.into()), top: (c.levels.len() > 12 && !c.ordered()).then_some(10), ..Default::default() }
}

fn gap(t: &Table, f: usize, g: usize, tests: f64, out: &mut Vec<Finding>, quiet: &mut Vec<(f64, String)>) {
    let (fc, gc) = (&t.cols[f], &t.cols[g]);
    let yes = fc.levels.iter().position(|l| Some(l) == fc.yes.as_ref()).unwrap_or(0);
    let k = gc.levels.len();
    let (mut n, mut hit) = (vec![0.0; k], vec![0.0; k]);
    for (&x, &y) in gc.codes.iter().zip(&fc.codes) {
        if x != NONE && y != NONE {
            n[x as usize] += 1.0;
            hit[x as usize] += f64::from(u8::from(y as usize == yes));
        }
    }
    let total: f64 = n.iter().sum();
    let p = hit.iter().sum::<f64>() / total.max(1.0);
    if p <= 0.0 || p >= 1.0 {
        return;
    }
    let rate: Vec<f64> = (0..k).map(|i| hit[i] / n[i].max(1.0)).collect();
    let chi: f64 = (0..k).map(|i| n[i] * (rate[i] - p).powi(2) / (p * (1.0 - p))).sum();
    let sure = stats::chi2_p(chi, k as f64 - 1.0) * tests < 0.01;
    let Some((hi, lo)) = spread(&n, &rate, t.rows) else { return };
    let m = Metric::Rate(f, yes);
    let (high, low) = (&gc.levels[hi], &gc.levels[lo]);
    let pct = |v: f64| format!("{}%", thousands(v * 100.0, 0));
    if !sure {
        quiet.push((rate[hi] - rate[lo], format!("{} by {}: {} to {}, no more than chance would give", m.name(t), gc.name, pct(rate[lo]), pct(rate[hi]))));
        return;
    }
    let v = (chi / total).sqrt();
    let extreme = if rate[lo] == 0.0 || rate[hi] == 1.0 { 1.25 } else { 1.0 };
    // One flag explaining another is usually bookkeeping (subscribers get the discount), not news.
    let news = if gc.role == Role::Flag { 0.55 } else { 1.0 };
    let key = m.key(t);
    if (gc.kind == Kind::Int || gc.of.is_some()) && k >= 4 {
        // A rate that is flat, jumps once and is flat again is a threshold, and that is the story.
        let split = |c: usize| {
            let (a, b): (f64, f64) = (n[..c].iter().sum(), n[c..].iter().sum());
            let (p1, p2) = (hit[..c].iter().sum::<f64>() / a.max(1.0), hit[c..].iter().sum::<f64>() / b.max(1.0));
            ((a * (p1 - p).powi(2) + b * (p2 - p).powi(2)) / (p * (1.0 - p)), p1, p2)
        };
        let (cut, (part, p1, p2)) = (1..k).map(|c| (c, split(c))).max_by(|a, b| a.1 .0.total_cmp(&b.1 .0)).unwrap_or((1, (0.0, 0.0, 0.0)));
        if part > chi * 0.9 && p1.max(p2) > 1.8 * p1.min(p2) {
            // A range is a stand-in for its number, so the sentence is about that.
            let (name, at) = gc.of.as_ref().map_or((&gc.name, gc.levels[cut].clone()), |(c, from)| (&t.cols[*c].name, from[cut].to_string()));
            let what = plain(name);
            let says = format!("{}: jumps from {} with {what} under {at} to {} from {at} up, and is flat on either side", spoken(t, &m), pct(p1), pct(p2));
            let live = Live::from(format!("{}: {{{key} where {}<{at}}} with {what} under {at}, {{{key} where {}>={at}}} from {at} up", spoken(t, &m), name, name));
            let mut chart = chart_for(gc, &key, &at);
            chart.highlight = Some(if p2 > p1 { format!(">={at}") } else { format!("<{at}") });
            out.push(Finding { id: String::new(), kind: "step", score: (100.0 * (part / total).sqrt().powf(0.7) * 1.25).min(100.0), says, live, metric: key, by: gc.name.clone(), high: format!(">={at}"), low: format!("<{at}"), chart: Some(chart) });
            return;
        }
    }
    let says = if rate[lo] == 0.0 { format!("{}: none of the {} {}, against {} of {}", spoken(t, &m), thousands(n[lo], 0), who(gc, low), pct(rate[hi]), who(gc, high)) } else { format!("{}: {} of {}, against {} of {}", spoken(t, &m), pct(rate[hi]), who(gc, high), pct(rate[lo]), who(gc, low)) };
    let live = Live::from(format!("{}: {{{key} where {}={low}}} of {}, {{{key} where {}={high}}} of {}", spoken(t, &m), gc.name, who(gc, low), gc.name, who(gc, high)));
    let show = if rate[lo] == 0.0 { low } else { high };
    out.push(Finding { id: String::new(), kind: "gap", score: (100.0 * v.powf(0.7) * extreme * news).min(100.0), says, live, metric: key.clone(), by: gc.name.clone(), high: high.clone(), low: low.clone(), chart: Some(chart_for(gc, &key, show)) });
}

/// Whether a measure really differs between the groups of a column, and which of them to point at.
/// None when it cannot be tested.
pub fn difference(t: &Table, m: &Metric, by: usize) -> Option<(bool, Option<String>)> {
    let (mut real, mut noise) = (vec![], vec![]);
    let tests = t.cols.iter().filter(|c| c.groups()).count().max(1) as f64;
    match m {
        Metric::Rate(c, _) if t.cols[*c].role == Role::Flag => gap(t, *c, by, tests, &mut real, &mut noise),
        Metric::Avg(c) => level(t, *c, by, tests, &mut real, &mut noise),
        _ => return None,
    }
    match (real.first(), noise.is_empty()) {
        (Some(f), _) if f.kind == "step" => Some((true, f.chart.as_ref().and_then(|c| c.highlight.clone()))),
        (Some(_), _) => Some((true, Some("max".into()))),
        (_, false) => Some((false, None)),
        _ => None,
    }
}

fn alike(a: &Column, b: &Column) -> bool {
    let pairs: Vec<(f64, f64)> = a.num.iter().zip(&b.num).filter(|(x, y)| !x.is_nan() && !y.is_nan()).map(|(x, y)| (*x, *y)).collect();
    let n = pairs.len().max(1) as f64;
    let (mx, my) = (pairs.iter().map(|p| p.0).sum::<f64>() / n, pairs.iter().map(|p| p.1).sum::<f64>() / n);
    let s = |f: &dyn Fn(&(f64, f64)) -> f64| pairs.iter().map(f).sum::<f64>();
    let r = s(&|p| (p.0 - mx) * (p.1 - my)) / (s(&|p| (p.0 - mx).powi(2)) * s(&|p| (p.1 - my).powi(2))).sqrt().max(1e-12);
    r.abs() > 0.9
}

/// Thresholds that each help a little may together decide the matter.
fn recipe(t: &mut Table, s: &mut Study) {
    let Some(metric) = s.findings.iter().find(|f| f.kind == "step").map(|f| f.metric.clone()) else { return };
    let Ok(m) = Metric::parse(t, &metric) else { return };
    let mut parts: Vec<(String, Filter)> = vec![];
    for f in s.findings.iter().filter(|f| f.kind == "step" && f.metric == metric) {
        let test = format!("{}{}", f.by, f.high);
        let Ok(x) = parse_filter(t, &test) else { continue };
        // Two columns that say the same thing are one condition.
        if parts.len() < 4 && !parts.iter().any(|p| alike(&t.cols[p.1 .0], &t.cols[x.0])) && m.eval(t, std::slice::from_ref(&x)) > m.eval(t, &[]) {
            parts.push((test, x));
        }
    }
    let tests: Vec<Filter> = parts.iter().map(|p| p.1.clone()).collect();
    let alone = tests.iter().map(|x| m.eval(t, std::slice::from_ref(x))).fold(0.0, f64::max);
    let (all, n) = (m.eval(t, &tests), Metric::Count.eval(t, &tests));
    if parts.len() < 2 || n < 30.0 || all < alone * 1.3 || t.cols.iter().any(|c| c.name == TALLY) {
        return;
    }
    add_tally(t, TALLY, &tests);
    let names: Vec<String> = parts.iter().map(|p| p.0.clone()).collect();
    let pct = |v: f64| format!("{}%", thousands(v * 100.0, if v > 0.99 && v < 1.0 { 1 } else { 0 }));
    let key = m.key(t);
    let says = format!("{}: {} of the {} {} that meet all of {}. The best of these alone gives {}, and meeting none gives {}. The column \"{TALLY}\" counts how many each one meets", spoken(t, &m), pct(all), thousands(n, 0), t.many, names.join(", "), pct(alone), pct(m.eval(t, &[(t.cols.len() - 1, Test::Is(0))])));
    let top = t.cols.last().and_then(|c| c.levels.last().cloned()).unwrap_or_default();
    let live = Live::from(format!("{}: {{{key} where {TALLY}={top}|%1}} when all {} conditions are met", spoken(t, &m), parts.len()));
    let chart = Chart { kind: "columns".into(), by: TALLY.into(), value: key.clone(), highlight: Some(top.clone()), ..Default::default() };
    s.findings.insert(0, Finding { id: "f0".into(), kind: "recipe", score: 99.0, says, live, metric: key, by: TALLY.into(), high: top, low: "0".into(), chart: Some(chart) });
}

/// The same jump, looked for along a continuous number at the round values people use as limits.
fn cliff(t: &Table, f: usize, c: usize, tests: f64, out: &mut Vec<Finding>) {
    let (fc, nc) = (&t.cols[f], &t.cols[c]);
    let yes = fc.levels.iter().position(|l| Some(l) == fc.yes.as_ref()).unwrap_or(0);
    let mut rows: Vec<(f64, f64)> = nc.num.iter().zip(&fc.codes).filter(|(v, y)| !v.is_nan() && **y != NONE).map(|(v, y)| (*v, f64::from(u8::from(*y as usize == yes)))).collect();
    let n = rows.len();
    if n < 200 {
        return;
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let p = rows.iter().map(|r| r.1).sum::<f64>() / n as f64;
    if p <= 0.0 || p >= 1.0 {
        return;
    }
    let mut before = vec![0.0; n + 1];
    rows.iter().enumerate().for_each(|(i, r)| before[i + 1] = before[i] + r.1);
    let rate = |a: usize, b: usize| (before[b] - before[a]) / (b - a).max(1) as f64;
    let pull = |a: usize, b: usize| (b - a) as f64 * (rate(a, b) - p).powi(2) / (p * (1.0 - p));
    let (lo, hi) = (rows[n / 20].0, rows[n - 1 - n / 20].0);
    let step = [1000.0, 500.0, 100.0, 50.0, 10.0, 5.0, 1.0, 0.5, 0.1].into_iter().find(|s| (hi - lo) / s >= 5.0).unwrap_or(0.1);
    let cuts = (0..60).map(|i| ((lo / step).ceil() + i as f64) * step).take_while(|v| *v <= hi);
    let best = cuts.map(|v| (v, rows.partition_point(|r| r.0 < v))).filter(|(_, i)| *i >= n / 20 && *i <= n - n / 20).max_by(|a, b| (pull(0, a.1) + pull(a.1, n)).total_cmp(&(pull(0, b.1) + pull(b.1, n))));
    let Some((at, i)) = best else { return };
    let (p1, p2) = (rate(0, i), rate(i, n));
    // Flat on both sides means ten finer slices explain hardly more than the one cut does.
    let slices: f64 = (0..10).map(|k| pull(i * k / 10, i * (k + 1) / 10) + pull(i + (n - i) * k / 10, i + (n - i) * (k + 1) / 10)).sum();
    let part = pull(0, i) + pull(i, n);
    if stats::chi2_p(part, 1.0) * tests * 60.0 > 0.01 || part < slices * 0.88 || p1.max(p2) < 1.8 * p1.min(p2) {
        return;
    }
    let m = Metric::Rate(f, yes);
    let (key, what, at) = (m.key(t), plain(&nc.name), format!("{}", (at * 100.0).round() / 100.0));
    let pct = |v: f64| format!("{}%", thousands(v * 100.0, 0));
    out.push(Finding {
        id: String::new(),
        kind: "step",
        score: (100.0 * (part / n as f64).sqrt().powf(0.7) * 1.2).min(100.0),
        says: format!("{}: jumps from {} with {what} under {at} to {} from {at} up, and is flat on either side", spoken(t, &m), pct(p1), pct(p2)),
        live: Live::from(format!("{}: {{{key} where {}<{at}}} with {what} under {at}, {{{key} where {}>={at}}} from {at} up", spoken(t, &m), nc.name, nc.name)),
        metric: key,
        by: nc.name.clone(),
        high: format!(">={at}"),
        low: format!("<{at}"),
        chart: None,
    });
}

fn level(t: &Table, c: usize, g: usize, tests: f64, out: &mut Vec<Finding>, quiet: &mut Vec<(f64, String)>) {
    let (nc, gc) = (&t.cols[c], &t.cols[g]);
    let k = gc.levels.len();
    let (mut n, mut sum) = (vec![0.0; k], vec![0.0; k]);
    let (mut all, mut sq, mut total) = (0.0, 0.0, 0.0);
    for (&x, &v) in gc.codes.iter().zip(&nc.num) {
        if x != NONE && !v.is_nan() {
            n[x as usize] += 1.0;
            sum[x as usize] += v;
            all += v;
            sq += v * v;
            total += 1.0;
        }
    }
    if total < 30.0 {
        return;
    }
    let mean = all / total;
    let avg: Vec<f64> = (0..k).map(|i| if n[i] > 0.0 { sum[i] / n[i] } else { mean }).collect();
    let between: f64 = (0..k).map(|i| n[i] * (avg[i] - mean).powi(2)).sum();
    let whole = sq - total * mean * mean;
    if whole <= 0.0 {
        return;
    }
    let (d1, d2) = (k as f64 - 1.0, total - k as f64);
    let f = (between / d1) / ((whole - between).max(1e-12) / d2);
    let sure = stats::f_p(f, d1, d2) * tests < 0.01;
    let Some((hi, lo)) = spread(&n, &avg, t.rows) else { return };
    let m = Metric::Avg(c);
    let cash = m.money(t);
    let num = |v: f64| format!("{cash}{}", thousands(v, if v.abs() >= 1000.0 { 0 } else { 2 }));
    let (high, low) = (&gc.levels[hi], &gc.levels[lo]);
    if !sure {
        quiet.push(((avg[hi] - avg[lo]) / mean.abs().max(1e-9), format!("{} by {}: {} to {}, no more than chance would give", m.name(t), gc.name, num(avg[lo]), num(avg[hi]))));
        return;
    }
    let key = m.key(t);
    // More units bring more revenue: true, and not worth a headline.
    let obvious = if gc.role == Role::Amount { 0.3 } else { 1.0 };
    let says = format!("{}: {} for {}, against {} for {}", m.name(t), num(avg[hi]), who(gc, high), num(avg[lo]), who(gc, low));
    let live = Live::from(format!("{} ranges from {{{key} where {}={low}}} ({}) to {{{key} where {}={high}}} ({})", m.name(t), gc.name, who(gc, low), gc.name, who(gc, high)));
    out.push(Finding { id: String::new(), kind: "level", score: (100.0 * (between / whole).sqrt().powf(0.8)).min(95.0) * obvious, says, live, metric: key.clone(), by: gc.name.clone(), high: high.clone(), low: low.clone(), chart: Some(chart_for(gc, &key, high)) });
}

fn share(t: &Table, g: usize, out: &mut Vec<Finding>) {
    let c = &t.cols[g];
    let k = c.levels.len();
    if c.role == Role::Flag || (c.ordered() && c.role != Role::Ordinal) {
        return;
    }
    let total: usize = c.counts.iter().sum();
    let Some(top) = (0..k).max_by_key(|&i| c.counts[i]) else { return };
    let Some(least) = (0..k).min_by_key(|&i| c.counts[i]) else { return };
    let part = c.counts[top] as f64 / total.max(1) as f64;
    let fair = 1.0 / k as f64;
    if part < fair * 1.3 {
        return;
    }
    let (high, key) = (&c.levels[top], "count".to_string());
    let group = who(c, high);
    let what = if group == *high { format!("{} {high}", plain(&c.name)) } else { group };
    let says = format!("{}% of {} are {what} ({} in all)", thousands(part * 100.0, 0), t.many, thousands(c.counts[top] as f64, 0));
    let live = Live::from(if c.role == Role::Dim && what != *high && !what.contains(high.as_str()) { format!("{{rate:{}={high}}} of {} are {what}", c.name, t.many) } else { format!("{high} accounts for {{rate:{}={high}}} of {}", c.name, t.many) });
    let mut chart = chart_for(c, &key, high);
    chart.kind = if c.ordered() { "columns".into() } else { "bars".into() };
    out.push(Finding { id: String::new(), kind: "share", score: (70.0 * (part - fair)).min(40.0), says, live, metric: key, by: c.name.clone(), high: high.clone(), low: c.levels[least].clone(), chart: Some(chart) });
}

fn trend(t: &Table, out: &mut Vec<Finding>) {
    let Some(d) = t.cols.iter().position(|c| c.role == Role::Time) else { return };
    let mut metrics = vec![Metric::Count];
    metrics.extend((0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Amount).map(Metric::Sum));
    for m in metrics.into_iter().take(3) {
        let mut months: BTreeMap<(i64, i64), f64> = BTreeMap::new();
        for r in 0..t.rows {
            let day = t.cols[d].num[r];
            if day.is_nan() {
                continue;
            }
            let (y, mo, _) = civil(day as i64);
            let v = match m {
                Metric::Sum(c) => t.cols[c].num[r],
                _ => 1.0,
            };
            *months.entry((y, mo)).or_default() += if v.is_nan() { 0.0 } else { v };
        }
        if months.len() < 4 {
            continue;
        }
        let y: Vec<f64> = months.values().copied().collect();
        let n = y.len() as f64;
        let (mx, my) = ((n - 1.0) / 2.0, y.iter().sum::<f64>() / n);
        let sxy: f64 = y.iter().enumerate().map(|(i, v)| (i as f64 - mx) * (v - my)).sum();
        let sxx: f64 = (0..y.len()).map(|i| (i as f64 - mx).powi(2)).sum();
        let syy: f64 = y.iter().map(|v| (v - my).powi(2)).sum();
        let r2 = if syy > 0.0 { sxy * sxy / (sxx * syy) } else { 0.0 };
        let change = if my != 0.0 { sxy / sxx * (n - 1.0) / my } else { 0.0 };
        let best = months.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| format!("{}-{:02}", k.0, k.1)).unwrap_or_default();
        let worst = months.iter().min_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| format!("{}-{:02}", k.0, k.1)).unwrap_or_default();
        let how = if r2 > 0.4 && change > 0.0 {
            "up over the period"
        } else if r2 > 0.4 {
            "down over the period"
        } else {
            "no clear direction"
        };
        let name = m.name(t);
        out.push(Finding {
            id: String::new(),
            kind: "trend",
            score: (30.0 + 60.0 * r2 * change.abs().min(1.0)).min(90.0),
            says: format!("{name}: {how}; highest in {best}, lowest in {worst}"),
            live: match [12, 6, 3, 1].into_iter().find(|p| y.len() > 2 * p) {
                Some(p) => Live::from(format!("{name} {{change {} over {} {p} months}} on the previous {}", m.key(t), t.cols[d].name, if p == 1 { "month".into() } else { format!("{p} months") })),
                None => Live::from(format!("{name} by month")),
            },
            metric: m.key(t),
            by: t.cols[d].name.clone(),
            high: best,
            low: worst,
            chart: Some(Chart { kind: "line".into(), by: t.cols[d].name.clone(), value: m.key(t), ..Default::default() }),
        });
    }
}

fn link(t: &Table, numbers: &[usize], out: &mut Vec<Finding>, notes: &mut Vec<String>) {
    for (i, &a) in numbers.iter().enumerate() {
        for &b in numbers.iter().skip(i + 1) {
            let pairs: Vec<(f64, f64)> = t.cols[a].num.iter().zip(&t.cols[b].num).filter(|(x, y)| !x.is_nan() && !y.is_nan()).map(|(x, y)| (*x, *y)).collect();
            let n = pairs.len() as f64;
            if n < 30.0 {
                continue;
            }
            let (mx, my) = (pairs.iter().map(|p| p.0).sum::<f64>() / n, pairs.iter().map(|p| p.1).sum::<f64>() / n);
            let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
            for (x, y) in &pairs {
                sxy += (x - mx) * (y - my);
                sxx += (x - mx).powi(2);
                syy += (y - my).powi(2);
            }
            let r = sxy / (sxx * syy).sqrt().max(1e-12);
            if r.abs() < 0.2 || stats::f_p(r * r / (1.0 - r * r).max(1e-12) * (n - 2.0), 1.0, n - 2.0) > 1e-4 {
                continue;
            }
            let (x, y) = (plain(&t.cols[a].name), plain(&t.cols[b].name));
            if r.abs() > 0.95 {
                notes.push(format!("\"{}\" and \"{}\" are almost the same number (correlation {r:.2}). Show only one.", t.cols[a].name, t.cols[b].name));
                continue;
            }
            let says = format!("Higher {x} goes with {} {y} (correlation {r:.2})", if r > 0.0 { "higher" } else { "lower" });
            let key = Metric::Avg(b).key(t);
            let chart = t.cols[a].groups().then(|| chart_for(&t.cols[a], &key, t.cols[a].levels.last().map(|s| s.as_str()).unwrap_or("")));
            let both = t.cols[a].role == Role::Amount && t.cols[b].role == Role::Amount;
            out.push(Finding { id: String::new(), kind: "link", score: 85.0 * r.abs().powf(1.2) * if both { 0.3 } else { 1.0 }, live: Live::from(format!("{} by {x}", crate::data::cap(&y))), says, metric: key, by: t.cols[a].name.clone(), high: String::new(), low: String::new(), chart });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_gap_and_leaves_the_noise() {
        let mut t = crate::live::tests::shop();
        let s = study(&mut t);
        let f = &s.findings[0];
        assert_eq!((f.kind, f.by.as_str(), f.low.as_str()), ("gap", "Gender", "Female"));
        assert!(f.says.contains("none of the 100 women") && f.says.contains("40% of men"), "{}", f.says);
        assert!(s.quiet.iter().any(|q| q.contains("Season")), "{:?}", s.quiet);
        assert!(f.live.eval(&t).is_ok());
    }

    #[test]
    fn a_cliff_is_reported_as_one() {
        let f = std::env::temp_dir().join(format!("tm_step_{}.csv", std::process::id()));
        let rows: String = (0..3000).map(|i| format!("{},{}\n", i % 10 + 1, if (i / 10) % 100 < if i % 10 >= 7 { 40 } else { 6 } { "Yes" } else { "No" })).collect();
        std::fs::write(&f, format!("Communication,Placed\n{rows}")).unwrap();
        let mut t = Table::load(&f, None).unwrap();
        std::fs::remove_file(f).ok();
        let s = study(&mut t);
        assert_eq!((s.findings[0].kind, s.findings[0].high.as_str()), ("step", ">=8"), "{:?}", s.findings[0].says);
        assert_eq!(s.findings[0].live.eval(&t).unwrap(), "Placed: 6% with communication under 8, 40% from 8 up");

        // The same along a continuous number; and a steady slope is not a cliff.
        let f = std::env::temp_dir().join(format!("tm_cliff_{}.csv", std::process::id()));
        let row = |i: usize| (4.5 + (i * 7919 % 5500) as f64 / 1000.0, (i * 104729 % 1000) as f64 / 1000.0);
        let file = |rate: &dyn Fn(f64) -> f64| format!("CGPA,Placed\n{}", (0..4000).map(|i| format!("{:.3},{}\n", row(i).0, if row(i).1 < rate(row(i).0) { "Yes" } else { "No" })).collect::<String>());
        std::fs::write(&f, file(&|g| if g >= 8.0 { 0.35 } else { 0.05 })).unwrap();
        let s = study(&mut Table::load(&f, None).unwrap());
        assert!(s.findings.iter().any(|x| x.kind == "step" && x.by == "CGPA" && x.high == ">=8"), "{:?}", s.findings.iter().map(|x| &x.says).collect::<Vec<_>>());
        std::fs::write(&f, file(&|g| (g - 4.0) / 8.0)).unwrap();
        let s = study(&mut Table::load(&f, None).unwrap());
        std::fs::remove_file(f).ok();
        assert!(!s.findings.iter().any(|x| x.kind == "step"), "{:?}", s.findings.iter().map(|x| &x.says).collect::<Vec<_>>());
    }

    #[test]
    fn thresholds_that_work_together_are_found() {
        let f = std::env::temp_dir().join(format!("tm_recipe_{}.csv", std::process::id()));
        let mut r = crate::style::Rng::new(3);
        let rows: String = (0..6000)
            .map(|_| {
                let (a, b, n) = ((r.unit() * 10.0) as i32 + 1, (r.unit() * 6.0) as i32, r.unit());
                format!("{a},{b},{}\n", if n < if a >= 8 && b >= 2 { 0.95 } else { 0.04 } { "Yes" } else { "No" })
            })
            .collect();
        std::fs::write(&f, format!("Talk,Projects,Placed\n{rows}")).unwrap();
        let mut t = Table::load(&f, None).unwrap();
        std::fs::remove_file(f).ok();
        let s = study(&mut t);
        assert_eq!(s.findings[0].kind, "recipe", "{:?}", s.findings.iter().map(|x| &x.says).collect::<Vec<_>>());
        assert_eq!(t.cols.last().unwrap().levels, ["0", "1", "2"]);
        assert!(s.findings[0].live.eval(&t).unwrap().contains("% when all 2 conditions are met"), "{}", s.findings[0].says);
        assert!(crate::story::Story::with(&mut t, &s, None).is_ok());
    }

    #[test]
    fn a_shirt_size_is_not_a_man() {
        let mut c = crate::live::tests::shop().cols[1].clone();
        assert_eq!(who(&c, "Female"), "women");
        c.levels = ["S", "M", "L"].map(String::from).to_vec();
        assert_eq!(who(&c, "M"), "M");
        c.levels = ["F", "M"].map(String::from).to_vec();
        assert_eq!(who(&c, "M"), "men");
    }
}
