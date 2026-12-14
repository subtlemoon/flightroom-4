//! AI grade (3.x src/develop/mood.js): a mood in words ("dreamy", "warm",
//! "moody teal", "cold and faded") becomes ordinary Develop settings for this
//! photo. The words pick and mix looks; the photo decides how far each slider
//! goes: the grade is rendered, measured and corrected a few times until it
//! lands on the mood's brightness, contrast, colourfulness and warmth for this
//! photo. Then the subject gets its own mask and grade so it stands out.

use crate::color::js_round;
use crate::params::{clean_curve, sliders, Settings, LINEAR_CURVE};
use std::collections::HashMap;

// --- the moods -------------------------------------------------------------------

/// One look, in what it does to the photo (see mood.js for each field).
#[derive(Clone, Copy)]
pub struct Look {
    pub id: &'static str,
    words: &'static [&'static str],
    style: bool,
    d_key: f64,
    key: Option<f64>,
    key_w: f64,
    spread: f64,
    chroma: f64,
    warm: f64,
    green: f64,
    fade: f64,
    roll: f64,
    bw: bool,
    set: &'static [(&'static str, f64)],
    mix: &'static [(&'static str, f64)],
    sh: Option<[f64; 2]>,
    mid: Option<[f64; 2]>,
    hi: Option<[f64; 2]>,
    bal: f64,
    sub: &'static [(&'static str, f64)],
    glow: Option<[f64; 5]>,
}

const L: Look = Look {
    id: "",
    words: &[],
    style: false,
    d_key: 0.0,
    key: None,
    key_w: 0.0,
    spread: 1.0,
    chroma: 1.0,
    warm: 0.0,
    green: 0.0,
    fade: 0.0,
    roll: 0.0,
    bw: false,
    set: &[],
    mix: &[],
    sh: None,
    mid: None,
    hi: None,
    bal: 0.0,
    sub: &[],
    glow: None,
};

