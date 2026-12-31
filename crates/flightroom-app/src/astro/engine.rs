//! The Astro tab's two workers. One runs Siril (opening, stacking, every step
//! before the nebula settings), the other draws Flightroom's nebula settings on
//! Siril's result. So the nebula sliders and the brush stay live while Siril is
//! busy. Both only ever do the latest thing asked for.

use super::setup;
use flightroom_astro::doc::Doc;
use flightroom_astro::nebula::{Look, Nebula};
use flightroom_astro::siril::Siril;
use flightroom_astro::stack::Job;
use flightroom_astro::steps::{Chain, Steps};
use flightroom_astro::{open, Cancel, STOPPED};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// What to draw.
#[derive(Clone, PartialEq)]
pub struct View {
    pub look: Arc<Look>,
    /// The photo as opened, only stretched.
    pub before: bool,
    /// The whole picture's long side on screen (pixels).
    pub edge: usize,
    /// Zoomed in: the part on screen (0..1: left, top, right, bottom), and its width in pixels.
    pub part: Option<([f32; 4], usize)>,
}

pub struct Frame {
    pub image: egui::ColorImage,
    /// The part of the picture it is (0..1).
    pub uv: [f32; 4],
}

pub enum Event {
    /// A photo opened: linear (dark, as from the camera), its size.
    Opened { path: PathBuf, linear: bool, size: [usize; 2] },
    OpenFailed(String),
    /// A stack was saved here, from this many of that many photos.
    Stacked { path: PathBuf, used: usize, of: usize },
    StackFailed(String),
    Exported(PathBuf),
    ExportFailed(String),
    Installed,
    InstallFailed(String),
}

/// What the window shows of the work.
#[derive(Default)]
pub struct Out {
    pub events: VecDeque<Event>,
    pub whole: Option<Frame>,
    pub part: Option<Frame>,
    /// Brightness counts of R, G and B, 0..1.
    pub hist: Option<Box<[[f32; 128]; 3]>>,
    /// What Siril is doing, how far along (0..1), and whether it's worth a bar of its own.
    pub busy: Option<Busy>,
    /// Steps that couldn't be done, and why.
    pub left_out: Vec<(&'static str, String)>,
    pub error: Option<String>,
    pub drawing: bool,
}

#[derive(Clone)]
pub struct Busy {
    pub kind: Kind,
    pub text: String,
    pub part: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Install,
    Open,
    Steps,
    Stack,
    Full,
    Export,
}

#[derive(Clone)]
pub struct Export {
    pub to: PathBuf,
    pub jpeg: Option<u8>,
    pub look: Arc<Look>,
}

#[derive(Default)]
struct Want {
    install: bool,
    open: Option<PathBuf>,
    stack: Option<(Job, PathBuf)>,
    steps: Option<Steps>,
    /// Full size is needed (zoomed in).
    full: bool,
    /// It's made, for the steps there are now.
    full_done: bool,
    export: Option<Export>,
    /// Let go of full size and of Siril's memory.
    rest: bool,
    quit: bool,
    /// The job going on now.
    now: Option<(Kind, Arc<Cancel>)>,
    /// The steps it's for, and the one it's at.
    at: Option<(Steps, &'static str)>,
}

#[derive(Default)]
struct Draw {
    small: Option<Doc>,
    before: Option<Doc>,
    /// Full size, and what it's exported to.
    full: Option<Doc>,
    drop_full: bool,
    clear: bool,
    view: Option<View>,
    export: Option<Export>,
    quit: bool,
}

struct Inner {
    want: Mutex<Want>,
    wake: Condvar,
    draw: Mutex<Draw>,
    wake_draw: Condvar,
    out: Mutex<Out>,
    ctx: egui::Context,
}

pub struct Engine(Arc<Inner>);

impl Drop for Engine {
    fn drop(&mut self) {
        let mut w = self.0.want.lock().unwrap();
        w.quit = true;
        if let Some((_, c)) = &w.now {
            c.stop();
        }
        drop(w);
        self.0.wake.notify_all();
        self.0.draw.lock().unwrap().quit = true;
        self.0.wake_draw.notify_all();
        // Siril's folder is removed by its worker: give it a moment.
        let t = Instant::now();
        while Arc::strong_count(&self.0) > 1 && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Engine {
    pub fn new(ctx: &egui::Context) -> Engine {
        let me = Arc::new(Inner { want: Default::default(), wake: Condvar::new(), draw: Default::default(), wake_draw: Condvar::new(), out: Default::default(), ctx: ctx.clone() });
        let (a, b) = (me.clone(), me.clone());
        std::thread::Builder::new().name("astro".into()).spawn(move || Worker::new(a).run()).expect("astro thread");
        std::thread::Builder::new().name("astro-draw".into()).spawn(move || drawer(&b)).expect("astro draw thread");
        Engine(me)
    }

    pub fn out(&self) -> std::sync::MutexGuard<'_, Out> {
        self.0.out.lock().unwrap()
    }

    /// Anything asked for that isn't done yet.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        let w = self.0.want.lock().unwrap();
        let d = self.0.draw.lock().unwrap();
        let o = self.0.out.lock().unwrap();
        w.now.is_some() || w.open.is_some() || w.stack.is_some() || w.steps.is_some() || w.export.is_some() || w.full && !w.full_done || d.small.is_some() || d.full.is_some() || d.view.is_some() || d.export.is_some() || o.busy.is_some() || o.drawing || !o.events.is_empty()
    }

