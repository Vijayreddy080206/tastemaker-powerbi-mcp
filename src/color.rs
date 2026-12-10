//! Colour, in a space where equal steps look equal (OKLab), with contrast and colour blindness.

#[derive(Clone, Copy, Debug)]
pub struct Lab {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

impl Lab {
    pub fn chroma(self) -> f64 {
        self.a.hypot(self.b)
    }
    /// Degrees, 0 to 360.
    pub fn hue(self) -> f64 {
        self.b.atan2(self.a).to_degrees().rem_euclid(360.0)
    }
}

fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(c: f64) -> f64 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Linear RGB of "#RRGGBB". Anything unreadable is black.
pub fn linear(hex: &str) -> [f64; 3] {
    let h = hex.trim_start_matches('#');
    let at = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0);
    [at(0), at(2), at(4)].map(|v| to_linear(v as f64 / 255.0))
}

pub fn lab_of([r, g, b]: [f64; 3]) -> Lab {
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).max(0.0).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).max(0.0).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).max(0.0).cbrt();
    Lab { l: 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s, a: 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s, b: 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s }
}

pub fn lab(hex: &str) -> Lab {
    lab_of(linear(hex))
}

fn rgb_of(c: Lab) -> [f64; 3] {
    let l = (c.l + 0.3963377774 * c.a + 0.2158037573 * c.b).powi(3);
    let m = (c.l - 0.1055613458 * c.a - 0.0638541728 * c.b).powi(3);
    let s = (c.l - 0.0894841775 * c.a - 1.2914855480 * c.b).powi(3);
    [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s]
}

fn hex_of(rgb: [f64; 3]) -> String {
    let [r, g, b] = rgb.map(|v| (to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8);
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Lightness 0 to 1, chroma, hue in degrees. Chroma gives way when a screen cannot show the colour.
pub fn lch(l: f64, c: f64, h: f64) -> String {
    let (sin, cos) = h.to_radians().sin_cos();
    let mut c = c;
    loop {
        let rgb = rgb_of(Lab { l, a: c * cos, b: c * sin });
        if c <= 0.0 || rgb.iter().all(|v| (-0.0005..=1.0005).contains(v)) {
            return hex_of(rgb);
        }
        c = (c - 0.004).max(0.0);
    }
}

fn luminance(hex: &str) -> f64 {
    let [r, g, b] = linear(hex);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast ratio, 1 to 21.
pub fn contrast(a: &str, b: &str) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub fn mix(a: &str, b: &str, t: f64) -> String {
    let (x, y) = (lab(a), lab(b));
    let m = |p: f64, q: f64| p + (q - p) * t;
    hex_of(rgb_of(Lab { l: m(x.l, y.l), a: m(x.a, y.a), b: m(x.b, y.b) }))
}

/// A step from paper towards a colour that loses its colourfulness on the way: burgundy pales to a
/// warm grey, not to pink.
pub fn pale(bg: &str, color: &str, t: f64) -> String {
    let (m, c) = (lab(&mix(bg, color, t)), lab(color));
    lch(m.l, m.chroma() * (0.2 + 0.45 * t), c.hue())
}

/// The nearest version of a colour that can be read on `on`.
pub fn reach(color: &str, on: &str, ratio: f64) -> String {
    if contrast(color, on) >= ratio {
        return color.to_string();
    }
    let c = lab(color);
    let step = if contrast("#000000", on) > contrast("#FFFFFF", on) { -0.01 } else { 0.01 };
    let mut l = c.l;
    while (0.0..=1.0).contains(&l) {
        let hex = lch(l, c.chroma(), c.hue());
        if contrast(&hex, on) >= ratio {
            return hex;
        }
        l += step;
    }
    if step < 0.0 { "#000000" } else { "#FFFFFF" }.to_string()
}

pub fn distance(a: &str, b: &str) -> f64 {
    let (x, y) = (lab(a), lab(b));
    ((x.l - y.l).powi(2) + (x.a - y.a).powi(2) + (x.b - y.b).powi(2)).sqrt()
}

/// How far apart two colours look to a reader with red-green colour blindness (the worse kind for this pair).
pub fn distance_cvd(a: &str, b: &str) -> f64 {
    const DEUTAN: [[f64; 3]; 3] = [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]];
    const PROTAN: [[f64; 3]; 3] = [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]];
    let see = |m: &[[f64; 3]; 3], hex: &str| {
        let c = linear(hex);
        lab_of([0, 1, 2].map(|i| (0..3).map(|j| m[i][j] * c[j]).sum::<f64>().clamp(0.0, 1.0)))
    };
    [DEUTAN, PROTAN]
        .iter()
        .map(|m| {
            let (x, y) = (see(m, a), see(m, b));
            ((x.l - y.l).powi(2) + (x.a - y.a).powi(2) + (x.b - y.b).powi(2)).sqrt()
        })
        .fold(f64::MAX, f64::min)
}

pub fn hue_gap(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

/// A word for a colour, for people choosing between designs.
pub fn word(hex: &str) -> &'static str {
    let c = lab(hex);
    if c.chroma() < 0.02 {
        return match c.l {
            l if l > 0.975 => "white",
            l if l > 0.88 => "pale grey",
            l if l > 0.45 => "grey",
            l if l > 0.3 => "charcoal",
            _ => "near-black",
        };
    }
    let (dark, pale) = (c.l < 0.45, c.l > 0.87);
    let pick = |p: &'static str, m: &'static str, d: &'static str| {
        if pale {
            p
        } else if dark {
            d
        } else {
            m
        }
    };
    match c.hue() {
        h if h > 342.0 || h < 5.0 => pick("pink", "raspberry", "plum"),
        h if h < 20.0 => pick("blush", "crimson", "claret"),
        h if h < 40.0 => pick("salmon", "vermilion", "oxblood"),
        h if h < 65.0 => pick("peach", "orange", "rust"),
        h if h < 105.0 => pick("cream", "ochre", "bronze"),
        h if h < 130.0 => pick("pale lime", "olive", "moss"),
        h if h < 168.0 => pick("pale green", "green", "bottle green"),
        h if h < 210.0 => pick("pale teal", "teal", "deep teal"),
        h if h < 245.0 => pick("pale blue", "sky blue", "petrol"),
        h if h < 280.0 => pick("pale blue", "cobalt", "navy"),
        h if h < 315.0 => pick("lilac", "violet", "aubergine"),
        _ => pick("pink", "magenta", "plum"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        assert!((contrast("#000000", "#FFFFFF") - 21.0).abs() < 1e-6);
        assert!((lab("#FFFFFF").l - 1.0).abs() < 1e-3);
        let red = lab("#FF0000");
        assert!((red.l - 0.628).abs() < 2e-3 && (red.hue() - 29.2).abs() < 0.5);
        for h in ["#C8401E", "#0F4C5C", "#123456"] {
            let c = lab(h);
            assert!(distance(&lch(c.l, c.chroma(), c.hue()), h) < 0.01, "{h}");
        }
    }

    #[test]
    fn reach_makes_text_readable() {
        for (c, on) in [("#F3C15F", "#FFFFFF"), ("#334455", "#101820"), ("#CC3344", "#F6D6C8")] {
            assert!(contrast(&reach(c, on, 4.5), on) >= 4.5);
        }
    }

    #[test]
    fn red_and_green_are_closer_for_the_colour_blind() {
        assert!(distance_cvd("#B5443A", "#5E8C3A") < distance("#B5443A", "#5E8C3A") * 0.6);
    }
}