#[rustfmt::skip]
pub const LOOKS: &[Look] = &[
    Look { id: "warm", words: &["warm", "warmer", "warmth", "hot", "toasty"], warm: 0.02, hi: Some([40., 12.]), sh: Some([30., 5.]), ..L },
    Look { id: "cold", words: &["cold", "cool", "cooler", "chilly", "icy", "frozen", "frosty"], warm: -0.02, sh: Some([215., 12.]), hi: Some([200., 6.]), sub: &[("temp", 10.)], ..L },
    Look { id: "dreamy", words: &["dreamy", "dream", "ethereal", "hazy", "haze", "heavenly", "magical", "whimsical", "fairytale", "glow", "glowy", "angelic"],
        style: true, d_key: 0.035, spread: 0.84, chroma: 0.9, fade: 0.35, roll: 0.35, warm: 0.006,
        set: &[("highlights", -25.), ("shadows", 20.), ("clarity", -25.), ("dehaze", -12.), ("texture", -10.)], hi: Some([45., 12.]), sh: Some([280., 10.]),
        sub: &[("pop", 0.05), ("clarity", 12.), ("texture", 10.)], glow: Some([1., 35., 65., 60., 10.]), ..L },
    Look { id: "moody", words: &["moody", "mood", "brooding", "stormy", "intense", "deep"],
        style: true, d_key: -0.06, key: Some(0.44), key_w: 0.25, spread: 1.1, chroma: 0.78,
        set: &[("highlights", -35.), ("blacks", -10.), ("clarity", 15.), ("dehaze", 8.), ("vignette", -18.)], sh: Some([210., 14.]), hi: Some([35., 8.]),
        mix: &[("sat3", -25.), ("sat5", -15.), ("lum3", -10.)], sub: &[("pop", 0.08), ("clarity", 15.), ("sat", 10.)], ..L },
    Look { id: "dark", words: &["dark", "darker", "shadowy", "lowkey", "dim"], d_key: -0.08, set: &[("vignette", -10.)], sub: &[("pop", 0.07)], ..L },
    Look { id: "bright", words: &["bright", "brighter", "light", "lighter", "sunny", "highkey", "luminous"], d_key: 0.07, set: &[("shadows", 15.)], ..L },
    Look { id: "airy", words: &["airy", "clean", "minimal", "fresh", "crisp", "white"],
        style: true, d_key: 0.08, key: Some(0.72), key_w: 0.3, spread: 0.86, chroma: 0.9, fade: 0.15, warm: 0.004,
        set: &[("highlights", -15.), ("shadows", 30.), ("blacks", 10.), ("clarity", -8.), ("dehaze", -10.)], sub: &[("pop", 0.03)], glow: Some([1., 12., 70., 50., 0.]), ..L },
    Look { id: "cinematic", words: &["cinematic", "cinema", "movie", "film-like", "hollywood", "blockbuster", "tealorange", "orangeteal"],
        style: true, spread: 1.1, chroma: 0.95, fade: 0.12,
        set: &[("highlights", -20.), ("clarity", 8.), ("vignette", -15.)], sh: Some([200., 22.]), hi: Some([38., 16.]), bal: -10.,
        mix: &[("hue3", 30.), ("sat3", -20.), ("sat1", 10.), ("hue5", -10.)], sub: &[("pop", 0.05), ("clarity", 10.), ("temp", 6.)], glow: Some([3., 15., 35., 55., 30.]), ..L },
    Look { id: "vintage", words: &["vintage", "retro", "nostalgic", "nostalgia", "old", "oldschool", "70s", "80s", "90s", "polaroid", "kodak", "portra"],
        style: true, spread: 0.92, chroma: 0.8, fade: 0.4, roll: 0.25, warm: 0.01,
        set: &[("grain", 25.), ("grainSize", 30.), ("vignette", -12.)], sh: Some([190., 10.]), hi: Some([50., 14.]),
        mix: &[("hue3", -20.), ("sat5", -25.)], sub: &[("pop", 0.04)], glow: Some([3., 14., 40., 50., 20.]), ..L },
    Look { id: "film", words: &["film", "analog", "analogue", "35mm", "grainy", "grain"],
        style: true, chroma: 0.9, fade: 0.25, roll: 0.2,
        set: &[("grain", 22.), ("grainSize", 25.)], sh: Some([180., 8.]), hi: Some([45., 8.]), sub: &[("pop", 0.04)], glow: Some([3., 12., 40., 45., 15.]), ..L },
    Look { id: "matte", words: &["matte", "faded", "fade", "washed", "flat"], fade: 0.5, spread: 0.9, chroma: 0.88, ..L },
    Look { id: "vivid", words: &["vivid", "vibrant", "colorful", "colourful", "saturated", "poppy", "bold", "rich", "lively"],
        chroma: 1.25, spread: 1.1, set: &[("vibrance", 20.), ("clarity", 10.), ("dehaze", 6.)], sub: &[("pop", 0.03), ("sat", 8.)], ..L },
    Look { id: "muted", words: &["muted", "desaturated", "subdued", "calm", "quiet", "understated", "dull"], chroma: 0.68, set: &[("vibrance", -10.)], ..L },
    Look { id: "soft", words: &["soft", "gentle", "delicate", "smooth", "tender"], spread: 0.85, set: &[("clarity", -15.), ("highlights", -15.), ("shadows", 15.)], ..L },
    Look { id: "dramatic", words: &["dramatic", "drama", "contrasty", "contrast", "punchy", "epic", "powerful", "striking", "harsh"],
        spread: 1.25, set: &[("highlights", -25.), ("blacks", -15.), ("clarity", 20.), ("dehaze", 10.), ("vignette", -20.)], sub: &[("pop", 0.09), ("clarity", 15.)], ..L },
    Look { id: "golden", words: &["golden", "gold", "goldenhour", "honey", "amber", "glowing"],
        style: true, warm: 0.028, chroma: 1.1, d_key: 0.02, hi: Some([42., 22.]), mid: Some([35., 8.]), sh: Some([20., 8.]), sub: &[("pop", 0.04)], glow: Some([2., 18., 45., 60., 30.]), ..L },
    Look { id: "sunset", words: &["sunset", "sunrise", "dusk", "dawn", "evening"],
        style: true, warm: 0.024, green: 0.006, chroma: 1.08, hi: Some([30., 22.]), sh: Some([280., 10.]), sub: &[("pop", 0.05)], glow: Some([2., 15., 45., 60., 20.]), ..L },
    Look { id: "neon", words: &["neon", "cyberpunk", "synthwave", "vaporwave", "futuristic", "electric", "night", "nightlife"],
        style: true, d_key: -0.03, spread: 1.15, chroma: 1.2, warm: -0.012, green: 0.01,
        set: &[("clarity", 10.), ("dehaze", 8.)], sh: Some([240., 25.]), hi: Some([300., 15.]), mix: &[("hue1", -15.), ("sat4", 15.), ("sat6", 20.)], sub: &[("pop", 0.06)], glow: Some([2., 30., 40., 55., 0.]), ..L },
    Look { id: "noir", words: &["noir", "bw", "b&w", "monochrome", "mono", "grayscale", "greyscale", "blackandwhite", "black-and-white"],
        style: true, bw: true, d_key: -0.03, spread: 1.3, set: &[("clarity", 20.), ("vignette", -20.), ("grain", 15.)], sub: &[("pop", 0.08), ("clarity", 15.)], ..L },
    Look { id: "pastel", words: &["pastel", "candy", "cotton", "sweet", "cute"],
        style: true, d_key: 0.06, spread: 0.85, chroma: 0.75, fade: 0.25, hi: Some([330., 8.]), sh: Some([190., 8.]), set: &[("clarity", -10.)], glow: Some([1., 18., 65., 55., 0.]), ..L },
    Look { id: "autumn", words: &["autumn", "fall", "autumnal", "harvest", "halloween", "pumpkin"],
        style: true, warm: 0.015, chroma: 1.05, hi: Some([35., 12.]), mix: &[("hue3", -40.), ("sat3", -10.), ("sat1", 15.), ("hue2", -10.)], ..L },
    Look { id: "summer", words: &["summer", "summery", "beach", "tropical", "holiday", "vacation"], style: true, warm: 0.01, chroma: 1.12, d_key: 0.03, hi: Some([50., 10.]), mix: &[("sat4", 15.), ("sat5", 10.)], ..L },
    Look { id: "winter", words: &["winter", "wintry", "snow", "snowy", "arctic"], style: true, warm: -0.022, chroma: 0.8, d_key: 0.04, hi: Some([200., 10.]), sh: Some([220., 12.]), sub: &[("temp", 10.)], ..L },
    Look { id: "spring", words: &["spring", "blossom", "floral"], style: true, chroma: 1.08, d_key: 0.04, mix: &[("hue3", 10.), ("sat3", 10.), ("sat7", 10.)], hi: Some([80., 6.]), ..L },
    Look { id: "earthy", words: &["earthy", "earth", "forest", "woods", "woodland", "nature", "organic", "rustic"], style: true, warm: 0.008, chroma: 0.9, sh: Some([100., 8.]), hi: Some([45., 8.]), mix: &[("sat3", -20.), ("lum3", -10.), ("hue3", -15.)], ..L },
    Look { id: "ocean", words: &["ocean", "sea", "aqua", "marine", "underwater", "lagoon"], style: true, chroma: 1.05, sh: Some([190., 14.]), mix: &[("sat4", 15.), ("sat5", 10.), ("hue5", -8.)], ..L },
    Look { id: "natural", words: &["natural", "true", "realistic", "neutral", "accurate", "normal"], style: true, set: &[("clarity", 5.), ("vibrance", 8.)], sub: &[("pop", 0.03)], ..L },
    Look { id: "gritty", words: &["gritty", "grungy", "grunge", "urban", "street", "raw", "rough", "industrial"], style: true, chroma: 0.75, spread: 1.2, warm: -0.005, set: &[("clarity", 35.), ("texture", 20.), ("dehaze", 10.), ("grain", 20.)], sub: &[("clarity", 20.), ("pop", 0.05)], ..L },
    Look { id: "romantic", words: &["romantic", "love", "lovely", "wedding", "blush"], style: true, warm: 0.01, green: 0.006, d_key: 0.03, fade: 0.15, set: &[("clarity", -15.)], hi: Some([20., 12.]), sh: Some([330., 8.]), sub: &[("pop", 0.04)], glow: Some([1., 25., 60., 60., 15.]), ..L },
    Look { id: "eerie", words: &["eerie", "spooky", "creepy", "horror", "scary", "mysterious", "mystery", "haunted", "sinister", "ominous"], style: true, d_key: -0.1, warm: -0.01, green: -0.008, chroma: 0.7, set: &[("vignette", -30.), ("clarity", 10.)], sh: Some([160., 15.]), sub: &[("pop", 0.07)], ..L },
    Look { id: "happy", words: &["happy", "cheerful", "joyful", "joy", "fun", "playful", "uplifting"], style: true, d_key: 0.05, chroma: 1.15, warm: 0.008, sub: &[("pop", 0.04)], ..L },
    Look { id: "sad", words: &["sad", "melancholy", "melancholic", "lonely", "gloomy", "somber", "sombre", "blue-mood", "depressing", "rainy"], style: true, d_key: -0.05, chroma: 0.65, warm: -0.012, spread: 0.9, fade: 0.15, sh: Some([215., 12.]), sub: &[("pop", 0.04)], ..L },
    Look { id: "cozy", words: &["cozy", "cosy", "hygge", "homey", "candlelight", "fireplace", "intimate"], style: true, warm: 0.02, d_key: -0.02, fade: 0.1, set: &[("clarity", -5.), ("vignette", -15.)], hi: Some([35., 14.]), sh: Some([25., 10.]), sub: &[("pop", 0.05)], glow: Some([2., 18., 40., 55., 25.]), ..L },
    Look { id: "vignette", words: &["vignette", "vignetted", "vignetting", "framed"], set: &[("vignette", -25.)], ..L },
    Look { id: "bloom", words: &["bloom", "blooming", "bloomy", "orton"], glow: Some([2., 30., 45., 60., 15.]), ..L },
    Look { id: "halation", words: &["halation", "halo", "halos", "cinestill"], glow: Some([3., 30., 35., 55., 40.]), ..L },
    // Asks rather than moods ("make the logos stand out", "darker background").
    Look { id: "stand-out", words: &["standout", "pop", "pops", "popping", "emphasize", "emphasise", "emphasis", "focus", "readable", "legible", "clearer", "sharper", "sharpen", "sharpness", "detail", "details", "detailed", "definition", "defined"],
        set: &[("clarity", 10.), ("texture", 15.), ("dehaze", 4.)], sub: &[("pop", 0.1), ("clarity", 20.), ("texture", 20.), ("sat", 6.)], ..L },
    Look { id: "bright-subject", words: &[], sub: &[("pop", 0.14), ("clarity", 10.)], ..L },
    Look { id: "dark-subject", words: &[], sub: &[("pop", -0.1)], ..L },
    Look { id: "dark-background", words: &[], d_key: -0.06, set: &[("vignette", -15.)], sub: &[("pop", 0.13)], ..L },
    Look { id: "bright-background", words: &[], d_key: 0.05, set: &[("shadows", 10.)], ..L },
    Look { id: "sporty", words: &["sporty", "sport", "sports", "action", "racing", "speed", "energetic", "aggressive"], style: true, spread: 1.15, chroma: 1.1, set: &[("clarity", 15.), ("dehaze", 8.), ("vignette", -12.)], sub: &[("pop", 0.07), ("clarity", 15.), ("texture", 10.)], ..L },
];

fn look(id: &str) -> &'static Look {
    LOOKS.iter().find(|l| l.id == id).expect("a known look")
}

/// Colour words tint the wheels: cool colours the shadows, warm ones the highlights.
#[rustfmt::skip]
const COLOR_WORDS: &[(&str, f64)] = &[
    ("red", 0.), ("crimson", 355.), ("orange", 30.), ("gold", 45.), ("amber", 40.), ("yellow", 58.), ("lime", 85.), ("green", 120.), ("emerald", 140.), ("mint", 155.), ("teal", 195.),
    ("turquoise", 180.), ("cyan", 185.), ("blue", 220.), ("navy", 230.), ("indigo", 250.), ("purple", 275.), ("violet", 270.), ("lavender", 265.), ("lilac", 280.),
    ("pink", 330.), ("rose", 340.), ("magenta", 305.), ("peach", 25.), ("coral", 15.), ("sepia", 35.), ("bronze", 32.), ("copper", 25.),
];

const MORE: &[&str] = &["very", "super", "really", "extremely", "ultra", "heavily", "strongly", "so", "mega", "hyper", "extra", "more"];
const LESS: &[&str] = &["slightly", "bit", "little", "subtle", "subtly", "touch", "hint", "somewhat", "mildly", "lightly", "less", "faint", "barely"];
#[rustfmt::skip]
const SKIP: &[&str] = &["a", "an", "the", "and", "with", "of", "in", "look", "looking", "feel", "feeling", "vibe", "vibes", "style", "tone", "tones", "toned", "colors", "colours", "color", "colour", "grade", "grading", "please", "make", "it", "like", "but", "kind", "sort", "ish", "mood", "atmosphere", "aesthetic", "some", "add", "give", "me", "photo", "picture", "image", "shot", "to", "for", "more"];