    fn ask(&self, f: impl FnOnce(&mut Want)) {
        f(&mut self.0.want.lock().unwrap());
        self.0.wake.notify_all();
    }

    pub fn install(&self) {
        self.ask(|w| w.install = true);
    }

    pub fn open(&self, p: PathBuf) {
        self.ask(|w| {
            w.open = Some(p);
            w.steps = None;
            w.full = false;
            stop(w, |k| matches!(k, Kind::Open | Kind::Steps | Kind::Full));
        });
    }

    pub fn stack(&self, job: Job, to: PathBuf) {
        self.ask(|w| {
            w.stack = Some((job, to));
            stop(w, |k| matches!(k, Kind::Steps | Kind::Full));
        });
    }

    pub fn steps(&self, s: &Steps) {
        self.ask(|w| {
            // What's going on is only stopped if it's now for nothing: a change
            // to a later step can wait for this one.
            let useless = w.at.as_ref().is_some_and(|(old, at)| {
                let upto = |s: &Steps| {
                    let l = s.list();
                    let n = l.iter().position(|x| x.name == *at);
                    n.map(|n| l[..=n].iter().map(|x| x.cmds.clone()).collect::<Vec<_>>())
                };
                upto(old) != upto(s)
            });
            w.steps = Some(s.clone());
            stop(w, |k| k == Kind::Full || (k == Kind::Steps && useless));
        });
    }

    /// Whether full size is wanted.
    pub fn full(&self, on: bool) {
        let mut w = self.0.want.lock().unwrap();
        if w.full != on {
            w.full = on;
            if !on {
                stop(&mut w, |k| k == Kind::Full);
            }
            drop(w);
            self.0.wake.notify_all();
        }
    }

    pub fn export(&self, e: Export) {
        self.ask(|w| w.export = Some(e));
    }

    pub fn cancel(&self) {
        self.ask(|w| {
            w.stack = None;
            w.export = None;
            stop(w, |_| true);
        });
    }

    /// Away from the tab: frees what can be made again.
    pub fn rest(&self) {
        self.ask(|w| {
            w.rest = true;
            w.full = false;
        });
    }

    pub fn view(&self, v: View) {
        self.0.draw.lock().unwrap().view = Some(v);
        self.0.wake_draw.notify_all();
    }
}

fn stop(w: &Want, which: impl Fn(Kind) -> bool) {
    if let Some((k, c)) = &w.now {
        if which(*k) {
            c.stop();
        }
    }
}

struct Worker {
    // Before `me`: the engine counts as closed once `me` is gone, and Siril's folder goes first.
    siril: Option<Siril>,
    me: Arc<Inner>,
    small: Chain,
    full: Chain,
    /// The photo open in Siril's folder, and the steps last asked for and done.
    open: bool,
    steps: Option<Steps>,
    done: Option<Steps>,
    full_done: Option<Steps>,
    settled: Instant,
}

enum Do {
    Install,
    Open(PathBuf),
    Stack(Job, PathBuf),
    Steps,
    Full,
    Export(Export),
    Rest,
}

impl Worker {
    fn new(me: Arc<Inner>) -> Worker {
        Worker { me, siril: None, small: Chain::new("p", true), full: Chain::new("f", false), open: false, steps: None, done: None, full_done: None, settled: Instant::now() }
    }

