//! What a report says, kept apart from how it looks. The same story can be drawn in any style.
use crate::data::{cap, plain, Role, Table};
use crate::insight::{who, Study};
use crate::live::{parse_filter, Live, Metric};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

fn count() -> String {
    "count".into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    /// See KINDS.
    pub kind: String,
    /// The column that makes the groups.
    pub by: String,
    /// A second column: the parts of a stack, the columns of a matrix, the panels of multiples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<String>,
    #[serde(default = "count")]
    pub value: String,
    /// The group to colour: its name, "max", or a side such as ">=8". Leave it out when nothing stands out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<usize>,
    /// Several metrics: the columns of a table or duel, or bars side by side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub metrics: Vec<String>,
    /// For a table: a line with the totals.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub totals: bool,
    /// "Column=Value": show only these rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub title: Live,
    #[serde(default)]
    pub note: Live,
    pub chart: Chart,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    pub figure: Live,
    /// What the figure is, in two or three words.
    pub text: Live,
    /// Something to judge it by: a comparison, a part, a range.
    #[serde(default)]
    pub note: Live,
    /// A metric to draw as a small line over time beside the figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trend: Option<String>,
}

/// A further page: one question, its answer, and the charts that show it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sheet {
    /// The name on its tab: what it is about, in a word or two.
    pub name: String,
    pub headline: Live,
    pub briefs: Vec<Brief>,
    /// The most important first.
    pub charts: Vec<Panel>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Story {
    /// The name of the first page on its tab, when there are several.
    pub page: String,
    /// Further pages, one for each question a reader has. None unless they are needed.
    pub pages: Vec<Sheet>,
    /// Ready-made pages to add: analysis, detail, about.
    pub extras: Vec<String>,
    /// False keeps every chart exactly as asked for, even if they are all alike.
    pub varied: Option<bool>,
    /// A short plain label: what this is about.
    pub kicker: Live,
    pub headline: Live,
    /// One or two sentences that back the headline up.
    pub standfirst: Live,
    /// The single number to show very large.
    pub hero: Brief,
    pub lead: Panel,
    pub support: Vec<Panel>,
    pub briefs: Vec<Brief>,
    pub table: Option<Panel>,
    /// Two groups to set against each other, as (column, first, second).
    pub versus: Option<(String, String, String)>,
    pub filters: Vec<String>,
    pub footnote: Live,
    /// What one row is and what many are, as in ["student", "students"].
    pub rows: Option<(String, String)>,
    /// Friendlier names for metrics: {"rate:Subscription Status=Yes": "Subscribers"}.
    pub names: HashMap<String, String>,
}

const KINDS: &[&str] = &["dots", "bars", "columns", "stack", "line", "area", "matrix", "table", "strip", "duel", "multiples", "treemap", "donut", "scatter", "histogram", "deviation", "combo"];

