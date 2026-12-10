//! Reads and edits the data model of a Power BI project (TMDL files). Lines it does not change stay
//! exactly as they were.
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// A measure, column, partition or other part of a table.
#[derive(Clone, Debug, Default)]
pub struct Item {
    pub kind: String,
    pub name: String,
    pub expression: String,
    /// Settings in the order they stand; a bare word has an empty value.
    pub props: Vec<(String, String)>,
    pub description: String,
    /// The lines it takes up, description included.
    pub from: usize,
    pub to: usize,
}

impl Item {
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props.iter().find(|p| p.0 == key).map(|p| p.1.as_str())
    }
    pub fn has(&self, key: &str) -> bool {
        self.props.iter().any(|p| p.0 == key && p.1 != "false")
    }
}

#[derive(Clone, Debug)]
pub struct TableFile {
    pub path: PathBuf,
    pub name: String,
    pub lines: Vec<String>,
    pub items: Vec<Item>,
    /// Settings of the table itself.
    pub props: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Relation {
    pub from: (String, String),
    pub to: (String, String),
    pub active: bool,
    pub both: bool,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub dir: PathBuf,
    pub tables: Vec<TableFile>,
    pub relations: Vec<Relation>,
}

pub fn text_of(p: &Path) -> Result<String> {
    let s = std::fs::read_to_string(p).with_context(|| format!("cannot read {}", p.display()))?;
    Ok(s.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

fn depth(l: &str) -> usize {
    l.chars().take_while(|c| *c == '\t').count()
}

/// A name at the start of some text, with or without quotes, and what follows it.
pub fn name_in(s: &str) -> (String, &str) {
    let s = s.trim_start();
    if let Some(body) = s.strip_prefix('\'') {
        let mut i = 0;
        let b = body.as_bytes();
        while i < b.len() {
            if b[i] == b'\'' {
                if b.get(i + 1) == Some(&b'\'') {
                    i += 1;
                } else {
                    return (body[..i].replace("''", "'"), &body[i + 1..]);
                }
            }
            i += 1;
        }
        return (body.to_string(), "");
    }
    let end = s.find([' ', '=', '.']).unwrap_or(s.len());
    (s[..end].to_string(), &s[end..])
}

pub fn quote(n: &str) -> String {
    if !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !n.starts_with(|c: char| c.is_ascii_digit()) {
        n.to_string()
    } else {
        format!("'{}'", n.replace('\'', "''"))
    }
}

/// `Sales.'Order Date'` as (table, column).
fn pair(s: &str) -> (String, String) {
    let (t, rest) = name_in(s);
    let (c, _) = name_in(rest.trim_start_matches('.'));
    (t, c)
}

fn setting(l: &str) -> (String, String) {
    let l = l.trim();
    if let Some((k, v)) = l.split_once(':').filter(|(k, _)| !k.contains([' ', '=', '\''])) {
        return (k.to_string(), v.trim().to_string());
    }
    match l.split_once('=') {
        Some((k, v)) => (k.trim().to_string(), v.trim().to_string()),
        None => (l.to_string(), String::new()),
    }
}

/// Reads one object that starts at line `i` with `level` tabs. Returns it and the line after it.
fn item(lines: &[String], i: usize, level: usize) -> (Item, usize) {
    let head = lines[i].trim();
    let (kind, rest) = head.split_once(' ').unwrap_or((head, ""));
    let (name, rest) = name_in(rest);
    let mut it = Item { kind: kind.into(), name, from: i, ..Default::default() };
    let mut j = i + 1;
    if let Some(e) = rest.trim_start().strip_prefix('=') {
        let e = e.trim();
        if e == "```" {
            let mut body = vec![];
            while j < lines.len() && lines[j].trim() != "```" {
                body.push(lines[j].as_str());
                j += 1;
            }
            j += 1;
            it.expression = dedent(&body);
        } else if e.is_empty() {
            let mut body = vec![];
            while j < lines.len() && (lines[j].trim().is_empty() || depth(&lines[j]) >= level + 2) {
                body.push(lines[j].as_str());
                j += 1;
            }
            it.expression = dedent(&body);
        } else {
            it.expression = e.to_string();
        }
    }
    while j < lines.len() && (lines[j].trim().is_empty() || depth(&lines[j]) > level) {
        if depth(&lines[j]) == level + 1 && !lines[j].trim().is_empty() {
            it.props.push(setting(&lines[j]));
        }
        j += 1;
    }
    it.to = j;
    while it.to > i + 1 && lines[it.to - 1].trim().is_empty() {
        it.to -= 1;
    }
    let mut k = i;
    let mut says = vec![];
    while k > 0 && lines[k - 1].trim_start().starts_with("///") {
        k -= 1;
        says.insert(0, lines[k].trim_start().trim_start_matches("///").trim().to_string());
    }
    it.from = k;
    it.description = says.join("\n");
    (it, j)
}

fn dedent(body: &[&str]) -> String {
    let body: Vec<&str> = body.iter().copied().skip_while(|l| l.trim().is_empty()).collect();
    let least = body.iter().filter(|l| !l.trim().is_empty()).map(|l| depth(l)).min().unwrap_or(0);
    body.iter().map(|l| if l.len() >= least { l[least.min(depth(l))..].trim_end() } else { "" }).collect::<Vec<_>>().join("\n").trim_end().to_string()
}

impl TableFile {
    pub fn parse(path: PathBuf, text: &str) -> Result<TableFile> {
        let lines: Vec<String> = text.lines().map(String::from).collect();
        let at = lines.iter().position(|l| l.starts_with("table ")).with_context(|| format!("{} does not describe a table", path.display()))?;
        let (name, _) = name_in(&lines[at][6..]);
        let mut t = TableFile { path, name, items: vec![], props: vec![], lines };
        let mut i = at + 1;
        while i < t.lines.len() {
            let l = &t.lines[i];
            if depth(l) != 1 || l.trim().is_empty() || l.trim_start().starts_with("///") {
                i += 1;
                continue;
            }
            let word = l.trim().split([' ', ':']).next().unwrap_or("");
            if ["measure", "column", "partition", "hierarchy", "calculationGroup", "annotation"].contains(&word) {
                let (it, next) = item(&t.lines, i, 1);
                t.items.push(it);
                i = next;
            } else {
                t.props.push(setting(l));
                i += 1;
            }
        }
        Ok(t)
    }

    pub fn of(&self, kind: &str) -> impl Iterator<Item = &Item> + '_ {
        let kind = kind.to_string();
        self.items.iter().filter(move |i| i.kind == kind)
    }

    /// Puts a new part after the columns and measures, where Power BI itself would write it.
    pub fn add(&mut self, text: &str) -> Result<()> {
        let at = self.items.iter().find(|i| i.kind == "partition").map_or(self.lines.len(), |i| i.from);
        let mut new: Vec<String> = text.trim_end().lines().map(String::from).collect();
        new.push(String::new());
        if at > 0 && !self.lines[at - 1].trim().is_empty() {
            new.insert(0, String::new());
        }
        self.lines.splice(at..at, new);
        self.again()
    }

    pub fn hidden(&self) -> bool {
        self.props.iter().any(|p| p.0 == "isHidden")
    }

    pub fn text(&self) -> String {
        self.lines.join("\n") + "\n"
    }

    fn again(&mut self) -> Result<()> {
        *self = TableFile::parse(self.path.clone(), &self.text())?;
        Ok(())
    }

    /// Adds a measure, or replaces the one by that name, keeping what is not given.
    pub fn set_measure(&mut self, m: &MeasureEdit) -> Result<()> {
        let old = self.of("measure").find(|x| x.name.eq_ignore_ascii_case(&m.name)).cloned();
        let was = |k: &str| old.as_ref().and_then(|o| o.prop(k)).map(String::from);
        let expression = match (&m.expression, &old) {
            (Some(e), _) if !e.trim().is_empty() => e.trim().to_string(),
            (_, Some(o)) => o.expression.clone(),
            _ => bail!("the new measure \"{}\" needs an expression", m.name),
        };
        let says = m.description.clone().or_else(|| old.as_ref().map(|o| o.description.clone())).unwrap_or_default();
        let mut new: Vec<String> = says.lines().filter(|l| !l.trim().is_empty()).map(|l| format!("\t/// {}", l.trim())).collect();
        if expression.contains('\n') {
            new.push(format!("\tmeasure {} = ```", quote(&m.name)));
            new.extend(expression.lines().map(|l| format!("\t\t\t{l}").trim_end().to_string()));
            new.push("\t\t\t```".into());
        } else {
            new.push(format!("\tmeasure {} = {expression}", quote(&m.name)));
        }
        if let Some(f) = m.format.clone().or_else(|| was("formatString")).filter(|f| !f.is_empty()) {
            new.push(format!("\t\tformatString: {f}"));
        }
        if m.hidden.unwrap_or(old.as_ref().is_some_and(|o| o.has("isHidden"))) {
            new.push("\t\tisHidden".into());
        }
        if let Some(f) = m.folder.clone().or_else(|| was("displayFolder")).filter(|f| !f.is_empty()) {
            new.push(format!("\t\tdisplayFolder: {f}"));
        }
        // A formula that draws has to be marked as a picture, or readers see its text.
        if expression.contains("data:image/") && was("dataCategory").is_none() {
            new.push("\t\tdataCategory: ImageUrl".into());
        }
        match old {
            Some(o) => {
                // Identity, annotations and anything else this program does not know stay with the measure.
                let mut keep = false;
                for l in &self.lines[o.from..o.to] {
                    if depth(l) == 2 {
                        let k = setting(l).0;
                        keep = !["formatString", "isHidden", "displayFolder"].contains(&k.as_str()) && !l.trim_start().starts_with("///");
                    } else if depth(l) < 2 || !keep {
                        keep = keep && l.trim().is_empty();
                    }
                    if keep && !l.trim().is_empty() && !l.trim().starts_with("```") {
                        new.push(l.clone());
                    }
                }
                self.lines.splice(o.from..o.to, new);
            }
            None => {
                let at = self.of("measure").last().map(|x| x.to).or_else(|| self.items.first().map(|x| x.from)).unwrap_or(self.lines.len());
                let after_measure = self.of("measure").next().is_some();
                if after_measure {
                    new.insert(0, String::new());
                } else {
                    new.push(String::new());
                }
                self.lines.splice(at..at, new);
            }
        }
        self.again()
    }

    pub fn remove(&mut self, kind: &str, name: &str) -> Result<bool> {
        let Some(o) = self.of(kind).find(|x| x.name.eq_ignore_ascii_case(name)).cloned() else { return Ok(false) };
        let mut to = o.to;
        while to < self.lines.len() && self.lines[to].trim().is_empty() {
            to += 1;
        }
        self.lines.drain(o.from..to);
        self.again()?;
        Ok(true)
    }

    /// Sets, replaces or (with None) removes one setting of a column or measure.
    pub fn set_prop(&mut self, kind: &str, name: &str, key: &str, value: Option<&str>) -> Result<()> {
        let o = self.of(kind).find(|x| x.name.eq_ignore_ascii_case(name)).cloned().with_context(|| format!("there is no {kind} \"{name}\" in {}", self.name))?;
        let at = (o.from..o.to).find(|&i| depth(&self.lines[i]) == 2 && setting(&self.lines[i]).0 == key);
        let line = value.map(|v| if v.is_empty() { format!("\t\t{key}") } else { format!("\t\t{key}: {v}") });
        match (at, line) {
            (Some(i), Some(l)) => self.lines[i] = l,
            (Some(i), None) => {
                self.lines.remove(i);
            }
            (None, Some(l)) => {
                let first = (o.from..o.to).find(|&i| depth(&self.lines[i]) == 2).unwrap_or(o.to);
                self.lines.insert(first, l);
            }
            (None, None) => {}
        }
        self.again()
    }

    pub fn describe(&mut self, kind: &str, name: &str, says: &str) -> Result<()> {
        let o = self.of(kind).find(|x| x.name.eq_ignore_ascii_case(name)).cloned().with_context(|| format!("there is no {kind} \"{name}\" in {}", self.name))?;
        let head = (o.from..o.to).find(|&i| !self.lines[i].trim_start().starts_with("///")).unwrap_or(o.from);
        let new: Vec<String> = says.lines().filter(|l| !l.trim().is_empty()).map(|l| format!("\t/// {}", l.trim())).collect();
        self.lines.splice(o.from..head, new);
        self.again()
    }
}

#[derive(Clone, Debug, Default)]
pub struct MeasureEdit {
    pub name: String,
    pub expression: Option<String>,
    pub format: Option<String>,
    pub folder: Option<String>,
    pub description: Option<String>,
    pub hidden: Option<bool>,
}

impl Model {
    pub fn read(dir: &Path) -> Result<Model> {
        let def = dir.join("definition");
        if !def.is_dir() {
            bail!("{} does not hold a model in the TMDL format. In Power BI Desktop, save the project again; current versions write TMDL", dir.display());
        }
        let mut m = Model { dir: dir.to_path_buf(), tables: vec![], relations: vec![] };
        if let Ok(d) = std::fs::read_dir(def.join("tables")) {
            let mut files: Vec<PathBuf> = d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "tmdl")).collect();
            files.sort();
            for f in files {
                m.tables.push(TableFile::parse(f.clone(), &text_of(&f)?)?);
            }
        }
        let rel = def.join("relationships.tmdl");
        if rel.exists() {
            let lines: Vec<String> = text_of(&rel)?.lines().map(String::from).collect();
            let mut i = 0;
            while i < lines.len() {
                if lines[i].starts_with("relationship ") {
                    let (it, next) = item(&lines, i, 0);
                    let end = |k: &str| it.prop(k).map(pair).unwrap_or_default();
                    m.relations.push(Relation { from: end("fromColumn"), to: end("toColumn"), active: it.prop("isActive") != Some("false"), both: it.prop("crossFilteringBehavior") == Some("bothDirections") });
                    i = next;
                } else {
                    i += 1;
                }
            }
        }
        Ok(m)
    }