    fn next(&mut self) -> Option<Do> {
        let me = self.me.clone();
        let mut w = me.want.lock().unwrap();
        loop {
            if w.quit {
                return None;
            }
            if std::mem::take(&mut w.install) {
                return Some(Do::Install);
            }
            if let Some(p) = w.open.take() {
                return Some(Do::Open(p));
            }
            if let Some((j, p)) = w.stack.take() {
                return Some(Do::Stack(j, p));
            }
            if let Some(s) = w.steps.take() {
                self.steps = Some(s);
                self.settled = Instant::now();
            }
            if self.open && self.steps.is_some() && self.steps != self.done {
                return Some(Do::Steps);
            }
            if let Some(e) = w.export.take() {
                if self.open {
                    return Some(Do::Export(e));
                }
            }
            if std::mem::take(&mut w.rest) {
                return Some(Do::Rest);
            }
            let mut wait = Duration::from_secs(3600);
            w.full_done = self.full_done.is_some() && self.steps == self.full_done;
            if self.open && w.full && self.steps != self.full_done {
                // Once the edits have settled: full size takes a while.
                let left = Duration::from_millis(700).saturating_sub(self.settled.elapsed());
                if left.is_zero() {
                    return Some(Do::Full);
                }
                wait = left;
            }
            w = me.wake.wait_timeout(w, wait).unwrap().0;
        }
    }

    fn run(mut self) {
        flightroom_astro::siril::sweep(&setup::work());
        while let Some(d) = self.next() {
            let kind = match &d {
                Do::Install => Kind::Install,
                Do::Open(_) => Kind::Open,
                Do::Stack(..) => Kind::Stack,
                Do::Steps => Kind::Steps,
                Do::Full => Kind::Full,
                Do::Export(_) => Kind::Export,
                Do::Rest => {
                    if let Some(s) = &mut self.siril {
                        s.stop();
                    }
                    self.full_done = None;
                    self.me.draw.lock().unwrap().drop_full = true;
                    self.me.wake_draw.notify_all();
                    continue;
                }
            };
            let cancel = Arc::new(Cancel::default());
            self.me.want.lock().unwrap().now = Some((kind, cancel.clone()));
            let name = match kind {
                Kind::Install => "Downloading Siril",
                Kind::Open => "Opening the photo",
                Kind::Stack => "Getting the photos",
                Kind::Export => "Exporting",
                _ => "",
            };
            self.busy(kind, name, 0.0);
            self.work(d, &cancel);
            {
                let mut w = self.me.want.lock().unwrap();
                w.now = None;
                w.at = None;
            }
            self.me.out.lock().unwrap().busy = None;
            self.me.ctx.request_repaint();
        }
    }

    fn busy(&self, kind: Kind, text: &str, part: f32) {
        busy(&self.me, kind, text, part);
    }

    fn say(&self, e: Event) {
        self.me.out.lock().unwrap().events.push_back(e);
        self.me.ctx.request_repaint();
    }