impl Chart {
    fn check(&self, t: &Table) -> Result<()> {
        if !KINDS.contains(&self.kind.as_str()) {
            bail!("\"{}\" is not a chart; use one of: {}", self.kind, KINDS.join(", "));
        }
        let by = t.find(&self.by)?;
        let c = &t.cols[by];
        match self.kind.as_str() {
            "line" if c.role != Role::Time => bail!("a line needs a date column, and {} is not one", c.name),
            "line" => {}
            // Grouped by month.
            "table" | "columns" | "combo" if c.role == Role::Time => {}
            "area" if c.role != Role::Time => bail!("an area needs a date column, and {} is not one", c.name),
            "area" => {}
            "scatter" if self.metrics.len() < 2 => bail!("a scatter needs two metrics: what lies along the bottom, and what goes up the side"),
            "scatter" if c.role != Role::Time => {}
            "combo" if self.metrics.len() != 2 => bail!("a combo needs two metrics: the columns, then the line"),
            "histogram" if t.ranges(by).is_none() && !(c.numeric() && !c.levels.is_empty()) => bail!("a histogram shows how a number with many values is spread, and {} is not one", c.name),
            "histogram" => {}
            _ if !c.groups() => bail!("{} cannot be used to group a chart", c.name),
            "dots" if c.levels.len() > 4 => bail!("dots compares up to 4 groups, and {} has {}; use bars", c.name, c.levels.len()),
            "dots" if !matches!(Metric::parse(t, &self.value)?, Metric::Rate(..)) => bail!("dots shows a rate, as in rate:Column=Value"),
            "donut" if c.levels.len() > 5 => bail!("a donut can be read with up to 5 parts, and {} has {}; use a treemap or bars", c.name, c.levels.len()),
            "duel" if c.levels.len() != 2 => bail!("a duel needs exactly 2 groups, and {} has {}", c.name, c.levels.len()),
            "stack" | "matrix" | "multiples" if self.split.is_none() => bail!("a {} needs \"split\", the second column", self.kind),
            _ => {}
        }
        if let Some(s) = &self.split {
            let s = t.find(s)?;
            if !t.cols[s].groups() {
                bail!("{} cannot be used to split a chart", t.cols[s].name);
            }
        }
        for m in std::iter::once(&self.value).chain(&self.metrics) {
            Metric::parse(t, m)?;
        }
        if let Some(h) = self.highlight.as_deref().filter(|h| !["max", "min"].contains(h)) {
            if h.starts_with(['<', '>']) {
                parse_filter(t, &format!("{}{h}", c.of.as_ref().map_or(&c.name, |o| &t.cols[o.0].name)))?;
            } else if self.kind != "line" {
                t.level(by, h)?;
            }
        }
        if let Some(o) = &self.only {
            only(t, o)?;
        }
        Ok(())
    }
}

/// Drops empty parts, and reads a document that arrived as text.
fn settle(v: &mut Value) {
    if let Some(inner) = v.as_str().filter(|s| s.trim_start().starts_with('{')).and_then(|s| serde_json::from_str(s).ok()) {
        *v = inner;
    }
    match v {
        Value::Object(o) => {
            o.retain(|_, x| !x.is_null());
            o.values_mut().for_each(settle);
        }
        Value::Array(a) => a.iter_mut().for_each(settle),
        _ => {}
    }
}

/// "Gender=Female" as (column, level).
pub fn only(t: &Table, s: &str) -> Result<(usize, usize)> {
    let (c, v) = s.split_once('=').with_context(|| format!("\"{s}\" should read Column=Value"))?;
    let c = t.find(c)?;
    Ok((c, t.level(c, v)?))
}

impl Story {
    /// Finds every mistake in the story before anything is drawn.
    pub fn check(&self, t: &Table) -> Result<()> {
        for (what, l) in [("kicker", &self.kicker), ("headline", &self.headline), ("standfirst", &self.standfirst), ("hero figure", &self.hero.figure), ("hero text", &self.hero.text), ("footnote", &self.footnote)] {
            l.eval(t).with_context(|| format!("in the {what}"))?;
        }
        for (i, b) in self.briefs.iter().enumerate() {
            b.figure.eval(t).and(b.text.eval(t)).and(b.note.eval(t)).with_context(|| format!("in brief {}", i + 1))?;
            if let Some(m) = &b.trend {
                Metric::parse(t, m).with_context(|| format!("in the trend of brief {}", i + 1))?;
            }
        }
        for (n, g) in self.pages.iter().enumerate() {
            if g.name.trim().is_empty() || g.charts.is_empty() || g.charts.len() > 5 {
                bail!("page {} needs a name and one to five charts", n + 2);
            }
            g.headline.eval(t).with_context(|| format!("in the headline of page \"{}\"", g.name))?;
            for p in &g.charts {
                p.title.eval(t).and(p.note.eval(t)).and(p.chart.check(t).map(|_| String::new())).with_context(|| format!("on page \"{}\"", g.name))?;
            }
            for b in &g.briefs {
                b.figure.eval(t).and(b.text.eval(t)).and(b.note.eval(t)).with_context(|| format!("in the figures of page \"{}\"", g.name))?;
            }
        }
        if let Some(x) = self.extras.iter().find(|x| !["analysis", "detail", "about"].contains(&x.as_str())) {
            bail!("\"{x}\" is not a ready-made page; there are analysis, detail and about. Anything else goes into pages");
        }
        for (what, p) in std::iter::once(("lead".to_string(), &self.lead)).chain(self.support.iter().enumerate().map(|(i, p)| (format!("support {}", i + 1), p))).chain(self.table.iter().map(|p| ("table".to_string(), p))) {
            p.title.eval(t).and(p.note.eval(t)).with_context(|| format!("in the {what}"))?;
            p.chart.check(t).with_context(|| format!("in the {what} chart"))?;
        }
        for f in &self.filters {
            t.find(f).context("in the filters")?;
        }
        if let Some((c, a, b)) = &self.versus {
            let c = t.find(c).context("in versus")?;
            t.level(c, a).and(t.level(c, b)).context("in versus")?;
        }
        Ok(())
    }