/// The quick picks shown as buttons.
pub const MOOD_CHIPS: [&str; 10] = ["Warm", "Cold", "Dreamy", "Moody", "Cinematic", "Vintage", "Airy", "Vivid", "Golden", "Noir"];

/// Edit distance, for typos ("dreamey", "cinamatic").
fn near(a: &str, b: &str) -> usize {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len().abs_diff(b.len()) > 2 {
        return 3;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            cur.push((prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])));
        }
        prev = cur;
    }
    prev[b.len()]
}

fn all_words() -> impl Iterator<Item = (&'static str, &'static str)> {
    LOOKS.iter().flat_map(|l| l.words.iter().map(move |w| (*w, l.id)))
}

fn look_for(word: &str) -> Option<&'static str> {
    if let Some((_, id)) = all_words().find(|(w, _)| *w == word) {
        return Some(id);
    }
    // "dreaminess", "warmly", "moodier": a look's word at the start.
    for (w, id) in all_words() {
        if w.len() >= 4 && word.len() > w.len() && word.starts_with(&w[..4.max(w.len() - 1)]) {
            return Some(id);
        }
    }
    let tol = if word.len() >= 8 { 2 } else if word.len() >= 5 { 1 } else { 0 };
    if tol == 0 {
        return None;
    }
    let (mut best, mut bd) = (None, tol + 1);
    for (w, id) in all_words() {
        let d = near(word, w);
        if d < bd {
            bd = d;
            best = Some(id);
        }
    }
    best
}

/// What a mood in words asks for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mood {
    /// Look ids with their weight (1, 1.5 "very", 0.5 "a bit"), in the order typed.
    pub looks: Vec<(&'static str, f64)>,
    /// Colour words: hue and weight.
    pub colors: Vec<(f64, f64)>,
    pub name: String,
    pub unknown: Vec<String>,
}

impl Mood {
    /// It asks for something done to the subject, so the subject is needed even
    /// with Subject turned off.
    pub fn wants_subject(&self) -> bool {
        self.looks.iter().any(|l| matches!(l.0, "stand-out" | "bright-subject" | "dark-subject" | "dark-background"))
    }
}

/// Joins words that belong together ("golden hour"), as mood.js's replaces do.
fn join_pairs(t: &str) -> String {
    // (first word, the words that may sit between, second word, what they become)
    const PAIRS: &[(&str, &[&str], &str, &str)] = &[
        ("black", &["and", "&", "n"], "white", "blackandwhite"),
        ("golden", &[], "hour", "goldenhour"),
        ("teal", &["and", "&", "/", "-"], "orange", "tealorange"),
        ("orange", &["and", "&", "/", "-"], "teal", "orangeteal"),
        ("high", &["-"], "key", "highkey"),
        ("low", &["-"], "key", "lowkey"),
    ];
    let b = t.as_bytes();
    let mut out = String::with_capacity(t.len());
    let mut i = 0;
    'outer: while i < b.len() {
        for &(first, mids, second, to) in PAIRS {
            if !t[i..].starts_with(first) {
                continue;
            }
            let ws = |mut j: usize| {
                while j < b.len() && (b[j] as char).is_whitespace() {
                    j += 1;
                }
                j
            };
            let j = ws(i + first.len());
            // golden\s+hour needs space; the others take \s* (and high\s*-?\s*key).
            if first == "golden" && j == i + first.len() {
                continue;
            }
            let mut try_end = |j: usize| t[j..].starts_with(second).then_some(j + second.len());
            let end = if let Some(e) = try_end(j) {
                Some(e)
            } else {
                mids.iter().find_map(|m| t[j..].starts_with(m).then(|| ws(j + m.len()))).and_then(&mut try_end)
            };
            if let Some(e) = end {
                out.push_str(to);
                i = e;
                continue 'outer;
            }
        }
        let c = t[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Words for what an ask is about: the subject (the AI Subject mask) or the rest.
#[rustfmt::skip]
const SUBJECT_WORDS: &[&str] = &["subject", "subjects", "person", "people", "face", "faces", "skin", "model", "logo", "logos", "text", "lettering", "letters", "sign", "signs", "branding", "brand", "sponsor", "sponsors", "decals", "car", "kart", "bike", "product", "main", "foreground", "them", "him", "her"];
const BACKGROUND_WORDS: &[&str] = &["background", "backgrounds", "bg", "backdrop", "surroundings", "rest", "everything", "else", "around", "behind"];

/// Phrases that are one ask ("stand out", "bring out").
fn join_asks(t: &str) -> String {
    let mut t = format!(" {t} ");
    for (from, to) in [
        (" stand out ", " standout "),
        (" stands out ", " standout "),
        (" standing out ", " standout "),
        (" stand-out ", " standout "),
        (" bring out ", " standout "),
        (" brings out ", " standout "),
        (" pop out ", " pop "),
        (" more visible ", " standout "),
        (" easier to read ", " readable "),
    ] {
        t = t.replace(from, to);
    }
    t
}

/// What a mood in words asks for, or None when nothing in it is a mood Flightroom knows.
pub fn parse_mood(text: &str) -> Option<Mood> {
    let t = join_asks(&join_pairs(&text.to_lowercase())).replace([',', ';', '.', '!', '?'], " , ");
    let words: Vec<&str> = t.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '&' || c == ',')).filter(|w| !w.is_empty()).collect();
    // The nearest subject or background word within a few words: "brighter
    // subject", "make the background darker".
    // Looks after the word first ("darker background"), then before it
    // ("background darker"); a comma, "and" or "but" ends the search.
    let target = |i: usize| -> Option<bool> {
        let side = |step: isize| -> Option<(usize, bool)> {
            let mut j = i as isize;
            for d in 1..=4 {
                j += step;
                let w = *words.get(usize::try_from(j).ok()?)?;
                if matches!(w, "and" | "but" | "while" | "," | "with") {
                    return None;
                }
                if SUBJECT_WORDS.contains(&w) {
                    return Some((d, true));
                }
                if BACKGROUND_WORDS.contains(&w) {
                    return Some((d, false));
                }
            }
            None
        };
        match (side(1), side(-1)) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a.1 } else { b.1 }),
            (a, b) => a.or(b).map(|x| x.1),
        }
    };
    let mut m = Mood::default();
    let (mut k, mut not) = (1.0, false);
    for (i, &w) in words.iter().enumerate() {
        if w == "," || SUBJECT_WORDS.contains(&w) || BACKGROUND_WORDS.contains(&w) {
            continue;
        }
        if MORE.contains(&w) {
            k = 1.5;
            continue;
        }
        if LESS.contains(&w) {
            k = 0.5;
            continue;
        }
        if w == "not" || w == "no" || w == "without" {
            not = true;
            continue;
        }
        if SKIP.contains(&w) {
            continue;
        }
        let id = look_for(w).map(|id| match (id, target(i)) {
            ("bright", Some(true)) => "bright-subject",
            ("dark", Some(true)) => "dark-subject",
            ("bright", Some(false)) => "bright-background",
            ("dark", Some(false)) => "dark-background",
            _ => id,
        });
        let hue = COLOR_WORDS.iter().find(|c| c.0 == w).map(|c| c.1).or_else(|| {
            if w.len() >= 5 {
                COLOR_WORDS.iter().find(|c| near(w, c.0) <= 1).map(|c| c.1)
            } else {
                None
            }
        });
        if !not {
            if let Some(id) = id {
                match m.looks.iter_mut().find(|l| l.0 == id) {
                    Some(l) => l.1 = l.1.max(k),
                    None => m.looks.push((id, k)),
                }
            } else if let Some(h) = hue {
                m.colors.push((h, k));
            } else {
                m.unknown.push(w.to_string());
            }
        }
        k = 1.0;
        not = false;
    }
    if m.looks.is_empty() && m.colors.is_empty() {
        return None;
    }
    let mut names: Vec<&str> = m.looks.iter().map(|l| l.0).collect();
    names.extend(m.colors.iter().map(|(h, _)| COLOR_WORDS.iter().find(|c| c.1 == *h).map_or("", |c| c.0)));
    m.name = names.join(" ");
    Some(m)
}

// --- one recipe from the mixed looks -------------------------------------------------

fn wheel(h: f64, s: f64) -> [f64; 2] {
    let a = h * std::f64::consts::PI / 180.0;
    [s * a.cos(), s * a.sin()]
}
fn unwheel([x, y]: [f64; 2]) -> (f64, f64) {
    (js_round((y.atan2(x) * 180.0 / std::f64::consts::PI + 360.0) % 360.0), x.hypot(y))
}

#[derive(Clone, Debug, Default)]
pub struct Sub {
    pub pop: f64,
    pub sat: f64,
    pub clarity: f64,
    pub texture: f64,
    pub temp: f64,
}