    fn work(&mut self, d: Do, cancel: &Arc<Cancel>) {
        match d {
            Do::Install => {
                let me = self.me.clone();
                let r = setup::install(&|| cancel.on(), &mut |p, unpacking| busy(&me, Kind::Install, if unpacking { "Unpacking Siril" } else { "Downloading Siril" }, p));
                self.say(match r {
                    Ok(()) => Event::Installed,
                    Err(e) => Event::InstallFailed(e),
                });
            }
            Do::Open(p) => {
                self.open = false;
                (self.steps, self.done, self.full_done) = (None, None, None);
                self.draw(|d| *d = Draw { clear: true, view: d.view.take(), export: d.export.take(), ..Default::default() });
                {
                    let mut o = self.me.out.lock().unwrap();
                    (o.whole, o.part, o.hist, o.error) = (None, None, None, None);
                    o.left_out.clear();
                }
                match self.open_photo(&p, cancel) {
                    Ok(o) => {
                        self.open = true;
                        self.say(Event::Opened { path: p, linear: o.linear, size: [o.w, o.h] });
                    }
                    Err(e) => self.say(Event::OpenFailed(e)),
                }
            }
            Do::Stack(job, to) => {
                // Stacking clears its own files; the open photo's stay.
                let r = self.stack(&job, &to, cancel);
                self.say(match r {
                    Ok((path, used, of)) => Event::Stacked { path, used, of },
                    Err(e) => Event::StackFailed(e),
                });
            }
            Do::Steps => {
                let Some(st) = self.steps.clone() else { return };
                self.me.want.lock().unwrap().at = Some((st.clone(), ""));
                let r = self.chain(Kind::Steps, &st, cancel).and_then(|(f, left)| Ok((Doc::open(&f)?, left)));
                match r {
                    Ok((d, left)) => {
                        self.done = Some(st);
                        self.full_done = None;
                        let mut o = self.me.out.lock().unwrap();
                        o.left_out = left;
                        o.error = None;
                        drop(o);
                        self.draw(|w| {
                            w.small = Some(d);
                            w.full = None;
                            w.drop_full = true;
                        });
                    }
                    Err(e) if e == STOPPED => {}
                    Err(e) => {
                        // Not tried again until something changes.
                        self.done = Some(st);
                        self.me.out.lock().unwrap().error = Some(e);
                    }
                }
            }
            Do::Full => {
                let Some(st) = self.done.clone() else { return };
                match self.full(&st, Kind::Full, cancel) {
                    Ok(d) => {
                        self.full_done = Some(st);
                        self.draw(|w| {
                            w.drop_full = false;
                            w.full = Some(d);
                        });
                    }
                    Err(e) if e == STOPPED => {}
                    Err(e) => {
                        self.full_done = Some(st);
                        self.me.out.lock().unwrap().error = Some(e);
                    }
                }
            }
            Do::Export(e) => {
                let Some(st) = self.done.clone() else { return };
                let ready = self.full_done.as_ref() == Some(&st);
                let d = if ready { Ok(None) } else { self.full(&st, Kind::Export, cancel).map(Some) };
                match d {
                    Ok(d) => {
                        self.full_done = Some(st);
                        self.draw(|w| {
                            if let Some(d) = d {
                                w.drop_full = false;
                                w.full = Some(d);
                            }
                            w.export = Some(e);
                        });
                    }
                    Err(e) => self.say(Event::ExportFailed(e)),
                }
            }
            Do::Rest => {}
        }
    }

    fn draw(&self, f: impl FnOnce(&mut Draw)) {
        f(&mut self.me.draw.lock().unwrap());
        self.me.wake_draw.notify_all();
    }

    fn siril(&mut self) -> Result<&mut Siril, String> {
        if self.siril.is_none() {
            let bin = setup::installed().ok_or("Siril isn't downloaded yet")?;
            std::fs::create_dir_all(setup::work()).map_err(flightroom_astro::siril::disk)?;
            self.siril = Some(Siril::new(bin, &setup::work())?);
        }
        Ok(self.siril.as_mut().unwrap())
    }

    fn open_photo(&mut self, p: &Path, cancel: &Cancel) -> Result<open::Opened, String> {
        // The last photo's files go.
        self.siril = None;
        (self.small, self.full) = (Chain::new("p", true), Chain::new("f", false));
        let me = self.me.clone();
        let s = self.siril()?;
        let o = open::open(s, p, cancel, &mut |x| busy(&me, Kind::Open, "Opening the photo", x))?;
        self.small.shrink = o.w.max(o.h) as f64 / o.w.max(o.h).min(open::SMALL) as f64;
        let plain = Steps { stretch: if o.linear { "auto" } else { "none" }.into(), ..Default::default() };
        let (f, _) = self.small.run(self.siril.as_mut().unwrap(), &plain, cancel, &mut |_, _| {})?;
        let d = Doc::open(&f)?;
        self.draw(|w| w.before = Some(d));
        Ok(o)
    }