    /// A complete story from the findings alone. It is correct but plain: a writer should improve it.
    pub fn auto(t: &Table, s: &Study) -> Story {
        let charted: Vec<_> = s.findings.iter().filter(|f| f.chart.is_some()).collect();
        let mut st = Story { kicker: cap(&t.name).into(), ..Default::default() };
        // Money first: it is what people mean by "how much".
        let amounts = || (0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Amount);
        let amount = amounts().find(|&i| !Metric::Sum(i).money(t).is_empty()).or_else(|| amounts().next());
        let flags: Vec<usize> = (0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Flag).collect();
        let rate = |i: usize| Metric::parse(t, &format!("rate:{}", t.cols[i].name)).map(|m| m.key(t)).unwrap_or_else(|_| count());

        if let Some(f) = charted.first() {
            let c = &t.cols[t.find(&f.by).unwrap_or(0)];
            st.headline = f.live.clone();
            st.lead = Panel { title: f.live.clone(), note: Live::default(), chart: f.chart.clone().unwrap_or_default() };
            if f.kind == "step" {
                let name = Metric::parse(t, &f.metric).map(|m| m.name(t)).unwrap_or_default().trim_start_matches("% ").to_string();
                let (a, b) = (f.high.as_str(), f.low.as_str());
                st.hero = Brief { figure: format!("{{{} where {}{a}}}", f.metric, c.name).into(), text: format!("{name} with {} {}. Otherwise it is {{{} where {}{b}}}.", plain(&c.name), a.replace(">=", "of at least ").replace('<', "below "), f.metric, c.name).into(), ..Default::default() };
            }
            if matches!(f.kind, "gap" | "level" | "recipe") {
                let (a, b) = if f.kind == "gap" && f.says.contains("none of") { (&f.low, &f.high) } else { (&f.high, &f.low) };
                let name = Metric::parse(t, &f.metric).map(|m| m.name(t)).unwrap_or_default().trim_start_matches("% ").to_string();
                st.hero = Brief { figure: format!("{{{} where {}={a}}}", f.metric, c.name).into(), text: format!("{name} among {}. For {} it is {{{} where {}={b}}}.", who(c, a), who(c, b), f.metric, c.name).into(), ..Default::default() };
                if c.levels.len() == 2 && f.kind != "recipe" {
                    st.versus = Some((c.name.clone(), f.low.clone(), f.high.clone()));
                }
            }
        }
        if st.hero.figure.is_empty() {
            st.hero = Brief { figure: "{count}".into(), text: format!("{} in the data", t.many).into(), ..Default::default() };
        }
        st.standfirst = s.findings.iter().find(|f| f.live.source() != st.headline.source() && f.kind != "trend").map(|f| f.live.clone()).unwrap_or_default();

        let mut used = vec![(st.lead.chart.by.clone(), st.lead.chart.value.clone())];
        for f in charted.iter().skip(1) {
            if st.support.len() == 3 {
                break;
            }
            let repeats = used.iter().filter(|u| u.0 == f.by).count();
            let trend_again = f.kind == "trend" && repeats > 0;
            let obvious = t.find(&f.by).is_ok_and(|i| t.cols[i].role == Role::Amount);
            if used.contains(&(f.by.clone(), f.metric.clone())) || repeats > 1 || trend_again || obvious {
                continue;
            }
            used.push((f.by.clone(), f.metric.clone()));
            st.support.push(Panel { title: f.live.clone(), note: Live::default(), chart: f.chart.clone().unwrap_or_default() });
        }
        for c in t.cols.iter().filter(|c| c.groups() && c.role != Role::Flag && c.levels.len() > 2 && c.real()) {
            if st.support.len() < 3 && !used.iter().any(|u| u.0 == c.name) {
                used.push((c.name.clone(), count()));
                let value = amount.map(|a| Metric::Sum(a).key(t)).unwrap_or_else(count);
                let kind = if c.ordered() { "columns" } else { "bars" };
                st.support.push(Panel {
                    title: format!("{} by {}", Metric::parse(t, &value).map(|m| m.name(t)).unwrap_or_default(), plain(&c.name)).into(),
                    note: Live::default(),
                    chart: Chart { kind: kind.into(), by: c.name.clone(), value, top: (c.levels.len() > 8 && !c.ordered()).then_some(8), ..Default::default() },
                });
            }
        }

        // How two numbers go together, and how one is spread, are questions no bar chart answers.
        let wide: Vec<usize> = (0..t.cols.len()).filter(|&i| t.cols[i].numeric() && t.ranges(i).is_some()).collect();
        let name = |m: &str| Metric::parse(t, m).map(|m| m.name(t)).unwrap_or_default();
        if wide.len() >= 2 {
            let first = amount.filter(|a| wide.contains(a)).unwrap_or(wide[0]);
            let other = wide.iter().copied().find(|&i| i != first).unwrap_or(wide[1]);
            let (x, y) = (format!("avg:{}", t.cols[first].name), format!("avg:{}", t.cols[other].name));
            let dots = t.cols.iter().filter(|c| c.groups() && (8..=60).contains(&c.levels.len()) && c.real()).max_by_key(|c| c.levels.len()).or(t.cols.iter().find(|c| c.role == Role::Id && c.distinct <= 3000));
            if let Some(c) = dots {
                st.support.truncate(2);
                st.support.push(Panel { title: format!("{} and {}", name(&x), name(&y).to_lowercase()).into(), note: format!("Each dot is one {}", plain(&c.name).trim_end_matches(" id")).into(), chart: Chart { kind: "scatter".into(), by: c.name.clone(), value: y.clone(), metrics: vec![x, y], ..Default::default() } });
            }
        }
        if let Some(a) = amount.filter(|a| wide.contains(a)).or(wide.first().copied()).filter(|_| st.support.len() >= 2 && st.support[1].chart.kind != "line") {
            st.support[1] = Panel { title: format!("How {} is spread", plain(&t.cols[a].name)).into(), note: format!("{}, by {}", cap(&t.many), plain(&t.cols[a].name)).into(), chart: Chart { kind: "histogram".into(), by: t.cols[a].name.clone(), value: count(), ..Default::default() } };
        }

        let time = t.cols.iter().find(|c| c.role == Role::Time);
        // Compare the longest round period that fits into the data twice.
        let period = time.and_then(|c| {
            let first = c.num.iter().copied().filter(|v| !v.is_nan()).fold(f64::MAX, f64::min);
            let months = c.last_month - crate::live::month_of(first as i64) + 1;
            [12, 6, 3, 1].into_iter().find(|n| months >= 2 * n).map(|n| (c.name.clone(), n))
        });
        let mut figure = |m: &Metric, note: String| {
            let key = m.key(t);
            let moved = period.as_ref().filter(|_| !matches!(m, Metric::Min(_) | Metric::Max(_))).map(|(c, n)| format!("{{change {key} over {c} {n} months}} on the previous {}", if *n == 1 { "month".into() } else { format!("{n} months") }));
            st.briefs.push(Brief { figure: format!("{{{key}}}").into(), text: cap(m.name(t).trim_start_matches("% ")).into(), note: moved.unwrap_or(note).into(), trend: period.as_ref().map(|_| key) });
        };
        if let Some(a) = amount {
            figure(&Metric::Sum(a), format!("{{avg:{}}} per {}", t.cols[a].name, t.one));
        }
        figure(&Metric::Count, amount.map(|a| format!("median {{median:{}}}", t.cols[a].name)).unwrap_or_default());
        let mut shown: Vec<usize> = vec![];
        for &f in &flags {
            if shown.len() < 2 && !shown.iter().any(|&o| crate::data::one_to_one(&t.cols[o], &t.cols[f])) {
                shown.push(f);
                if let Ok(m) = Metric::parse(t, &rate(f)) {
                    let c = &t.cols[f];
                    figure(&m, format!("{{count where {}={}}} of {{count}}", c.name, c.yes.clone().unwrap_or_default()));
                }
            }
        }
        for i in (0..t.cols.len()).filter(|&i| t.cols[i].role == Role::Score).take(2) {
            let n = &t.cols[i].name;
            figure(&Metric::Avg(i), format!("from {{min:{n}}} to {{max:{n}}}"));
        }
        st.briefs.truncate(5);

        // Names make a better table than numbers do.
        let rank = |c: &&crate::data::Column| (matches!(c.role, Role::Dim | Role::Geo), c.role == Role::Ordinal, c.levels.len().min(30));
        if let Some(c) = t.cols.iter().filter(|c| c.groups() && (4..=60).contains(&c.levels.len()) && c.real()).max_by_key(rank) {
            let mut metrics = vec![count()];
            if let Some(a) = amount {
                metrics.extend([Metric::Sum(a).key(t), Metric::Avg(a).key(t)]);
            }
            metrics.extend(flags.iter().take(1).map(|&f| rate(f)));
            metrics.extend(t.cols.iter().enumerate().filter(|(_, c)| c.role == Role::Score).take(1).map(|(i, _)| Metric::Avg(i).key(t)));
            let value = metrics.get(1).cloned().unwrap_or_else(count);
            st.table = Some(Panel { title: format!("{} by {}", cap(&plain(&c.name)), Metric::parse(t, &value).map(|m| m.name(t).to_lowercase()).unwrap_or_default()).into(), note: Live::default(), chart: Chart { kind: "table".into(), by: c.name.clone(), value, metrics, ..Default::default() } });
        }
        let lead = st.lead.chart.by.clone();
        st.filters = t.cols.iter().filter(|c| c.groups() && !matches!(c.role, Role::Flag | Role::Amount | Role::Score) && (3..=12).contains(&c.levels.len()) && c.name != lead && c.real()).take(2).map(|c| c.name.clone()).collect();
        let file = t.path.file_name().and_then(|f| f.to_str()).unwrap_or("the file");
        st.footnote = format!("Source: {file}. {}", s.notes.first().map(|n| n.replace('"', "")).unwrap_or_default()).trim().into();
        st
    }

