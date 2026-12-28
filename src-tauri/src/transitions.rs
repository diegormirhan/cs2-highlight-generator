//! How one round becomes the next: a straight cut inside a bar of the song, more than that where a part of it begins.
//! `see` looks at the two scenes, `choose` says what suits them, and `Join::graph` is its part of the FFmpeg graph.
//! Each one changes the scene in the middle of the crossfade, which is where the song has the cut: which one it is
//! never moves a kill nor the length of the video.
use crate::config::{err, Res};
use crate::post::{args, command, Clip};
use std::path::Path;
use Kind::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cut,
    Fade,
    Scope,  // the game supplies both the ring and its reticle
    Wide,   // the next scene opens in a wide lens and settles
    Flash,  // what is bright burns out, and its glow goes away over the next scene
    Turn,   // both views turn to the same side: cut where both are only a blur to that side
    Weapon, // the place changes behind my weapon
    Focus,  // a lens loses the focus and finds it in the next scene
}

/// What one side of a change of round has, as its pictures show it.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub room: f64, // seconds from the cut to the closest kill or title
    pub turn: f64, // how much of the picture the view turns by in the quarter of a second beside the cut; to the left below 0
    pub scoped: bool, // it is seen through a scope
    pub gun: bool, // of the first scene: its weapon can be cut out, and the next one has the same in the same place
    pub word: bool, // the text of its last kill is still over it
    pub light: (f64, f64), // the brightness that a third of the picture is above, and that only its lights are
}

/// Less than this is no fast turn: 20 degrees in a quarter of a second.
const TURN: f64 = 0.19;
/// How much wider the lens of `Wide` starts, in the middle of the picture. It leaves the numbers of the game, around it, as they are.
const WIDE: f64 = 0.5;

impl Kind {
    /// Seconds it takes before and after the cut, over each scene.
    fn reach(self) -> (f64, f64) {
        match self {
            Cut | Fade | Weapon => (0.0, 0.0),
            Scope => (0.14, 0.30),
            Wide => (0.0, 0.5),
            Turn => (0.12, 0.16),
            Flash => (0.12, 0.5),
            Focus => (0.2, 0.32),
        }
    }
}

/// `beat`: how marked the song is at the cut (`Music::mark`); none without a song. `used`: the ones before it in the video.
pub fn choose(beat: Option<f64>, out: &Scene, into: &Scene, used: &[Kind]) -> Kind {
    if beat.is_some_and(|b| b < 0.5) { return Cut }
    let last = used.iter().rev().find(|k| **k != Cut);
    let fits = |k: &Kind| {
        let (before, after) = k.reach();
        Some(k) != last && (out.room >= before + 0.2 && into.room >= after + 0.15) && match k {
            Scope => into.scoped,
            Wide => !into.scoped, // the lens must not bend an actual sight
            Turn => out.turn * into.turn > 0.0 && out.turn.abs().min(into.turn.abs()) >= TURN,
            Weapon => out.gun,
            Flash => out.light.1 - out.light.0 >= 15.0, // a flat picture would be all white
            _ => true,
        }
    };
    // First what only these two scenes can have, then the one seen least.
    let any: &[Kind] = if beat.is_some_and(|b| b < 0.8) { &[Focus, Fade] } else { &[Flash, Wide, Focus] };
    // Scope is available only in the preview render.
    [Turn, Weapon].into_iter().find(fits)
        .or_else(|| any.iter().copied().filter(fits).min_by_key(|k| used.iter().filter(|u| *u == k).count()))
        .unwrap_or(Cut)
}

const W: usize = 160;
const H: usize = 90;

/// Small pictures of a clip, 40 a second: Y, then U, then V.
fn pictures(ffmpeg: &Path, path: &Path, from: f64, seconds: f64) -> Vec<Vec<u8>> {
    let a = args!["-v", "error", "-threads:v", 1, "-filter_threads", 2, "-ss", format!("{:.3}", from.max(0.0)), "-t", format!("{seconds:.3}"), "-i", path.display(), "-an",
        "-vf", format!("fps=40,scale={W}:{H}:out_range=tv,format=yuv444p"), "-f", "rawvideo", "-"];
    let all = command(ffmpeg).args(a).output().map(|o| o.stdout).unwrap_or_default(); // without them the scenes just have nothing special
    all.chunks_exact(W * H * 3).map(<[u8]>::to_vec).collect()
}