    fn stack(&mut self, job: &Job, to: &Path, cancel: &Cancel) -> Result<(PathBuf, usize, usize), String> {
        let me = self.me.clone();
        let s = self.siril()?;
        let m = flightroom_astro::stack::run(s, job, cancel, &mut |name, x| busy(&me, Kind::Stack, name, x));
        // Whatever happened, its working files are of no more use.
        for d in ["lights", "darks", "flats", "biases", "masters", "process"] {
            let _ = std::fs::remove_dir_all(s.dir.join(d));
        }
        let m = m?;
        let dir = to.parent().ok_or("Nowhere to save the stack")?;
        std::fs::create_dir_all(dir).map_err(flightroom_astro::siril::disk)?;
        let to = free_name(to);
        if std::fs::rename(&m.file, &to).is_err() {
            std::fs::copy(&m.file, &to).map_err(flightroom_astro::siril::disk)?;
            let _ = std::fs::remove_file(&m.file);
        }
        Ok((to, m.used, m.of))
    }

    fn full(&mut self, st: &Steps, kind: Kind, cancel: &Cancel) -> Result<Doc, String> {
        // Made again by the small picture if Flightroom forgot it.
        self.full.tone = self.small.found_tone(st);
        let (f, _) = self.chain(kind, st, cancel)?;
        Doc::open(&f)
    }