    /// The automatic story with the writer's parts laid over it.
    pub fn with(t: &mut Table, s: &Study, changes: Option<&Value>) -> Result<Story> {
        let mut changes = changes.cloned();
        if let Some(c) = &mut changes {
            settle(c);
            // A list of {metric, name} is what assistants can send; an object is what people write.
            if let Some(a) = c.get("names").and_then(Value::as_array) {
                let m: serde_json::Map<String, Value> = a.iter().filter_map(|x| Some((x["metric"].as_str()?.to_string(), x["name"].clone()))).collect();
                c["names"] = Value::Object(m);
            }
        }
        let changes = changes.as_ref();
        if let Some(n) = changes.and_then(|c| c.get("names")) {
            t.names = serde_json::from_value(n.clone()).context("names should pair metrics with names")?;
        }
        if let Some(r) = changes.and_then(|c| c.get("rows")).filter(|r| !r.is_null()) {
            (t.one, t.many) = serde_json::from_value(r.clone()).context("rows should be two words, as in [\"student\", \"students\"]")?;
        }
        let mut base = serde_json::to_value(Story::auto(t, s))?;
        if let Some(Value::Object(c)) = changes {
            for (k, v) in c {
                base[k.as_str()] = v.clone();
            }
        }
        let mut story: Story = serde_json::from_value(base).context("the story has a part I do not recognise")?;
        story.check(t)?;
        if story.varied != Some(false) {
            let Story { lead, support, pages, .. } = &mut story;
            vary(t, std::iter::once(lead).chain(support.iter_mut()).collect());
            pages.iter_mut().for_each(|g| vary(t, g.charts.iter_mut().collect()));
        }
        Ok(story)
    }
}