#[derive(Clone, Debug)]
pub struct Glow {
    pub style: f64,
    pub amount: f64,
    pub range: f64,
    pub spread: f64,
    pub warmth: f64,
}

/// The looks mixed into one recipe.
#[derive(Clone, Debug, Default)]
pub struct Recipe {
    pub d_key: f64,
    pub key: Option<f64>,
    pub key_w: f64,
    pub spread: f64,
    pub chroma: f64,
    pub warm: f64,
    pub green: f64,
    pub fade: f64,
    pub roll: f64,
    pub bw: bool,
    pub set: Vec<(String, f64)>,
    pub mix: Vec<(String, f64)>,
    /// Colour wheels as x, y: shadows, midtones, highlights.
    pub grade: [[f64; 2]; 3],
    pub bal: f64,
    pub sub: Sub,
    pub glow: Option<Glow>,
}

fn add_to(v: &mut Vec<(String, f64)>, k: &str, x: f64) {
    match v.iter_mut().find(|e| e.0 == k) {
        Some(e) => e.1 += x,
        None => v.push((k.to_string(), x)),
    }
}
fn get(v: &[(String, f64)], k: &str) -> f64 {
    v.iter().find(|e| e.0 == k).map_or(0.0, |e| e.1)
}
fn put(v: &mut Vec<(String, f64)>, k: &str, x: f64) {
    match v.iter_mut().find(|e| e.0 == k) {
        Some(e) => e.1 = x,
        None => v.push((k.to_string(), x)),
    }
}

/// The looks in `mood` mixed into one recipe, scaled by `strength` (0.6 subtle,
/// 1 normal, 1.4 strong). Styles (dreamy, cinematic...) are averaged with each
/// other; modifiers (warm, dark, vivid...) add on top.
pub fn recipe_for(mood: &Mood, strength: f64) -> Recipe {
    let styles = mood.looks.iter().filter(|(id, _)| look(id).style).count() as f64;
    let mut r = Recipe::default();
    let mut pop_w = 0.0;
    // Glow styles 1-3: weight and the summed amount, range, spread, warmth.
    let mut glows: [(f64, [f64; 4], bool); 4] = Default::default();
    for &(id, k0) in &mood.looks {
        let l = look(id);
        let k = k0 * strength * if l.style { 1.0 / styles } else { 1.0 };
        r.d_key += l.d_key * k;
        r.spread += (l.spread - 1.0) * k;
        r.chroma += (l.chroma - 1.0) * k;
        r.warm += l.warm * k;
        r.green += l.green * k;
        r.fade += l.fade * k;
        r.roll += l.roll * k;
        r.bal += l.bal * k;
        if let Some(key) = l.key {
            r.key = Some(r.key.map_or(key, |rk| (rk + key) / 2.0));
            r.key_w = r.key_w.max(l.key_w * k.min(1.0));
        }
        if l.bw {
            r.bw = true;
        }
        for &(s, v) in l.set {
            add_to(&mut r.set, s, v * k);
        }
        for &(s, v) in l.mix {
            add_to(&mut r.mix, s, v * k);
        }
        for (z, g) in [l.sh, l.mid, l.hi].into_iter().enumerate() {
            if let Some([h, s]) = g {
                let v = wheel(h, s);
                r.grade[z] = [r.grade[z][0] + v[0] * k, r.grade[z][1] + v[1] * k];
            }
        }
        for &(s, v) in l.sub {
            match s {
                "pop" => {
                    r.sub.pop += v * k;
                    pop_w += k;
                }
                "sat" => r.sub.sat += v * k,
                "clarity" => r.sub.clarity += v * k,
                "texture" => r.sub.texture += v * k,
                _ => r.sub.temp += v * k,
            }
        }
        if let Some(g) = l.glow {
            let e = &mut glows[g[0] as usize];
            e.0 += k;
            e.2 = true;
            for i in 0..4 {
                e.1[i] += g[i + 1] * k;
            }
        }
    }
    // One glow style for the photo (as in Lightroom): the one the looks lean on most.
    let mut top: Option<usize> = None;
    for st in 1..=3 {
        if glows[st].2 && top.is_none_or(|t| glows[st].0 > glows[t].0) {
            top = Some(st);
        }
    }
    r.glow = top.map(|t| {
        let (w, v, _) = glows[t];
        Glow { style: t as f64, amount: v[0], range: v[1] / w, spread: v[2] / w, warmth: v[3] / w }
    });
    for &(hue, k0) in &mood.colors {
        // Cool colours in the shadows, warm ones in the highlights, a little in the midtones.
        let k = k0 * strength;
        let warm_hue = hue < 75.0 || hue > 320.0;
        let z = if warm_hue { 2 } else { 0 };
        let (v, m) = (wheel(hue, 18.0 * k), wheel(hue, 6.0 * k));
        r.grade[z] = [r.grade[z][0] + v[0], r.grade[z][1] + v[1]];
        r.grade[1] = [r.grade[1][0] + m[0], r.grade[1][1] + m[1]];
    }
    // A subject always stands out a little, unless a look says how much.
    r.sub.pop = if pop_w != 0.0 { r.sub.pop / pop_w.max(1.0) * pop_w.min(1.5) } else { 0.035 * strength };
    r
}

// --- what the vision model saw -------------------------------------------------------

#[rustfmt::skip]
const SCENE_WORDS: &[(&str, &[&str])] = &[
    ("sunset", &["sunset", "sunrise", "dusk", "dawn", "golden hour", "setting sun", "sun is setting", "sun sets", "evening sun", "twilight"]),
    ("night", &["night", "nighttime", "dark sky", "after dark", "moonlight", "starry", "stars"]),
    ("lights", &["lights", "lamps", "street light", "streetlight", "neon", "headlights", "candle", "lanterns", "fairy lights", "illuminated", "lit up"]),
    ("sun", &["sunny", "sunlight", "bright sun", "clear sky", "blue sky", "daylight", "midday"]),
    ("overcast", &["overcast", "cloudy", "grey sky", "gray sky", "rain", "rainy", "storm", "stormy"]),
    ("fog", &["fog", "foggy", "mist", "misty", "haze", "hazy", "smoke"]),
    ("backlit", &["backlit", "silhouette", "against the sun", "sun behind", "lens flare", "sun flare"]),
    ("indoor", &["indoor", "indoors", "inside", "room", "kitchen", "restaurant", "cafe", "studio", "bedroom", "living room", "office"]),
    ("snow", &["snow", "snowy", "ice", "icy", "winter", "frost"]),
    ("beach", &["beach", "sea", "ocean", "coast", "shore", "waves", "sand"]),
    ("forest", &["forest", "woods", "trees", "jungle", "park", "garden", "grass", "field", "meadow", "leaves"]),
    ("mountain", &["mountain", "mountains", "hills", "valley", "landscape", "lake", "river", "canyon", "cliff", "desert"]),
    ("city", &["city", "street", "building", "buildings", "skyline", "urban", "downtown", "road", "bridge", "architecture", "alley"]),
    ("person", &["person", "man", "woman", "boy", "girl", "child", "people", "portrait", "face", "couple", "bride", "groom", "baby", "model", "he ", "she "]),
    ("animal", &["dog", "cat", "bird", "horse", "animal", "puppy", "kitten", "deer", "wildlife", "pet"]),
    ("vehicle", &["car", "cars", "truck", "motorcycle", "bike", "kart", "vehicle", "race", "racing", "train", "plane", "aircraft", "boat"]),
    ("food", &["food", "dish", "plate", "meal", "coffee", "cake", "dessert", "drink", "bread", "fruit"]),
    ("flower", &["flower", "flowers", "blossom", "bloom", "petals", "rose", "tulip"]),
];

/// What a description says about the photo: SCENE_WORDS keys, e.g.
/// "A man walks down a city street at night under neon lights." -> person, city, night, lights.
pub fn read_scene(text: &str) -> Vec<&'static str> {
    let mut t = String::from(" ");
    let mut space = true;
    for c in text.to_lowercase().chars() {
        let c = if c.is_ascii_lowercase() { c } else { ' ' };
        if c == ' ' {
            if !space {
                t.push(' ');
            }
            space = true;
        } else {
            t.push(c);
            space = false;
        }
    }
    if !space {
        t.push(' ');
    }
    SCENE_WORDS.iter().filter(|(_, ws)| ws.iter().any(|w| t.contains(&format!(" {} ", w.trim())))).map(|(k, _)| *k).collect()
}

const LIGHT_MOOD: [(&str, &str); 4] = [("sunset", "golden"), ("fog", "dreamy"), ("snow", "airy"), ("overcast", "moody")];
#[rustfmt::skip]
const SUBJECT_MOOD: [(&str, &str); 9] = [("vehicle", "sporty"), ("food", "warm"), ("flower", "airy"), ("animal", "natural"), ("person", "natural"),
    ("beach", "summer"), ("forest", "earthy"), ("mountain", "cinematic"), ("city", "cinematic")];