    pub fn table(&self, name: &str) -> Result<usize> {
        self.tables.iter().position(|t| t.name.eq_ignore_ascii_case(name.trim())).with_context(|| format!("there is no table \"{name}\"; the tables are: {}", self.names().join(", ")))
    }

    pub fn names(&self) -> Vec<String> {
        self.tables.iter().map(|t| t.name.clone()).collect()
    }

    /// (table, measure) for every measure.
    pub fn measures(&self) -> impl Iterator<Item = (&TableFile, &Item)> {
        self.tables.iter().flat_map(|t| t.items.iter().filter(|i| i.kind == "measure").map(move |i| (t, i)))
    }

    pub fn columns(&self) -> impl Iterator<Item = (&TableFile, &Item)> {
        self.tables.iter().flat_map(|t| t.items.iter().filter(|i| i.kind == "column").map(move |i| (t, i)))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const SALES: &str = "table Sales\n\tlineageTag: abc\n\n\t/// All money that came in\n\tmeasure 'Total Sales' = SUM(Sales[Amount])\n\t\tformatString: #,0\n\t\tlineageTag: m1\n\n\t\tannotation Note = keep me\n\n\tmeasure Share = ```\n\t\t\tVAR x = [Total Sales]\n\t\t\tRETURN\n\t\t\t    x / CALCULATE([Total Sales], ALL(Sales))\n\t\t\t```\n\t\tdisplayFolder: Ratios\n\n\tcolumn Amount\n\t\tdataType: double\n\t\tsummarizeBy: sum\n\t\tsourceColumn: Amount\n\n\tcolumn 'Customer''s Region' = RELATED(Customer[Region])\n\t\tdataType: string\n\n\tcolumn CustomerKey\n\t\tdataType: int64\n\t\tsummarizeBy: none\n\t\tsourceColumn: CustomerKey\n\n\tpartition Sales = m\n\t\tmode: import\n\t\tsource =\n\t\t\t\tlet\n\t\t\t\t    Source = 1\n\t\t\t\tin\n\t\t\t\t    Source\n";

    #[test]
    fn a_table_is_read_whole() {
        let t = TableFile::parse("x".into(), SALES).unwrap();
        assert_eq!(t.text(), SALES, "reading changes nothing");
        let m: Vec<_> = t.of("measure").collect();
        assert_eq!((m[0].name.as_str(), m[0].expression.as_str(), m[0].description.as_str()), ("Total Sales", "SUM(Sales[Amount])", "All money that came in"));
        assert_eq!(m[1].expression, "VAR x = [Total Sales]\nRETURN\n    x / CALCULATE([Total Sales], ALL(Sales))");
        assert_eq!(m[1].prop("displayFolder"), Some("Ratios"));
        assert_eq!(t.of("column").map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Amount", "Customer's Region", "CustomerKey"]);
        assert_eq!(t.of("partition").next().unwrap().prop("mode"), Some("import"));
    }

    #[test]
    fn a_measure_is_changed_in_place() {
        let mut t = TableFile::parse("x".into(), SALES).unwrap();
        t.set_measure(&MeasureEdit { name: "Total Sales".into(), expression: Some("SUMX(Sales,\n    Sales[Amount])".into()), format: Some("0.0".into()), ..Default::default() }).unwrap();
        let m = t.of("measure").next().unwrap();
        assert_eq!((m.expression.as_str(), m.prop("formatString"), m.prop("lineageTag")), ("SUMX(Sales,\n    Sales[Amount])", Some("0.0"), Some("m1")));
        assert!(t.text().contains("annotation Note = keep me") && t.text().contains("/// All money that came in"));
        t.set_measure(&MeasureEdit { name: "New One".into(), expression: Some("1".into()), folder: Some("Ratios".into()), ..Default::default() }).unwrap();
        assert_eq!(t.of("measure").count(), 3);
        assert!(t.remove("measure", "new one").unwrap() && t.remove("measure", "Share").unwrap() && !t.remove("measure", "Share").unwrap());
        assert_eq!(t.of("column").count(), 3);
        assert!(t.set_measure(&MeasureEdit { name: "Empty".into(), ..Default::default() }).is_err());
    }

    #[test]
    fn settings_and_descriptions() {
        let mut t = TableFile::parse("x".into(), SALES).unwrap();
        t.set_prop("column", "Amount", "summarizeBy", Some("none")).unwrap();
        t.set_prop("column", "CustomerKey", "isHidden", Some("")).unwrap();
        t.describe("column", "Amount", "Net of tax").unwrap();
        t.describe("measure", "Total Sales", "Changed").unwrap();
        let c: Vec<_> = t.of("column").collect();
        assert_eq!((c[0].prop("summarizeBy"), c[0].description.as_str(), c[2].has("isHidden")), (Some("none"), "Net of tax", true));
        assert_eq!(t.of("measure").next().unwrap().description, "Changed");
        t.set_prop("column", "CustomerKey", "isHidden", None).unwrap();
        assert!(!t.of("column").nth(2).unwrap().has("isHidden"));
    }
}