/// How many pixels the scene goes to the left from `a` to `b`: the ones above the weapon and under the numbers.
fn pan(a: &[u8], b: &[u8]) -> i32 {
    let off = |by: i32| {
        let (mut sum, mut n) = (0u32, 0u32);
        for y in 14..52 {
            for x in (-by).max(0)..(W as i32 - by).min(W as i32) {
                sum += a[y * W + (x + by) as usize].abs_diff(b[y * W + x as usize]) as u32;
                n += 1;
            }
        }
        sum as f64 / n as f64
    };
    let best = (-48..=48).map(|by| (off(by), by)).min_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
    if best.0 < 0.8 * off(0) { best.1 } else { 0 } // a wall with nothing on it, or an explosion, tells nothing
}

/// Black at both sides, where the numbers of the game are not, and light in the middle.
fn scoped(p: &[u8]) -> bool {
    let mean = |xs: std::ops::Range<usize>| (36..54).flat_map(|y| xs.clone().map(move |x| p[y * W + x] as f64)).sum::<f64>() / (18 * xs.len()) as f64;
    let sides = [6..14, W - 14..W - 6];
    let dark = sides.iter().all(|s| (36..54).all(|y| s.clone().all(|x| p[y * W + x] < 45)));
    dark && mean(60..100) > 60.0
}

/// The two sides of the change from `out` to `into`, `cross` seconds of which they share.
pub fn see(ffmpeg: &Path, out: &Clip, into: &Clip, cross: f64) -> (Scene, Scene) {
    let (end, start) = (out.to - cross / 2.0 / out.pace(), into.from + cross / 2.0 / into.pace());
    let (a, b) = (pictures(ffmpeg, &out.path, end - 0.25, 0.25), pictures(ffmpeg, &into.path, start, 0.3));
    let turn = |p: &[Vec<u8>]| p.windows(2).map(|w| pan(&w[0], &w[1])).sum::<i32>() as f64 / W as f64;
    let light = |p: Option<&Vec<u8>>| p.map_or((128.0, 200.0), |p| {
        let mut y = p[..W * H].to_vec();
        y.sort_unstable();
        (y[y.len() * 65 / 100] as f64, y[y.len() * 96 / 100] as f64)
    });
    let same = || {
        let (matte, a, b) = (out.path.with_extension("wet"), a.last()?, b.first()?);
        if out.enemy || into.enemy || into.cine.is_some() || !matte.is_file() { return None }
        let gun = pictures(ffmpeg, &matte, end - 0.05, 0.05).pop()?;
        let on: Vec<usize> = (0..W * H).filter(|i| gun[*i] > 150).collect();
        let far = on.iter().flat_map(|i| (0..3).map(move |p| i + p * W * H)).map(|i| a[i].abs_diff(b[i]) as u32).sum::<u32>();
        Some(on.len() > W * H / 40 && (far as f64) < SAME * (on.len() * 3) as f64)
    };
    let kill = out.kills.last().map_or(0.0, |k| out.shown(*k));
    let next = into.kills.first().map_or(into.length(), |k| into.shown(*k)).min(into.text_at().unwrap_or(f64::MAX));
    let eyes = Scene { room: out.length() - cross / 2.0 - kill, turn: turn(&a), gun: same().unwrap_or(false), word: out.word.as_ref().is_some_and(|w| !w.1.is_empty()), light: light(a.last()), ..Default::default() };
    let there = Scene { room: next - cross / 2.0, turn: turn(&b), scoped: !b.is_empty() && b.iter().all(|p| scoped(p)), light: light(b.first()), ..Default::default() };
    (eyes, there)
}
/// The most the colors under the weapon differ on average, when it is the same one.
const SAME: f64 = 20.0;

/// The picture they are over. In a vertical video the game is only a part of it.
#[derive(Clone, Copy)]
pub struct Shape {
    pub size: (f64, f64),
    pub fps: u32,
    pub game: (f64, f64), // where its middle is and how tall it is
}

