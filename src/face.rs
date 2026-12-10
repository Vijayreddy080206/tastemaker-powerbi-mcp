//! How much room type takes, measured from the fonts installed on this computer.
//!
//! Guessing leaves gaps under headlines or cuts them off. Where a font file is missing (or the
//! program runs somewhere without Windows fonts) careful estimates are used instead.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// All values are parts of the type size.
#[derive(Debug)]
pub struct Face {
    widths: HashMap<char, f64>,
    usual: f64,
    /// Line top to baseline, and baseline to line bottom.
    pub up: f64,
    pub down: f64,
    /// Height of a zero.
    pub digit: f64,
}

fn file(family: &str, bold: bool) -> Option<(&'static str, f64)> {
    let pick = |a, b| if bold { b } else { a };
    Some(match family {
        "Arial" => (pick("arial.ttf", "arialbd.ttf"), 1.0),
        "Arial Black" => ("ariblk.ttf", 1.0),
        "Segoe UI" => (pick("segoeui.ttf", "segoeuib.ttf"), 1.0),
        "Segoe UI Semibold" => ("seguisb.ttf", 1.0),
        "Calibri" => (pick("calibri.ttf", "calibrib.ttf"), 1.0),
        "Cambria" => (pick("cambria.ttc", "cambriab.ttf"), 1.0),
        "Georgia" => (pick("georgia.ttf", "georgiab.ttf"), 1.0),
        "Times New Roman" => (pick("times.ttf", "timesbd.ttf"), 1.0),
        "Trebuchet MS" => (pick("trebuc.ttf", "trebucbd.ttf"), 1.0),
        "Verdana" => (pick("verdana.ttf", "verdanab.ttf"), 1.0),
        "Tahoma" => (pick("tahoma.ttf", "tahomabd.ttf"), 1.0),
        "Consolas" => (pick("consola.ttf", "consolab.ttf"), 1.0),
        "Courier New" => (pick("cour.ttf", "courbd.ttf"), 1.0),
        // Power BI brings its own DIN; this is the nearest one in Windows, with a little to spare.
        "DIN" => ("bahnschrift.ttf", if bold { 1.08 } else { 1.04 }),
        _ => return None,
    })
}

/// Whether this is a typeface the program can measure.
pub fn known(family: &str) -> bool {
    file(family, false).is_some()
}

fn measured(family: &str, bold: bool) -> Option<Face> {
    let (name, scale) = file(family, bold)?;
    let root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let bytes = std::fs::read(std::path::Path::new(&root).join("Fonts").join(name)).ok()?;
    let f = ttf_parser::Face::parse(&bytes, 0).ok()?;
    let em = f.units_per_em() as f64;
    let mut widths = HashMap::new();
    for c in (32u32..0x250).chain([0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x20AC, 0x20B9]).filter_map(char::from_u32) {
        if let Some(w) = f.glyph_index(c).and_then(|g| f.glyph_hor_advance(g)) {
            widths.insert(c, w as f64 / em * scale);
        }
    }
    let zero = f.glyph_index('0').and_then(|g| f.glyph_bounding_box(g))?;
    let usual = widths.get(&'n').copied().unwrap_or(0.55);
    Some(Face { widths, usual, up: f.ascender() as f64 / em, down: -f.descender() as f64 / em, digit: zero.y_max as f64 / em })
}

fn estimated(family: &str, bold: bool) -> Face {
    let (k, up, digit) = match family {
        "Arial Black" => (1.2, 1.1, 0.72),
        "Verdana" => (1.17, 1.005, 0.73),
        "Georgia" => (1.04, 0.917, 0.5),
        "Calibri" | "Times New Roman" | "DIN" => (0.92, 0.95, 0.67),
        "Consolas" | "Courier New" => (1.08, 0.91, 0.63),
        _ => (1.0, 0.95, 0.72),
    };
    let k = k * if bold && family != "Arial Black" { 1.08 } else { 1.0 };
    let mut widths = HashMap::new();
    for c in (32u8..127).map(char::from) {
        let w = match c {
            ' ' | 'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.28,
            'f' | 't' | 'r' | '(' | ')' | '-' | 'I' => 0.34,
            'm' | 'M' | 'W' | '%' => 0.87,
            'w' => 0.74,
            c if c.is_uppercase() => 0.69,
            _ => 0.556,
        };
        widths.insert(c, w * k);
    }
    Face { widths, usual: 0.556 * k, up, down: 0.28, digit }
}

pub fn face(family: &str, bold: bool) -> Arc<Face> {
    type Known = Mutex<HashMap<(String, bool), Arc<Face>>>;
    static KNOWN: OnceLock<Known> = OnceLock::new();
    let mut known = KNOWN.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    known.entry((family.into(), bold)).or_insert_with(|| Arc::new(measured(family, bold).unwrap_or_else(|| estimated(family, bold)))).clone()
}

impl Face {
    /// Width of a line of type, for a size of 1.
    pub fn run(&self, s: &str) -> f64 {
        s.chars().map(|c| self.widths.get(&c).copied().unwrap_or(self.usual)).sum()
    }

    /// How many lines the words need in a column, both measured in the same unit as `size`.
    pub fn lines(&self, s: &str, size: f64, column: f64) -> usize {
        let space = self.run(" ") * size;
        let (mut n, mut at) = (1, 0.0);
        for word in s.split(' ') {
            let w = self.run(word) * size;
            if at > 0.0 && at + space + w > column - 2.0 {
                n += 1;
                at = w;
            } else {
                at += if at > 0.0 { space } else { 0.0 } + w;
            }
        }
        n
    }

    /// The narrowest column that keeps the same number of lines, so none ends with a lone word.
    pub fn balance(&self, s: &str, size: f64, column: f64) -> f64 {
        let n = self.lines(s, size, column);
        if n < 2 {
            return column;
        }
        let (mut lo, mut hi) = (column / 2.0, column);
        for _ in 0..12 {
            let mid = (lo + hi) / 2.0;
            if self.lines(s, size, mid) > n {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (hi + size * 0.35).min(column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_is_measured_sensibly() {
        for f in ["Arial", "Georgia", "Calibri", "DIN", "Consolas", "Arial Black", "No Such Font"] {
            for bold in [false, true] {
                let x = face(f, bold);
                let w = x.run("Not one of 1,248 women has a subscription");
                assert!((14.0..32.0).contains(&w), "{f} {w}");
                assert!((0.45..0.8).contains(&x.digit) && (0.7..1.2).contains(&x.up), "{f} {x:?}", x = (x.digit, x.up));
                assert_eq!(x.lines("one two three", 10.0, 1e6), 1);
                assert!(x.lines("one two three", 10.0, 30.0) >= 2);
                let s = "subscribers among 1,248 women. Among 2,652 men there are 1,053.";
                for w in [300.0, 420.0, 610.0] {
                    let b = x.balance(s, 22.0, w);
                    assert!(b <= w && x.lines(s, 22.0, b) == x.lines(s, 22.0, w), "{f} {w} {b}");
                }
            }
        }
    }
}