/// A mood for a photo the user gave no words for, from the model's description:
/// one for its light and one for its subject (the first sentence counts first).
pub fn auto_mood(description: &str) -> Mood {
    let all = read_scene(description);
    let main = read_scene(description.split(['.', '!', '?']).next().unwrap_or(""));
    let mut looks: Vec<(&'static str, f64)> = Vec::new();
    let night = all.contains(&"night").then(|| if all.contains(&"lights") { "neon" } else { "moody" });
    let light = night.or_else(|| LIGHT_MOOD.iter().find(|(k, _)| all.contains(k)).map(|x| x.1));
    if let Some(l) = light {
        looks.push((l, 1.0));
    }
    let subject = SUBJECT_MOOD.iter().find(|(k, _)| main.contains(k)).or_else(|| SUBJECT_MOOD.iter().find(|(k, _)| all.contains(k))).map(|x| x.1);
    if let Some(s) = subject.filter(|s| Some(*s) != light) {
        looks.push((s, 1.0));
    }
    if looks.is_empty() {
        looks.push((if all.contains(&"indoor") { "cozy" } else { "vivid" }, 1.0));
    }
    let name = looks.iter().map(|l| l.0).collect::<Vec<_>>().join(" ");
    Mood { looks, colors: vec![], name, unknown: vec![] }
}

/// The recipe adjusted to what's in the photo, with short notes on what changed.
pub fn scene_recipe(r: &mut Recipe, scene: &[&str], strength: f64) -> Vec<String> {
    let has = |k: &str| scene.contains(&k);
    let mut notes: Vec<&str> = Vec::new();
    let add = |r: &mut Recipe, k: &str, v: f64| add_to(&mut r.set, k, v * strength);
    let glowy = r.glow.as_ref().is_some_and(|g| g.amount >= 1.0);
    // People: skin stays natural, no crunchy clarity on faces, a soft frame.
    if has("person") {
        r.chroma = r.chroma.min(0.12);
        let h1 = get(&r.mix, "hue1");
        if h1 != 0.0 {
            put(&mut r.mix, "hue1", h1 * 0.3);
        }
        let s1 = get(&r.mix, "sat1");
        if s1 != 0.0 {
            put(&mut r.mix, "sat1", s1.min(5.0));
        }
        if get(&r.set, "clarity") > 5.0 {
            put(&mut r.set, "clarity", 5.0);
        }
        r.sub.clarity = 4.0;
        r.sub.texture = -6.0;
        if get(&r.set, "vignette") == 0.0 {
            add(r, "vignette", -12.0);
            notes.push("soft vignette");
        }
        notes.push("skin kept natural");
    }
    // Lights in the dark: halation round them, as film does; no lifting a noisy night.
    if has("night") || (has("lights") && !has("sun")) {
        r.d_key = r.d_key.min(0.015);
        if glowy {
            if let Some(g) = &mut r.glow {
                if g.style == 1.0 {
                    g.style = 2.0;
                }
            }
        } else if has("lights") {
            r.glow = Some(Glow { style: 3.0, amount: 18.0 * strength, range: 25.0, spread: 40.0, warmth: 30.0 });
        }
        if has("lights") {
            notes.push(if r.glow.as_ref().is_some_and(|g| g.style == 3.0) { "halation on the lights" } else { "bloom on the lights" });
        }
    }
    // Low sun: a warm bloom from the bright parts.
    if has("sunset") || has("backlit") {
        match &mut r.glow {
            Some(g) if g.amount >= 1.0 => {
                if g.style == 1.0 && has("backlit") {
                    g.style = 2.0;
                }
            }
            _ => r.glow = Some(Glow { style: 2.0, amount: 14.0 * strength, range: 40.0, spread: 55.0, warmth: 35.0 }),
        }
        if let Some(g) = &mut r.glow {
            g.amount *= 1.15;
        }
        notes.push("glow from the sun");
    }
    // Flat grey days get a little depth back; fog keeps its softness for dreamy moods.
    if has("overcast") && !glowy {
        add(r, "dehaze", 6.0);
        add(r, "clarity", 5.0);
        r.spread += 0.04;
    }
    if has("fog") {
        if glowy {
            if let Some(g) = &mut r.glow {
                g.amount *= 1.2;
            }
        } else {
            add(r, "dehaze", 8.0);
        }
    }
    // Landscapes: a light vignette and crisp detail; buildings: no glow smearing lines.
    if has("mountain") || has("forest") || has("beach") {
        if get(&r.set, "vignette") == 0.0 {
            add(r, "vignette", -8.0);
            notes.push("light vignette");
        }
        if !has("fog") && !glowy {
            add(r, "texture", 6.0);
        }
    }
    if has("city") && !has("night") {
        if let Some(g) = &mut r.glow {
            g.amount *= 0.6;
        }
    }
    // Snow stays white: brighter, and never pushed toward a colour.
    if has("snow") {
        r.d_key += 0.02;
        r.warm = r.warm.clamp(-0.012, 0.008);
    }
    if has("food") {
        r.chroma += 0.06;
        r.warm += 0.004;
        if get(&r.set, "vignette") == 0.0 {
            add(r, "vignette", -10.0);
        }
    }
    if has("animal") {
        r.sub.texture = r.sub.texture.max(12.0);
    }
    if has("vehicle") {
        r.sub.clarity = r.sub.clarity.max(12.0);
        if get(&r.set, "vignette") == 0.0 {
            add(r, "vignette", -10.0);
        }
    }
    if has("flower") {
        if let Some(g) = &mut r.glow {
            g.amount *= 1.1;
        }
    }
    // Indoor light is often orange: a cold mood can go further, a warm one less far.
    if has("indoor") && r.warm > 0.0 {
        r.warm *= 0.7;
    }
    if let Some(g) = &mut r.glow {
        g.amount = g.amount.min(60.0);
    }
    let mut out: Vec<String> = Vec::new();
    for n in notes {
        if !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    }
    out
}

// --- the settings ----------------------------------------------------------------

fn step(key: &str) -> f64 {
    match key {
        "exposure" => 0.05,
        "temp" => 50.0,
        _ => 1.0,
    }
}

fn fit(key: &str, v: f64) -> f64 {
    match sliders().iter().find(|s| s.key == key) {
        Some(sl) => (js_round(v / step(key)) * step(key)).clamp(sl.min, sl.max),
        None => v,
    }
}

/// What an AI grade sets, put back to where it starts each time (so grading
/// twice gives the same as grading once).
pub fn mood_keys() -> Vec<String> {
    let mut k: Vec<String> = [
        "contrast", "highlights", "shadows", "whites", "blacks", "texture", "clarity", "dehaze", "vibrance", "saturation", "gShadowHue", "gShadowSat", "gShadowLum", "gMidHue", "gMidSat", "gMidLum", "gHighHue", "gHighSat", "gHighLum", "gGlobalHue", "gGlobalSat", "gGlobalLum", "gBalance", "gBlending", "vignette", "grain", "grainSize", "glow", "glowRange", "glowSpread", "glowWarmth",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for kind in ["hue", "sat", "lum"] {
        for i in 0..8 {
            k.push(format!("{kind}{i}"));
        }
    }
    k
}

/// The fixed part of a grade: wheels, mixer, curve and look sliders, on top of `base`.
pub fn look_settings(base: &Settings, r: &Recipe) -> Settings {
    let mut s = base.clone();
    for k in mood_keys() {
        if let Some(sl) = sliders().iter().find(|sl| sl.key == k) {
            s.set(&k, sl.def.unwrap_or(0.0));
        }
    }
    s.curves[0] = LINEAR_CURVE.to_vec();
    s.bw = r.bw;
    let known = |k: &str| sliders().iter().any(|sl| sl.key == k);
    for (k, v) in r.set.iter().chain(&r.mix) {
        if known(k) {
            s.set(k, fit(k, *v));
        }
    }
    for (z, hue, sat) in [(0, "gShadowHue", "gShadowSat"), (1, "gMidHue", "gMidSat"), (2, "gHighHue", "gHighSat")] {
        let (h, m) = unwheel(r.grade[z]);
        s.set(hue, h);
        s.set(sat, fit(sat, m));
    }
    s.set("gBalance", fit("gBalance", r.bal));
    s.set("glowStyle", 2.0);
    if let Some(g) = r.glow.as_ref().filter(|g| g.amount >= 1.0) {
        s.set("glowStyle", g.style);
        s.set("glow", fit("glow", g.amount));
        s.set("glowRange", fit("glowRange", g.range));
        s.set("glowSpread", fit("glowSpread", g.spread));
        s.set("glowWarmth", fit("glowWarmth", g.warmth));
    }
    // Faded blacks and soft whites on the point curve, as the classic looks do it.
    let (fade, roll) = (r.fade.clamp(0.0, 1.0), r.roll.clamp(0.0, 1.0));
    if fade > 0.01 || roll > 0.01 {
        s.curves[0] = clean_curve(&[[0.0, 42.0 * fade], [64.0, 64.0 + 10.0 * fade], [192.0, 192.0 - 5.0 * roll], [255.0, 255.0 - 26.0 * roll]]);
    }
    s
}

// --- measuring a render ------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct Measure {
    pub l50: f64,
    pub l05: f64,
    pub l95: f64,
    pub spread: f64,
    pub c: f64,
    pub a: f64,
    pub b: f64,
    pub area: f64,
}

fn lin() -> &'static [f32; 256] {
    use std::sync::OnceLock;
    static T: OnceLock<[f32; 256]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let c = i as f64 / 255.0;
            *v = (if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }) as f32;
        }
        t
    })
}