/// A page of nothing but bars hides what each chart is about. The first stays; the others take the form that
/// suits their question, as long as their titles still hold.
fn vary(t: &Table, charts: Vec<&mut Panel>) {
    let mut seen: Vec<String> = vec![];
    for p in charts {
        let c = &mut p.chart;
        let (Ok(by), Ok(m)) = (t.find(&c.by), Metric::parse(t, &c.value)) else { continue };
        let col = &t.cols[by];
        let n = col.levels.len();
        if c.kind == "bars" && seen.iter().any(|k| k == "bars") && c.metrics.len() < 2 && c.only.is_none() && !col.ordered() {
            let v: Vec<f64> = (0..n.min(60)).filter(|l| col.counts[*l] >= 5).map(|l| m.eval(t, &[(by, crate::live::Test::Is(l))])).collect();
            let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
            let parts = matches!(m, Metric::Count | Metric::Sum(_)) && lo >= 0.0;
            let new = match n {
                // Parts of a whole.
                3..=4 if parts => "donut",
                5..=30 if parts => "treemap",
                // Bars that are all about as long say nothing: show where each stands between lowest and highest.
                5..=60 if matches!(m, Metric::Avg(_) | Metric::Median(_)) && hi > 0.0 && lo > hi * 0.7 => "strip",
                _ => "bars",
            };
            if new != "bars" && !seen.iter().any(|k| k == new) {
                c.kind = new.into();
                c.top = None;
            }
        }
        seen.push(c.kind.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insight::study;
    use serde_json::json;

    #[test]
    fn the_automatic_story_holds_together() {
        let mut t = crate::live::tests::shop();
        let s = study(&mut t);
        let st = Story::with(&mut t, &s, None).unwrap();
        assert!(st.support.len() >= 2 && st.table.is_some() && st.versus.is_some());
        let kinds: std::collections::HashSet<_> = std::iter::once(&st.lead).chain(&st.support).map(|p| p.chart.kind.clone()).collect();
        assert!(kinds.len() >= 3, "every chart answers another question: {kinds:?}");
        assert!(st.pages.is_empty() && st.extras.is_empty(), "no page nobody asked for");
        assert_eq!(st.hero.figure.eval(&t).unwrap(), "0%");
    }

    #[test]
    fn what_an_assistant_sends_is_understood() {
        let mut t = crate::live::tests::shop();
        let s = study(&mut t);
        let sent = json!({"headline": {"text": "All {count} orders", "when": null, "else": null}, "names": [{"metric": "rate:Subscribed=Yes", "name": "Members"}], "hero": null, "rows": ["sale", "sales"]});
        let st = Story::with(&mut t, &s, Some(&json!(sent.to_string()))).unwrap();
        assert_eq!(st.headline.eval(&t).unwrap(), "All 400 orders");
        assert_eq!(Metric::parse(&t, "rate:Subscribed").unwrap().name(&t), "Members");
        assert_eq!(t.many, "sales");
    }

    #[test]
    fn a_wrong_chart_is_refused_with_a_reason() {
        let mut t = crate::live::tests::shop();
        let s = study(&mut t);
        let bad = json!({"lead": {"title": "x", "chart": {"kind": "dots", "by": "Season", "value": "count"}}});
        let e = format!("{:#}", Story::with(&mut t, &s, Some(&bad)).unwrap_err());
        assert!(e.contains("lead chart") && e.contains("rate"), "{e}");
        let e = format!("{:#}", Story::with(&mut t, &s, Some(&json!({"headlin": "x"}))).unwrap_err());
        assert!(e.contains("headlin"), "{e}");
    }
}