    fn chain(&mut self, kind: Kind, st: &Steps, cancel: &Cancel) -> Result<(PathBuf, Vec<(&'static str, String)>), String> {
        self.siril()?;
        let me = self.me.clone();
        let c = if kind == Kind::Steps { &mut self.small } else { &mut self.full };
        c.run(self.siril.as_mut().unwrap(), st, cancel, &mut |name, x| {
            if kind == Kind::Steps {
                if let Some(a) = &mut me.want.lock().unwrap().at {
                    a.1 = name;
                }
            }
            let text = match kind {
                Kind::Full => format!("Full-size detail: {}", name.to_lowercase()),
                Kind::Export => format!("Exporting: {}", name.to_lowercase()),
                _ => name.to_string(),
            };
            busy(&me, kind, &text, x);
        })
    }
}

fn busy(me: &Inner, kind: Kind, text: &str, part: f32) {
    let mut o = me.out.lock().unwrap();
    let same = o.busy.as_ref().is_some_and(|b| b.kind == kind && b.text == text && (b.part - part).abs() < 0.004);
    if !same {
        o.busy = Some(Busy { kind, text: text.into(), part });
        me.ctx.request_repaint();
    }
}

/// "Stack.fit", or "Stack 2.fit" when that's taken.
pub fn free_name(p: &Path) -> PathBuf {
    let (stem, ext) = (p.file_stem().unwrap_or_default().to_string_lossy().to_string(), p.extension().unwrap_or_default().to_string_lossy().to_string());
    (1..).map(|n| if n == 1 { p.to_path_buf() } else { p.with_file_name(format!("{stem} {n}.{ext}")) }).find(|p| !p.exists()).unwrap()
}

fn drawer(me: &Inner) {
    let (mut small, mut before, mut full): (Option<Nebula>, Option<Nebula>, Option<Nebula>) = (None, None, None);
    let mut view: Option<View> = None;
    loop {
        let export;
        let mut redraw = false;
        {
            let mut d = me.draw.lock().unwrap();
            loop {
                if d.quit {
                    return;
                }
                if std::mem::take(&mut d.clear) {
                    (small, before, full) = (None, None, None);
                }
                if std::mem::take(&mut d.drop_full) {
                    full = None;
                }
                for (from, to) in [(d.small.take(), &mut small), (d.before.take(), &mut before), (d.full.take(), &mut full)] {
                    if let Some(x) = from {
                        *to = Some(Nebula::new(x));
                        redraw = true;
                    }
                }
                if let Some(v) = d.view.take() {
                    redraw |= view.as_ref() != Some(&v);
                    view = Some(v);
                }
                if redraw || d.export.is_some() {
                    export = d.export.take();
                    break;
                }
                d = me.wake_draw.wait(d).unwrap();
            }
        }
        if let Some(e) = export {
            let r = match &mut full {
                Some(n) => {
                    busy(me, Kind::Export, "Exporting", 0.0);
                    let (w, h, px) = n.full(&e.look, &mut |p| busy(me, Kind::Export, "Exporting", p));
                    flightroom_astro::doc::save(&e.to, w, h, px, e.jpeg)
                }
                None => Err("The photo was closed".into()),
            };
            let mut o = me.out.lock().unwrap();
            if o.busy.as_ref().is_some_and(|b| b.kind == Kind::Export) {
                o.busy = None;
            }
            o.events.push_back(match r {
                Ok(()) => Event::Exported(e.to),
                Err(x) => Event::ExportFailed(x),
            });
            drop(o);
            me.ctx.request_repaint();
        }
        let Some(v) = &view else { continue };
        if !redraw {
            continue;
        }
        let plain = Look::default();
        let (whole, look) = if v.before { (&mut before, &plain) } else { (&mut small, &*v.look) };
        let Some(whole) = whole else { continue };
        me.out.lock().unwrap().drawing = true;
        // Zoomed in: what's on screen first, from full size when it's there.
        let part = v.part.map(|(uv, px)| match (&mut full, v.before) {
            (Some(f), false) => draw(f, look, uv, px),
            _ => draw(whole, look, uv, px),
        });
        if let Some(p) = part {
            me.out.lock().unwrap().part = Some(p);
            me.ctx.request_repaint();
        }
        // A newer view is waiting: the rest of the picture can wait too.
        let newer = me.draw.lock().unwrap().view.is_some();
        if v.part.is_none() || !newer {
            let f = draw(whole, look, [0.0, 0.0, 1.0, 1.0], v.edge);
            let hist = histogram(&f.image);
            let mut o = me.out.lock().unwrap();
            o.whole = Some(f);
            o.hist = Some(hist);
            if v.part.is_none() {
                o.part = None;
            }
        }
        me.out.lock().unwrap().drawing = false;
        me.ctx.request_repaint();
    }
}

/// A part of a picture, sharp enough for `px` pixels across it (or along the whole's long side).
fn draw(n: &mut Nebula, look: &Look, uv: [f32; 4], px: usize) -> Frame {
    let whole = uv == [0.0, 0.0, 1.0, 1.0];
    let (fw, fh) = (n.doc.levels[0].w as f32, n.doc.levels[0].h as f32);
    let edge = if whole { px as f32 } else { px as f32 / (uv[2] - uv[0]).max(1e-4) * fw.max(fh) / fw };
    let l = n.doc.level_for((edge * 0.75) as usize);
    let (w, h) = (n.doc.levels[l].w, n.doc.levels[l].h);
    let lo = |v: f32, n: usize| ((v * n as f32).floor().max(0.0) as usize).min(n - 1);
    let hi = |v: f32, n: usize, lo: usize| ((v * n as f32).ceil() as usize).clamp(lo + 1, n);
    let (x0, y0) = (lo(uv[0], w), lo(uv[1], h));
    let (x1, y1) = (hi(uv[2], w, x0), hi(uv[3], h, y0));
    let rgba = n.rgba(look, l, [x0, y0, x1 - x0, y1 - y0]);
    Frame {
        image: egui::ColorImage::from_rgba_premultiplied([x1 - x0, y1 - y0], &rgba),
        uv: [x0 as f32 / w as f32, y0 as f32 / h as f32, x1 as f32 / w as f32, y1 as f32 / h as f32],
    }
}

fn histogram(i: &egui::ColorImage) -> Box<[[f32; 128]; 3]> {
    let mut n = [[0u32; 128]; 3];
    for p in i.pixels.iter().step_by((i.pixels.len() / 200_000).max(1)) {
        for (c, v) in [p.r(), p.g(), p.b()].into_iter().enumerate() {
            n[c][v as usize / 2] += 1;
        }
    }
    // The tallest bars at the very ends (clipped black, burnt stars) don't set the scale.
    let top = n.iter().flat_map(|c| c[1..127].iter()).max().copied().unwrap_or(1).max(1) as f32;
    Box::new(n.map(|c| c.map(|v| (v as f32 / top).min(1.0).sqrt())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_new_file() {
        let d = std::env::temp_dir().join(format!("fr-astro-name-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("M42.fit");
        assert_eq!(free_name(&p), p);
        std::fs::write(&p, b"").unwrap();
        std::fs::write(d.join("M42 2.fit"), b"").unwrap();
        assert_eq!(free_name(&p), d.join("M42 3.fit"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