/// OKLab measures of a render (RGBA 8-bit). `weight` (0-1 per pixel) measures
/// only part of it. L50 middle brightness, spread = L95 - L05, a/b the overall
/// tint of the parts that aren't clipped, C colourfulness apart from that tint.
pub fn measure(rgba: &[u8], weight: Option<&[f32]>) -> Option<Measure> {
    let lin = lin();
    let n = rgba.len() / 4;
    let step = if n > 400_000 { 2 } else { 1 };
    let mut hist = [0f64; 256];
    let cap = n.div_ceil(step);
    let (mut aa, mut bb, mut ww) = (Vec::with_capacity(cap), Vec::with_capacity(cap), Vec::with_capacity(cap));
    let (mut wsum, mut asum, mut bsum, mut tsum) = (0f64, 0f64, 0f64, 0f64);
    let mut i = 0;
    while i < n {
        let w = weight.map_or(1.0, |x| x[i] as f64);
        if w > 0.004 {
            let (r, g, b) = (lin[rgba[i * 4] as usize] as f64, lin[rgba[i * 4 + 1] as usize] as f64, lin[rgba[i * 4 + 2] as usize] as f64);
            let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
            let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
            let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
            let ll = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
            let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
            let bv = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
            hist[js_round(ll * 255.0).clamp(0.0, 255.0) as usize] += w;
            wsum += w;
            aa.push(a as f32);
            bb.push(bv as f32);
            ww.push(w as f32);
            if ll > 0.08 && ll < 0.97 {
                asum += a * w;
                bsum += bv * w;
                tsum += w;
            }
        }
        i += step;
    }
    if wsum == 0.0 {
        return None;
    }
    let a = if tsum != 0.0 { asum / tsum } else { 0.0 };
    let b = if tsum != 0.0 { bsum / tsum } else { 0.0 };
    let mut csum = 0f64;
    for k in 0..aa.len() {
        csum += (aa[k] as f64 - a).hypot(bb[k] as f64 - b) * ww[k] as f64;
    }
    let at = |q: f64| {
        let mut acc = 0.0;
        for (i, h) in hist.iter().enumerate() {
            acc += h;
            if acc >= q * wsum {
                return i as f64 / 255.0;
            }
        }
        1.0
    };
    let (l05, l95) = (at(0.05), at(0.95));
    Some(Measure { l50: at(0.5), l05, l95, spread: (l95 - l05).max(0.02), c: csum / wsum, a, b, area: wsum / (n as f64 / step as f64) })
}

// --- the targets and the solve ---------------------------------------------------------