/// A change of round. In frames: what comes before the crossfade, the crossfade, and what comes after it.
pub struct Join { pub kind: Kind, pub before: usize, pub cross: usize, pub after: usize, pub scenes: (Scene, Scene) }

impl Join {
    pub fn new(kind: Kind, cross: usize, fps: u32, scenes: (Scene, Scene)) -> Self {
        let (before, after) = kind.reach();
        let frames = |s: f64| ((s * fps as f64).ceil() as usize).saturating_sub(cross / 2);
        Self { kind, before: if before > 0.0 { frames(before) } else { 0 }, cross, after: if after > 0.0 { frames(after) } else { 0 }, scenes }
    }

    /// Joins [a], the last `before + cross` frames of a clip, to [b], the first `cross + after` of the next, into [`out`].
    /// `gun`: the matte of the weapon in [a]. `dir`: where the files FFmpeg reads go; `n` tells them apart.
    pub fn graph(&self, [a, b, out]: [&str; 3], gun: Option<&str>, shape: &Shape, dir: &Path, n: usize) -> Res<String> {
        let Shape { size: (w, h), fps, game: (middle, tall) } = *shape;
        let rate = fps as f64;
        // the cut, in seconds of [a] and of [b]
        let (cut, into) = ((self.before as f64 + self.cross as f64 / 2.0) / rate, self.cross as f64 / 2.0 / rate);
        // Fast, then slowly into place: 1 at `from`, 0 after `long`.
        let settle = |t: &str, from: f64, long: f64, power: f64| format!("pow(1-clip(({t}-{from:.4})/{long},0,1),{power})");
        let rise = |from: f64, long: f64, power: f64| format!("pow(clip((T-{from:.4})/{long},0,1),{power})");
        // The names of FFmpeg's filters cannot change while it runs; `sendcmd` changes what they do at each frame.
        let blur = |name: &str, at: (f64, f64), sigma: &str, up: bool| -> Res<String> {
            let file = dir.join(format!("{name}{n}.txt"));
            let set = |what: &str| format!("[expr] gblur@{name}{n} {what} '{sigma}'");
            std::fs::write(&file, format!("{:.4}-{:.4} {}{};", at.0, at.1, set("sigma"), if up { format!(", {}", set("sigmaV")) } else { String::new() })).map_err(err)?;
            Ok(format!("sendcmd=f={},gblur@{name}{n}=sigma=0.3:sigmaV=0.3:steps=2:enable='between(t,{:.4},{:.4})'", crate::post::fpath(&file), at.0, at.1))
        };
        let (mut left, mut right, mut mixed) = ("null".to_string(), "null".to_string(), "null".to_string());
        let mut frames = 2; // of the dissolve
        match self.kind {
            Cut => {}
            Fade => frames = self.cross,
            Focus => {
                frames = self.cross.min((0.12 * rate) as usize);
                let (from, long) = (cut - 0.2, 0.32);
                left = blur("a", (from, cut + 1.0), &format!("0.1+{}*{}", h / 42.0, rise(from, 0.2, 2.0)), true)?;
                right = blur("b", (0.0, into + long), &format!("0.1+{}*{}", h / 42.0, settle("T", into, long, 2.0)), true)?;
            }
            Wide => {
                // The middle of the game gets smaller, what is around it a little longer, and its edges stay: nothing from outside of the picture is asked for.
                // Where each pixel comes from is worked out in a small picture, as it changes little from one to the next.
                let e = format!("st(0,2*(X+0.5)/W-1);st(1,((Y+0.5)/H*{h}-{middle})*2/{tall});st(2,1-pow(ld(0)/0.98,2)-pow(ld(1)/0.8,2));st(3,{WIDE}*pow(max(ld(2),0),2)*{})", settle("T", into, 0.5, 2.0));
                right = format!("scale={}:{}:flags=bicubic,format=yuv444p[w1{n}];nullsrc=s={}x{}:r={fps}:d={},format=gray16le,split[w2{n}][w3{n}];\
                    [w2{n}]geq=lum='{e};{w}*(1+ld(0)*(1+ld(3)))',scale={w}:{h}:flags=bilinear[w4{n}];[w3{n}]geq=lum='{e};2*{middle}+{tall}*ld(1)*(1+ld(3))',scale={w}:{h}:flags=bilinear[w5{n}];\
                    [w1{n}][w4{n}][w5{n}]remap,setsar=1,format=yuv420p",
                    w * 2.0, h * 2.0, w as usize / 4, h as usize / 4, (self.cross + self.after) as f64 / rate);
            }
            Scope => {
                // Pull focus off the old view and settle on the real sight. Keep its
                // center fixed even when the game sits below the middle of a Short.
                frames = (0.08 * rate).round() as usize;
                let start = (cut - 0.14).max(0.0);
                left = blur("a", (start, cut + 1.0), &format!("0.1+{}*{}", tall / 75.0, rise(start, cut - start, 2.0)), true)?;
                let zoom = format!("(1+0.42*{})", settle(&format!("in/{fps}"), into, 0.30, 2.0));
                let (x, y0, y1) = (format!("W*(0.5-0.5/{zoom})"), format!("{middle}*(1-1/{zoom})"), format!("({middle}+{}/{zoom})", h - middle));
                right = format!("perspective=x0='{x}':y0='{y0}':x1='W-{x}':y1='{y0}':x2='{x}':y2='{y1}':x3='W-{x}':y3='{y1}':interpolation=cubic:eval=frame:enable='lt(t,{:.4})'", into + 0.30);
            }
            Flash => {
                // Only what is the brightest of each scene, by its own light, as a white glow with no outline.
                let glow = |side: &str, (from, top): (f64, f64), shown: &str, much: &str| format!(
                    "scale={}:{}:flags=area,format=yuv420p,split[{side}1{n}][{side}2{n}];[{side}1{n}]lutyuv=y=235:u=128:v=128[{side}3{n}];\
                     [{side}2{n}]format=gray,geq=lum='min(1,max(0,(lum(X,Y)-{from:.1})/{:.1}))*{shown}*{much}*255',gblur=sigma={:.1}[{side}4{n}];[{side}3{n}][{side}4{n}]alphamerge,scale={w}:{h}:flags=bicubic",
                    w as usize / 16 * 2, h as usize / 16 * 2, (top - from).max(12.0) * 1.3, h / 8.0 / 22.0);
                // the text of a kill does not burn: only what is under it
                let shown = if self.scenes.0.word { "clip((Y/H-0.46)*12,0,1)" } else { "1" };
                // the light of the first scene stays a little after it
                let first = glow("fa", self.scenes.0.light, shown, &format!("0.9*if(lt(T,{cut:.4}),{},{})", rise(cut - 0.12, 0.12, 1.5), settle("T", cut, 0.3, 1.5)));
                let next = glow("fb", self.scenes.1.light, "1", &format!("0.9*if(lt(T,{into:.4}),0,{})", settle("T", into, 0.5, 2.0)));
                left = format!("split[fa{n}][fa0{n}];[fa0{n}]tpad=stop_mode=clone:stop_duration=0.3,{first}[fa5{n}];[fa{n}]null");
                right = format!("split[fb{n}][fb0{n}];[fb0{n}]{next},setpts=PTS+{:.6}/TB[fb5{n}];[fb{n}]null", self.before as f64 / rate);
                mixed = format!("null[f1{n}];[f1{n}][fa5{n}]overlay=eof_action=pass:format=yuv420[f2{n}];[f2{n}][fb5{n}]overlay=eof_action=pass:format=yuv420,format=yuv420p");
            }
            Turn => {
                frames = 4;
                let from = cut - 0.12;
                left = blur("a", (from, cut + 1.0), &format!("0.3+{}*{}", w / 40.0, rise(from, 0.12, 2.0)), false)?;
                right = blur("b", (0.0, into + 0.16), &format!("0.3+{}*{}", w / 40.0, settle("T", into, 0.16, 2.0)), false)?;
            }
            Weapon => {
                frames = self.cross.min((0.1 * rate) as usize);
                if let Some(gun) = gun {
                    // it stays a little longer than the place, and gives way to the one of the next scene
                    let gone = (self.before + self.cross) as f64 / rate - 0.12;
                    left = format!("split[g1{n}][g2{n}];[g2{n}][{gun}]alphamerge,fade=t=out:st={gone:.4}:d=0.1:alpha=1[g3{n}];[g1{n}]null");
                    mixed = format!("null[g4{n}];[g4{n}][g3{n}]overlay=eof_action=pass,format=yuv420p");
                }
            }
        }
        let skip = (self.cross - frames.min(self.cross)) / 2; // what each side has that is not seen
        let shared = self.cross - 2 * skip;
        Ok(format!(
            "[{a}]{left},trim=end_frame={},setpts=PTS-STARTPTS,settb=AVTB[l{n}];[{b}]{right},trim=start_frame={skip},setpts=PTS-STARTPTS,settb=AVTB[r{n}];\
             [l{n}][r{n}]xfade=transition=fade:duration={:.6}:offset={:.6},{mixed}[{out}]",
            self.before + self.cross - skip, shared as f64 / rate, (self.before + skip) as f64 / rate
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scenes() -> (Scene, Scene) {
        let s = Scene { room: 1.5, light: (120.0, 200.0), ..Default::default() };
        (s.clone(), s)
    }

    #[test]
    fn the_song_and_the_scenes_choose() {
        let (out, into) = scenes();
        let pick = |beat, out: &Scene, into: &Scene, used: &[Kind]| choose(beat, out, into, used);
        assert_eq!(pick(Some(0.25), &Scene { turn: 0.5, ..out.clone() }, &Scene { turn: 0.5, scoped: true, ..into.clone() }, &[]), Cut);
        assert_eq!(pick(Some(0.5), &out, &into, &[]), Focus);
        assert_eq!(pick(Some(0.8), &out, &into, &[]), Flash);
        // what only these scenes have, but never again right after
        let scope = Scene { scoped: true, ..into.clone() };
        assert_eq!(pick(None, &out, &scope, &[Flash]), Focus);
        assert_eq!(pick(None, &out, &scope, &[Scope, Cut]), Flash);
        let turning = |a, b| pick(None, &Scene { turn: a, ..out.clone() }, &Scene { turn: b, ..into.clone() }, &[Flash]);
        assert_eq!([turning(0.4, 0.3), turning(-0.4, -0.3), turning(0.4, -0.3), turning(0.4, 0.05)], [Turn, Turn, Wide, Wide]);
        assert_eq!(pick(Some(1.0), &Scene { gun: true, ..out.clone() }, &into, &[]), Weapon);
        // a flat picture does not burn, and no effect reaches a kill
        assert_eq!(pick(None, &Scene { light: (180.0, 185.0), ..out.clone() }, &into, &[]), Wide);
        assert_eq!(pick(None, &out, &Scene { room: 0.55, ..scope.clone() }, &[]), Focus);
        assert_eq!(pick(None, &Scene { room: 0.25, ..out.clone() }, &Scene { room: 0.2, ..into.clone() }, &[]), Cut);
        // without a song they take turns, each time the same
        let run = || (0..9).fold(vec![], |mut used, _| { used.push(pick(None, &out, &into, &used)); used });
        assert_eq!(run(), [Flash, Wide, Focus, Flash, Wide, Focus, Flash, Wide, Focus]);
    }

    #[test]
    fn the_pictures_tell_a_turn_and_a_scope() {
        let of = |f: &dyn Fn(i32, i32) -> u8| -> Vec<u8> { (0..3 * W * H).map(|i| f((i % W) as i32, (i / W % H) as i32)).collect() };
        let wall = |by: i32| of(&move |x, y| (((x + by) / 7 * 37 + (x + by) % 7 + y / 9 * 53) % 200) as u8 + 20);
        assert_eq!([pan(&wall(200), &wall(212)), pan(&wall(200), &wall(171)), pan(&wall(200), &wall(200))], [12, -29, 0]);
        assert_eq!(pan(&of(&|_, _| 90), &of(&|_, _| 90)), 0);
        let round = |x: i32, y: i32| ((x - 80) as f64 / 50.0).hypot((y - 45) as f64 / 37.0) < 1.0;
        assert!(scoped(&of(&|x, y| if round(x, y) { 140 } else { 30 })));
        assert!(!scoped(&of(&|_, _| 30)) && !scoped(&wall(0)));
    }
}