fn smooth(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where the mood should land for a photo measuring `m`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Want {
    pub l: f64,
    pub spread: f64,
    pub c: f64,
    pub a: f64,
    pub b: f64,
}

pub fn targets(m: &Measure, r: &Recipe) -> Want {
    let mut l = m.l50 + r.d_key;
    if let Some(k) = r.key {
        l += (k - l) * r.key_w;
    }
    if r.d_key > 0.0 {
        l = m.l50 + (l - m.l50) * (1.0 - smooth(0.68, 0.85, m.l50));
    }
    if r.d_key < 0.0 {
        l = m.l50 + (l - m.l50) * (1.0 - smooth(0.4, 0.22, m.l50));
    }
    let mut spread = m.spread * (1.0 + r.spread);
    if r.spread > 0.0 {
        spread = m.spread + (spread - m.spread) * (1.0 - smooth(0.6, 0.85, m.spread));
    }
    if r.spread < 0.0 {
        spread = m.spread + (spread - m.spread) * (1.0 - smooth(0.4, 0.2, m.spread));
    }
    let mut c = m.c * (1.0 + r.chroma);
    if r.chroma > 0.0 {
        c = c.min(m.c * 1.6).min(m.c + (0.14 - m.c.min(0.14)) * 0.6 + 0.004);
    }
    let sign = if r.warm > 0.0 { 1.0 } else if r.warm < 0.0 { -1.0 } else { 0.0 };
    let b = m.b + r.warm * (1.0 - 0.6 * ((sign * m.b) / 0.03).clamp(0.0, 1.0));
    let a = m.a + r.green;
    Want { l: l.clamp(0.12, 0.88), spread: spread.clamp(0.15, 0.95), c: if r.bw { 0.0 } else { c.max(0.004) }, a, b }
}

struct Var {
    key: &'static str,
    of: fn(&Measure) -> f64,
    want: fn(&Want) -> f64,
    step: f64,
    lo: f64,
    hi: f64,
    tol: f64,
    color: bool,
}

#[rustfmt::skip]
const VARS: [Var; 5] = [
    Var { key: "exposure", of: |m| m.l50, want: |w| w.l, step: 0.4, lo: -2.0, hi: 2.0, tol: 0.006, color: false },
    Var { key: "contrast", of: |m| m.spread, want: |w| w.spread, step: 25.0, lo: -40.0, hi: 40.0, tol: 0.01, color: false },
    Var { key: "saturation", of: |m| m.c, want: |w| w.c, step: 25.0, lo: -50.0, hi: 40.0, tol: 0.002, color: true },
    Var { key: "mired", of: |m| m.b, want: |w| w.b, step: -20.0, lo: -60.0, hi: 60.0, tol: 0.0015, color: true },
    Var { key: "tint", of: |m| m.a, want: |w| w.a, step: 12.0, lo: -25.0, hi: 25.0, tol: 0.0015, color: true },
];

fn with_vars(look: &Settings, base: &Settings, x: &HashMap<&str, f64>) -> Settings {
    let mut s = look.clone();
    s.set("exposure", fit("exposure", base.g("exposure") + x["exposure"]));
    s.set("contrast", fit("contrast", look.g("contrast") + x["contrast"]));
    s.set("saturation", fit("saturation", look.g("saturation") + x["saturation"]));
    s.set("temp", fit("temp", 1e6 / (1e6 / base.g("temp") + x["mired"])));
    s.set("tint", fit("tint", base.g("tint") + x["tint"]));
    if x["mired"].abs() > 0.5 || x["tint"].abs() > 0.5 {
        s.wb = "Custom".into();
    }
    s
}

/// Solves A x = b (small, square) by elimination with partial pivoting.
fn solve_linear(a: &[Vec<f64>], b: &[f64]) -> Option<Vec<f64>> {
    let n = b.len();
    let mut m: Vec<Vec<f64>> = a.iter().zip(b).map(|(row, v)| row.iter().copied().chain([*v]).collect()).collect();
    for c in 0..n {
        let mut p = c;
        for r in c + 1..n {
            if m[r][c].abs() > m[p][c].abs() {
                p = r;
            }
        }
        m.swap(c, p);
        if m[c][c].abs() < 1e-12 {
            return None;
        }
        for r in c + 1..n {
            let f = m[r][c] / m[c][c];
            for k in c..=n {
                m[r][k] -= f * m[c][k];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let mut v = m[r][n];
        for k in r + 1..n {
            v -= m[r][k] * x[k];
        }
        x[r] = v / m[r][r];
    }
    Some(x)
}

pub struct Graded {
    pub settings: Settings,
    pub before: Measure,
    pub after: Measure,
    pub want: Want,
    /// The render of `settings`.
    pub last: Vec<u8>,
}

/// Grades `base` to recipe `r`. `render(settings)` gives RGBA 8-bit pixels of
/// the photo with those settings. First it tries each slider on its own to see
/// what it does to this photo, then a few rounds of: work out all sliders
/// together, render, measure, learn from the miss. `step(i, n)` says how far.
pub fn solve_grade(base: &Settings, r: &Recipe, mut render: impl FnMut(&Settings) -> Result<Vec<u8>, String>, mut on_step: impl FnMut(usize, usize)) -> Result<Graded, String> {
    let rounds = 3;
    // The photo with nothing a grade owns: its own exposure, white balance and profile.
    let base = look_settings(base, &recipe_for(&Mood::default(), 0.0));
    let before = measure(&render(&base)?, None).ok_or("The photo is empty")?;
    let mut want = targets(&before, r);
    let look = look_settings(&base, r);
    let vars: Vec<&Var> = VARS.iter().filter(|v| !(r.bw && v.color)).collect();
    let n = vars.len();
    let steps = 1 + n + rounds;
    let mut stepn = 0;
    let mut tick = || {
        stepn += 1;
        on_step(stepn, steps);
    };
    let mut x: HashMap<&str, f64> = VARS.iter().map(|v| (v.key, 0.0)).collect();
    let read = |m: &Measure| -> Vec<f64> { vars.iter().map(|v| (v.of)(m) / v.tol).collect() };
    tick();
    let m0 = measure(&render(&look)?, None).unwrap_or(before);
    let mut y = read(&m0);
    let toward = |w: f64, m: f64, d: f64| {
        let v = if d < 0.0 { w.min(m) } else if d > 0.0 { w.max(m) } else { m };
        v.clamp(m * (1.0 - d.abs()), m * (1.0 + d.abs()))
    };
    want.spread = toward(want.spread, m0.spread, r.spread);
    if !r.bw {
        want.c = toward(want.c, m0.c, r.chroma);
    }
    want.b = m0.b + (want.b - before.b);
    want.a = m0.a + (want.a - before.a);
    let goal: Vec<f64> = vars.iter().map(|v| (v.want)(&want) / v.tol).collect();
    // What each slider alone does here (Jacobian, by trying it).
    let mut jac = vec![vec![0.0; n]; n];
    for j in 0..n {
        tick();
        let v = vars[j];
        let mut xj = x.clone();
        xj.insert(v.key, v.step);
        let m = measure(&render(&with_vars(&look, &base, &xj))?, None).unwrap_or(m0);
        let yj = read(&m);
        for i in 0..n {
            jac[i][j] = (yj[i] - y[i]) / v.step;
        }
    }
    let (mut settings, mut last, mut after) = (look.clone(), None, m0);
    for _ in 0..rounds {
        let err: Vec<f64> = goal.iter().zip(&y).map(|(g, y)| g - y).collect();
        if err.iter().all(|e| e.abs() <= 1.0) {
            break;
        }
        // Newton step with a price on moving sliders, so a slider that hardly
        // helps stays put rather than being pushed to its end to win a little.
        let jt: Vec<Vec<f64>> = (0..n).map(|j| jac.iter().map(|row| row[j]).collect()).collect();
        let mut a: Vec<Vec<f64>> = jt.iter().map(|row| jt.iter().map(|col| row.iter().zip(col).map(|(p, q)| p * q).sum()).collect()).collect();
        let mut rhs: Vec<f64> = jt.iter().map(|row| row.iter().zip(&err).map(|(p, q)| p * q).sum()).collect();
        for (i, v) in vars.iter().enumerate() {
            let p = 1.0 / (v.step * v.step);
            a[i][i] += p;
            rhs[i] -= p * x[v.key];
        }
        let Some(dx) = solve_linear(&a, &rhs) else { break };
        let old: Vec<f64> = vars.iter().map(|v| x[v.key]).collect();
        for (j, v) in vars.iter().enumerate() {
            let nv = (x[v.key] + dx[j]).clamp(v.lo, v.hi);
            x.insert(v.key, nv);
        }
        settings = with_vars(&look, &base, &x);
        tick();
        let px = render(&settings)?;
        let m = measure(&px, None);
        last = Some(px);
        let Some(m) = m else { break };
        let y2 = read(&m);
        let moved: Vec<f64> = vars.iter().enumerate().map(|(j, v)| x[v.key] - old[j]).collect();
        // Broyden: correct what we thought the sliders do by how far off the guess was.
        let mm: f64 = moved.iter().map(|d| d * d).sum();
        if mm > 1e-12 {
            let miss: Vec<f64> = (0..n).map(|i| y2[i] - y[i] - jac[i].iter().zip(&moved).map(|(j, d)| j * d).sum::<f64>()).collect();
            for i in 0..n {
                for k in 0..n {
                    jac[i][k] += miss[i] * moved[k] / mm;
                }
            }
        }
        y = y2;
        after = m;
    }
    let last = match last {
        Some(l) => l,
        None => render(&settings)?,
    };
    Ok(Graded { settings, before, after, want, last })
}

// --- the subject --------------------------------------------------------------------

/// A subject mask (top row first, 0-255, mw x mh) as weights for a w x h
/// render (top row first): inside and outside.
pub fn mask_weights(mask: &[u8], mw: usize, mh: usize, w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut inw, mut outw) = (vec![0f32; w * h], vec![0f32; w * h]);
    for y in 0..h {
        let my = (mh - 1).min(((y as f64 + 0.5) * mh as f64 / h as f64) as usize);
        for x in 0..w {
            let mx = (mw - 1).min(((x as f64 + 0.5) * mw as f64 / w as f64) as usize);
            let v = mask[my * mw + mx] as f32 / 255.0;
            inw[y * w + x] = if v > 0.5 { v } else { 0.0 };
            outw[y * w + x] = if v < 0.15 { 1.0 - v } else { 0.0 };
        }
    }
    (inw, outw)
}

/// The subject's own sliders: brighter than its surroundings by the mood's pop,
/// some colour back when the mood takes colour away, a little clarity, warmth
/// kept on skin in cold moods. None when there's no clear subject.
pub fn subject_adjust(sub: Option<Measure>, bg: Option<Measure>, r: &Recipe, global_chroma: f64) -> Option<Vec<(&'static str, f64)>> {
    let (sub, bg) = (sub?, bg?);
    if sub.area < 0.006 || sub.area > 0.8 {
        return None;
    }
    let mut adj: Vec<(&'static str, f64)> = Vec::new();
    let gap = sub.l50 - bg.l50;
    if gap < r.sub.pop {
        let l = sub.l50 + 0.1f64.min(r.sub.pop - gap);
        adj.push(("exposure", (js_round(3.0 * (l / sub.l50.max(0.05)).log2() * 0.85 * 20.0) / 20.0).clamp(0.0, 0.6)));
    } else if gap > r.sub.pop + 0.2 {
        adj.push(("exposure", -0.2));
    }
    if !r.bw {
        let back = if global_chroma < 0.95 { (1.0 / global_chroma - 1.0) * 40.0 } else { 0.0 };
        adj.push(("saturation", js_round((back + r.sub.sat).clamp(-30.0, 40.0))));
        if r.warm < -0.005 {
            let t = if r.sub.temp != 0.0 { r.sub.temp } else { 8.0 };
            adj.push(("temp", js_round(t.clamp(0.0, 25.0))));
        } else if r.sub.temp != 0.0 {
            adj.push(("temp", js_round(r.sub.temp.clamp(-25.0, 25.0))));
        }
    }
    let c = if r.sub.clarity != 0.0 { r.sub.clarity } else { 8.0 };
    adj.push(("clarity", js_round(c.clamp(-50.0, 50.0))));
    let t = if r.sub.texture != 0.0 { r.sub.texture } else { 6.0 };
    adj.push(("texture", js_round(t.clamp(-50.0, 50.0))));
    adj.retain(|(_, v)| *v != 0.0);
    Some(adj)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::TempTint;

    fn base() -> Settings {
        Settings::defaults(TempTint { temp: 5500.0, tint: 0.0 }, "Adobe Color")
    }

    /// mood.test.js's stand-in renderer: a grey-to-colour ramp whose
    /// brightness, contrast, colour and warmth follow the sliders roughly.
    fn fake_render(s: &Settings) -> Result<Vec<u8>, String> {
        let n = 64 * 64;
        let mut px = vec![0u8; n * 4];
        let k = 2f64.powf(s.g("exposure") * 0.8);
        let c = 1.0 + s.g("contrast") / 140.0;
        let sat = if s.g("saturation") <= -100.0 || s.bw { 0.0 } else { 1.0 + s.g("saturation") / 90.0 };
        let warm = (1e6 / 5500.0 - 1e6 / s.g("temp")) / 160.0;
        let tint = s.g("tint") / 300.0;
        let q = |v: f64| (255.0 * v.clamp(0.0, 1.0)).round() as u8;
        for i in 0..n {
            let t = (i % 64) as f64 / 63.0;
            let hue = (i / 64) as f64 / 64.0 * 6.28;
            let y = (0.5 + (t.powf(1.4) * k - 0.5) * c).clamp(0.0, 1.0);
            let ch = 0.18 * sat;
            px[i * 4] = q(y * (1.0 + ch * hue.cos() + warm + tint * 0.5));
            px[i * 4 + 1] = q(y * (1.0 + ch * (hue + 2.1).cos() - tint));
            px[i * 4 + 2] = q(y * (1.0 + ch * (hue + 4.2).cos() - warm + tint * 0.5));
            px[i * 4 + 3] = 255;
        }
        Ok(px)
    }

    #[test]
    fn reads_moods() {
        assert_eq!(parse_mood("Dreamy").unwrap().looks, vec![("dreamy", 1.0)]);
        assert_eq!(parse_mood("cinamatic").unwrap().looks[0].0, "cinematic");
        assert_eq!(parse_mood("very warm and a bit faded").unwrap().looks, vec![("warm", 1.5), ("matte", 0.5)]);
        assert_eq!(parse_mood("moody teal").unwrap().colors, vec![(195.0, 1.0)]);
        assert_eq!(parse_mood("black and white").unwrap().looks[0].0, "noir");
        assert_eq!(parse_mood("golden hour").unwrap().looks[0].0, "golden");
        assert_eq!(parse_mood("teal & orange").unwrap().looks[0].0, "cinematic");
        assert_eq!(parse_mood("moody teal").unwrap().name, "moody teal");
        assert!(parse_mood("qwzx florp").is_none());
        assert_eq!(parse_mood("Make the logos stand out").unwrap().looks, vec![("stand-out", 1.0)]);
        assert_eq!(parse_mood("make the subject pop").unwrap().looks, vec![("stand-out", 1.0)]);
        assert_eq!(parse_mood("brighter subject, darker background").unwrap().looks, vec![("bright-subject", 1.0), ("dark-background", 1.0)]);
        assert_eq!(parse_mood("make the background a bit darker").unwrap().looks, vec![("dark-background", 0.5)]);
        assert_eq!(parse_mood("brighten the faces").unwrap().looks, vec![("bright-subject", 1.0)]);
        assert_eq!(parse_mood("subject brighter and background darker").unwrap().looks, vec![("bright-subject", 1.0), ("dark-background", 1.0)]);
        assert_eq!(parse_mood("darker and moody").unwrap().looks, vec![("dark", 1.0), ("moody", 1.0)]);
        assert!(recipe_for(&parse_mood("make the logos stand out").unwrap(), 1.0).sub.pop > 0.09);
        assert!(parse_mood("").is_none());
    }

    #[test]
    fn mixes_recipes() {
        let one = recipe_for(&parse_mood("dreamy").unwrap(), 1.0);
        let two = recipe_for(&parse_mood("dreamy cinematic").unwrap(), 1.0);
        assert!((two.fade - (one.fade / 2.0 + 0.06)).abs() < 1e-5);
        assert!(recipe_for(&parse_mood("warm").unwrap(), 1.0).warm > 0.0);
        assert!(recipe_for(&parse_mood("cold").unwrap(), 1.0).warm < 0.0);
        let s = look_settings(&base(), &recipe_for(&parse_mood("vintage teal").unwrap(), 1.4));
        for k in mood_keys() {
            if let Some(sl) = sliders().iter().find(|sl| sl.key == k) {
                assert!(s.g(&k) >= sl.min && s.g(&k) <= sl.max, "{k}");
            }
        }
        assert!(s.curves[0][0][1] > 0.0);
    }

    #[test]
    fn lands_on_the_mood() {
        for words in ["warm", "cold", "dreamy", "moody", "vivid", "muted", "bright", "dramatic", "make the logos stand out", "darker background"] {
            let r = recipe_for(&parse_mood(words).unwrap(), 1.0);
            let g = solve_grade(&base(), &r, fake_render, |_, _| {}).unwrap();
            assert!((g.after.l50 - g.want.l).abs() < 0.03, "{words} L");
            assert!((g.after.b - g.want.b).abs() < 0.006, "{words} b");
            assert!((g.after.c - g.want.c).abs() < 0.015, "{words} C");
        }
        let before = measure(&fake_render(&base()).unwrap(), None).unwrap();
        let warm = solve_grade(&base(), &recipe_for(&parse_mood("warm").unwrap(), 1.0), fake_render, |_, _| {}).unwrap();
        let cold = solve_grade(&base(), &recipe_for(&parse_mood("cold").unwrap(), 1.0), fake_render, |_, _| {}).unwrap();
        assert!(warm.after.b > before.b + 0.01);
        assert!(cold.after.b < before.b - 0.01);
        assert!(warm.settings.g("temp") > 5500.0);
    }

    #[test]
    fn reads_scenes() {
        let s = read_scene("A man walks down a city street at night under neon lights.");
        for k in ["person", "city", "night", "lights"] {
            assert!(s.contains(&k), "{k}");
        }
        assert_eq!(auto_mood("A go-kart team poses on a race track. The sky is overcast.").name, "moody sporty");
    }

    #[test]
    fn follows_the_scene() {
        let m = Measure { l50: 0.5, spread: 0.5, c: 0.05, ..Default::default() };
        let r = recipe_for(&parse_mood("warm").unwrap(), 1.0);
        assert!(targets(&Measure { b: 0.04, ..m }, &r).b - 0.04 < targets(&m, &r).b);
        let (inw, _) = mask_weights(&[255, 255, 0, 0], 2, 2, 2, 2);
        assert_eq!(inw, vec![1.0, 1.0, 0.0, 0.0]);
        let moody = recipe_for(&parse_mood("moody").unwrap(), 1.0);
        let adj = subject_adjust(Some(Measure { l50: 0.4, area: 0.2, ..m }), Some(Measure { l50: 0.42, area: 0.8, ..m }), &moody, 0.75).unwrap();
        let get = |k: &str| adj.iter().find(|a| a.0 == k).map_or(0.0, |a| a.1);
        assert!(get("exposure") > 0.0 && get("saturation") > 0.0);
        assert!(subject_adjust(Some(Measure { l50: 0.4, area: 0.001, ..m }), Some(m), &moody, 1.0).is_none());
        let mut sc = read_scene("A man walks down a city street at night, lit by neon lights and street lamps.");
        sc.sort();
        assert_eq!(sc, vec!["city", "lights", "night", "person"]);
        assert!(read_scene("The sun is setting over a calm sea with waves on the sand.").contains(&"sunset"));
        assert!(read_scene("A golden hour photo of a beach with waves.").contains(&"sunset"));
        assert!(read_scene("").is_empty());
        assert!(!read_scene("Shelves in a theatre").contains(&"person"));
        assert_eq!(auto_mood("A go-kart race with number 89. Trees and people watch from the road. The sun is shining.").name, "sporty");
        assert_eq!(auto_mood("A couple on a beach at sunset.").name, "golden natural");
        assert_eq!(auto_mood("A city street at night with neon lights.").name, "neon cinematic");
        assert_eq!(auto_mood("A close-up of a red tire with a sticker.").name, "vivid");
        assert_eq!(auto_mood("").name, "vivid");
        let mut r = recipe_for(&parse_mood("very vivid gritty").unwrap(), 1.0);
        let notes = scene_recipe(&mut r, &["person"], 1.0);
        assert!(r.chroma <= 0.12 && get_v(&r.set, "clarity") <= 5.0 && r.sub.texture < 0.0 && get_v(&r.set, "vignette") < 0.0);
        assert!(notes.iter().any(|n| n == "skin kept natural"));
        let mut night = recipe_for(&parse_mood("moody").unwrap(), 1.0);
        scene_recipe(&mut night, &["night", "lights", "city"], 1.0);
        assert_eq!(night.glow.as_ref().unwrap().style, 3.0);
        assert!(night.d_key <= 0.015);
        let mut sun = recipe_for(&parse_mood("warm").unwrap(), 1.0);
        scene_recipe(&mut sun, &["sunset"], 1.0);
        assert_eq!(sun.glow.as_ref().unwrap().style, 2.0);
        assert!(look_settings(&base(), &sun).g("glow") > 0.0);
        let mut plain = recipe_for(&parse_mood("warm").unwrap(), 1.0);
        scene_recipe(&mut plain, &["indoor"], 1.0);
        assert!(plain.glow.is_none());
        assert!(look_settings(&base(), &recipe_for(&parse_mood("warm vignette").unwrap(), 1.0)).g("vignette") < 0.0);
        let h = look_settings(&base(), &recipe_for(&parse_mood("halation").unwrap(), 1.0));
        assert_eq!(h.g("glowStyle"), 3.0);
        assert!(h.g("glow") > 0.0);
    }

    fn get_v(v: &[(String, f64)], k: &str) -> f64 {
        super::get(v, k)
    }
}
