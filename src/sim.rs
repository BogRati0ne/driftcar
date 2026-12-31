//! Поведение машинки. Модель тяжёлого заднеприводного купе:
//! шины дают ограниченную боковую силу, поэтому траектория меняется плавно и широко,
//! а кузов вращается отдельно от траектории и со своей инерцией.
//! Занос идёт по фазам: качок в обратную сторону -> срыв -> долгое удержание -> перекладка или выход.
//! Ни руль, ни кузов не слушаются мгновенно: у поворота траектории и у вращения кузова есть
//! предел ускорения и предел скорости его нарастания, поэтому любое решение исполняется плавно.
//! Все длины в единицах s = половина длины машины.
use crate::audio::Features;
use crate::car3d::{Pose, KY, KZ};
use crate::tyre::{Input, TyreCar, TyreTune};

#[derive(Clone, Copy, Debug)]
pub struct Rect { pub x0: f32, pub y0: f32, pub x1: f32, pub y1: f32 }

pub struct Rng(pub u64);
impl Rng {
    pub fn f(&mut self) -> f32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 40) as f32 / (1u64 << 24) as f32 }
    pub fn r(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * self.f() }
}

fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }
fn lag(dt: f32, tau: f32) -> f32 { 1.0 - (-dt / tau).exp() }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode { Park, Cruise, Feint, Drift, Recover, Chase, Eight, Track, Manual }

/// Порция дыма. Рисуется не кругом, а клочком шумовой текстуры, который растёт и рвётся.
#[derive(Clone, Copy)]
pub struct Smoke {
    pub x: f32, pub y: f32, pub z: f32, vx: f32, vy: f32, vz: f32,
    r0: f32, r1: f32, pub age: f32, pub life: f32, pub rot: f32, vr: f32, pub tex: usize, pub dens: f32,
    grown: f32, // расширяется клуб и в кармане, даже пока там не редеет
    tie: f32, tied: f32, wheel: usize, turn: f32, // ещё столько секунд кружит вокруг колеса (из скольки), какого и где сейчас
    cling: f32, // насколько легко карман за машиной увлекает этот клуб
}
impl Smoke {
    pub fn radius(&self) -> f32 { let u = (self.grown / self.life).min(1.0); self.r0 + (self.r1 - self.r0) * (1.0 - (1.0 - u).powf(3.0)) }
    /// Плотность: быстро набирается, потом расплывается вместе с объёмом.
    pub fn density(&self) -> f32 {
        let u = self.age / self.life;
        self.dens * (self.age / 0.035).min(1.0) * (1.0 - u).powf(1.25) * (self.r1 / self.radius()).powf(0.55)
    }
}

/// Воздух за машиной. Дым рождается там, где задние колёса буксуют, и остаётся на этом месте: за машиной его тянет
/// совсем слегка. В заносе борт, которым машина идёт вперёд, чистый, его обдувает; дым узким плотным языком сходит
/// с кормы у другого борта и распушается уже позади широким шлейфом.
#[derive(Clone, Copy, Default)]
struct Wake {
    spin: f32, heat: f32,          // колёса крутятся быстрее дороги (полудлин в секунду) и нагрев резины 0..1
    hold: f32,                     // держит ли карман дым, 0..1
    at: [f32; 2], v: [f32; 2],     // начало кармана у заднего бампера и его скорость
    ax: [f32; 2], wide: f32, long: f32, yaw: f32, // куда он вытянут, полуширина и длина в полудлинах, вращение вместе с машиной
    lee: f32, open: f32,           // борт, за которым в заносе затишье (-1..1), и насколько занос уже раскачался
    fresh: bool,
}
impl Wake {
    /// Скорость воздуха в точке и доля, с которой он увлекает дым (0 = обычный воздух).
    fn air(&self, x: f32, y: f32, s: f32) -> ([f32; 2], f32) {
        let (dx, dy) = ((x - self.at[0]) / s, (y - self.at[1]) / s);
        let (q, n) = (dx * self.ax[0] + dy * self.ax[1], dy * self.ax[0] - dx * self.ax[1]);
        if q < -1.4 || q > self.long + 9.0 || n.abs() > self.wide + 3.0 { return ([0.0; 2], 0.0); }
        let edge = |d: f32, soft: f32| { let t = (1.0 - d / soft).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) };
        let side = edge((n.abs() - self.wide).max(0.0), 0.55);
        let near = side * edge((q - self.long).max(0.0), 0.8) * edge((-0.55 - q).max(0.0), 0.7) * self.hold;
        // дальше кармана воздух ещё тянется за машиной, всё слабее: по нему дым вытягивается в шлейф
        let u = self.v[0].hypot(self.v[1]) / s;
        let spread = self.wide * 0.9 + 0.10 * q.max(0.0);
        let far = if q > 0.0 { 0.12 * (-(q - self.long).max(0.0) / 4.2).exp() * (-(n / spread).powi(2)).exp() * (u / 3.0).min(1.0) } else { 0.0 };
        let k = near.max(far);
        if k < 0.01 { return ([0.0; 2], 0.0); }
        // два вихря: сила от скорости потока и от струи с колёс
        let turn = (0.35 * u + 0.22 * self.spin).min(3.2) * if q > 0.0 { near } else { 0.0 };
        let (a, b) = (std::f32::consts::PI / self.long, std::f32::consts::PI / self.wide);
        let (qa, nb) = ((q.clamp(0.0, self.long) * a).sin_cos(), (n.clamp(-self.wide, self.wide) * b).sin_cos());
        let (uq, un) = (-turn * qa.0 * nb.1, turn * (a / b) * qa.1 * nb.0);
        // карман поворачивает вместе с кузовом, иначе в заносе дым вынесло бы из него наружу
        let r = self.yaw * if k > 0.0 { near / k } else { 0.0 };
        ([self.v[0] - r * dy * s + (uq * self.ax[0] - un * self.ax[1]) * s, self.v[1] + r * dx * s + (uq * self.ax[1] + un * self.ax[0]) * s], k)
    }
}

/// Вспышка из выхлопа. Вылетает из трубы и дальше живёт сама по себе, к машине не привязана.
#[derive(Clone, Copy)]
pub struct Flame { pub x: f32, pub y: f32, pub th: f32, vx: f32, vy: f32, pub age: f32, pub life: f32, pub power: f32, pub seed: f32 }

/// Ручки из окна настроек, 1.0 = как задумано.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    pub speed: f32, pub drift: f32, pub weight: f32,
    pub smoke: f32, pub smoke_dens: f32, pub smoke_life: f32,
    pub fire: f32, pub fire_rate: f32,
}
impl Default for Tune { fn default() -> Self { Tune { speed: 1.0, drift: 1.0, weight: 1.0, smoke: 1.0, smoke_dens: 1.0, smoke_life: 1.0, fire: 1.0, fire_rate: 1.0 } } }

#[derive(Clone, Copy)]
pub struct Spark { pub x: f32, pub y: f32, pub px: f32, pub py: f32, vx: f32, vy: f32, pub age: f32, pub life: f32 }

/// Отрезок следа шин в экранных координатах.
pub struct Skid { pub a: [f32; 2], pub b: [f32; 2], pub w: f32, pub strength: f32 }

/// Руки на руле: газ и тормоз 0..1, руль -1..1 (плюс = вправо), ручник. Руль подавать без сглаживания, плавно его крутит сама модель.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hands { pub gas: f32, pub brake: f32, pub steer: f32, pub hand: bool,
    /// Мышка: где рука относительно середины машины, в полудлинах, x вправо, y вниз. None — мышкой не тянут.
    pub drag: Option<[f32; 2]> }

/// Место в строю: где быть, куда смотреть и как быстро ехать.
#[derive(Clone, Copy, Debug)]
pub struct Track { pub x: f32, pub y: f32, pub phi: f32, pub v: f32, pub omega: f32, pub beta: f32,
    pub bend: f32, pub yaw: f32, pub turn: f32, pub acc: f32, // как там меняется поворот траектории, скорость вращения кузова и её изменение, разгон
}

pub struct Sim {
    feel: Option<TyreCar>, // шины машины, которую ведёт человек
    pub letgo: bool, // руль уже отпустили, но машина ещё катится назад
    pub hands: Option<Hands>, was_gas: f32, scrape: f32, rub: (f32, f32), // ведёт человек; доворот вдоль стены
    pub track: Option<Track>, pub locked: f32, // 1 = стоит на своём месте в строю
    pub rail: Option<Track>, railed: Option<[f32; 3]>, // ведут точно по линии; что осталось от прежнего хода, угла и скорости
    pub dodge: (f32, f32),                     // уклонение: добавка к рулю и множитель скорости
    pub zones: Vec<([f32; 2], f32)>,           // круги соседей
    pub ghost: bool, pub mute: bool, pub fired: Vec<f32>, pub smoke_cap: f32,
    pub pad: f32, pub min_r: f32, pub carousel: bool, pub tight: f32,
    flip: f32,
    pub trail: Vec<[f32; 2]>, pub tail: Vec<f32>, // путь позади через каждые 0,5 полудлины и места машин на нём
    pub scale: f32,
    pub ky: f32, pub kz: f32,   // наклон камеры: (1, 0) — строго сверху
    pub rects: Vec<Rect>,
    pub x: f32, pub y: f32,     // y в координатах земли (экран / ky)
    pub phi: f32, pub v: f32, omega: f32, // траектория
    pub beta: f32, yaw: f32,    // угол заноса и скорость вращения кузова
    bend: f32, turn: f32, pull: f32, // ускорения: поворота траектории, вращения кузова, хода
    pub near: f32, evade: (f32, f32), bass: f32, pub shove: [f32; 2], pub cap: f32, // сглаженные: близость к месту, уклонение, бас, расталкивание; потолок скорости для ведущего
    pub mode: Mode, timer: f32, in_mode: f32,
    dir: f32, center: [f32; 2], radius: f32, angle: f32, dizzy: f32, enter: f32, careful: bool, // careful: не резать собственный хвост
    target: [f32; 2],
    cursor_in: Option<[f32; 2]>, cur: Option<[f32; 2]>, cur_v: [f32; 2], still: f32, slide: f32, anchor: [f32; 2], home_c: [f32; 2], roam: [f32; 2], roam_t: f32,
    roll: f32, roll_v: f32, pitch: f32, pitch_v: f32, steer: f32, spin: f32, brake: f32, lights: f32, kick: f32,
    beats: u32, drops: u32, emit: f32, since_pop: f32, pops: Vec<(f32, f32)>,
    last_wheels: Option<[[f32; 2]; 4]>, last_heading: f32,
    wake: Wake,
    pub smoke: Vec<Smoke>, pub flames: Vec<Flame>, pub sparks: Vec<Spark>, pub skids: Vec<Skid>,
    pub tune: Tune,
    pub exhaust: f32, // где срез трубы (доля половины длины)
    pub rng: Rng, pub time: f32,
}

impl Sim {
    pub fn new(rects: Vec<Rect>, scale: f32, top_view: bool, seed: u64) -> Self {
        let r = rects[0];
        let (ky, kz) = if top_view { (1.0, 0.0) } else { (KY, KZ) };
        Sim {
            feel: None, letgo: false, hands: None, was_gas: 0.0, scrape: 0.0, rub: (0.0, 0.0), track: None, locked: 0.0, rail: None, railed: None, dodge: (0.0, 1.0), zones: vec![], ghost: false, mute: false, fired: vec![], smoke_cap: 260.0, pad: 0.0, min_r: 0.0, carousel: false, tight: 1.0, flip: 1.0, trail: vec![], tail: vec![],
            scale, ky, kz, rects, x: (r.x0 + r.x1) / 2.0, y: (r.y0 + r.y1) / 2.0 / ky, phi: 0.45, v: 0.0, omega: 0.0,
            beta: 0.0, yaw: 0.0, bend: 0.0, turn: 0.0, pull: 0.0, near: 0.0, evade: (0.0, 1.0), bass: 0.0, shove: [0.0; 2], cap: f32::MAX, mode: Mode::Park, timer: 0.0, in_mode: 0.0, dir: 1.0, center: [0.0; 2], radius: 1.0, angle: 0.8, dizzy: 0.0, enter: 0.0, careful: false,
            target: [0.0; 2], cursor_in: None, cur: None, cur_v: [0.0; 2], still: 0.0, slide: 0.0, anchor: [0.0; 2], home_c: [0.0; 2], roam: [0.0; 2], roam_t: 0.0, roll: 0.0, roll_v: 0.0, pitch: 0.0, pitch_v: 0.0, steer: 0.0, spin: 0.0, brake: 0.0, lights: 0.0, kick: 0.0,
            beats: 0, drops: 0, emit: 0.0, since_pop: 1.0, pops: vec![], last_wheels: None, last_heading: 0.45,
            wake: Wake::default(), smoke: vec![], flames: vec![], sparks: vec![], skids: vec![], tune: Tune::default(), exhaust: 1.0, rng: Rng(seed | 1), time: 0.0,
        }
    }

    pub fn set_view(&mut self, scale: f32, top_view: bool) {
        let sy = self.y * self.ky;
        let (ky, kz) = if top_view { (1.0, 0.0) } else { (KY, KZ) };
        if (self.scale, self.ky) == (scale, ky) { return; }
        self.v *= scale / self.scale; self.pull = 0.0; self.shove = [0.0; 2];
        self.scale = scale; self.ky = ky; self.kz = kz; self.y = sy / ky;
        self.smoke.clear(); self.sparks.clear(); self.last_wheels = None; self.cur = None;
        if self.mode != Mode::Park { self.cruise(); }
    }

    /// true, если машина оказалась вне экранов и её переставили в середину.
    pub fn set_screen(&mut self, rects: Vec<Rect>, shift: [f32; 2]) -> bool {
        self.rects = rects; self.last_wheels = None; self.cur = None;
        self.x += shift[0]; self.y += shift[1] / self.ky;
        self.smoke.clear(); self.sparks.clear(); self.flames.clear(); self.skids.clear();
        let lost = !self.on_screen(self.x, self.y * self.ky);
        if lost {
            let r = self.rects[0];
            self.x = (r.x0 + r.x1) / 2.0; self.y = (r.y0 + r.y1) / 2.0 / self.ky;
        }
        if self.mode != Mode::Park { self.cruise(); }
        lost
    }

    fn on_screen(&self, x: f32, sy: f32) -> bool { self.rects.iter().any(|r| x >= r.x0 && x <= r.x1 && sy >= r.y0 && sy <= r.y1) }
    /// Круг радиуса m целиком на экране.
    fn fits(&self, x: f32, y: f32, m: f32) -> bool {
        let q = m * std::f32::consts::FRAC_1_SQRT_2;
        [(m, 0.0), (-m, 0.0), (0.0, m), (0.0, -m), (q, q), (-q, q), (q, -q), (-q, -q)].iter().all(|(a, b)| self.on_screen(x + a, (y + b) * self.ky))
    }
    fn home(&self) -> Rect {
        let sy = self.y * self.ky;
        let d = |r: &Rect| (self.x.clamp(r.x0, r.x1) - self.x).powi(2) + (sy.clamp(r.y0, r.y1) - sy).powi(2);
        *self.rects.iter().min_by(|a, b| d(a).total_cmp(&d(b))).unwrap()
    }
    fn set(&mut self, m: Mode, t: f32) { self.mode = m; self.timer = t; self.in_mode = 0.0; }

    fn cruise(&mut self) {
        let mut r = self.home();
        if self.rects.len() > 1 && self.rng.f() < 0.3 { let i = (self.rng.f() * self.rects.len() as f32) as usize; r = self.rects[i.min(self.rects.len() - 1)]; }
        let m = (self.scale * 2.4 + self.pad).min((r.x1 - r.x0) * 0.42).min((r.y1 - r.y0) * 0.42);
        for _ in 0..8 {
            self.target = [self.rng.r(r.x0 + m, r.x1 - m), self.rng.r(r.y0 + m, r.y1 - m) / self.ky];
            if (self.target[0] - self.x).hypot(self.target[1] - self.y) > (r.x1 - r.x0) * 0.3 { break; }
        }
        let t = self.rng.r(4.0, 7.0);
        self.set(Mode::Cruise, t);
    }

    fn lateral(&self, i: f32) -> f32 { (6.2 + 3.8 * i) * self.tune.weight.powf(-0.5) } // предел боковой силы, s/с²

    /// Подобрать дугу, которая начинается отсюда и целиком помещается на экране.
    fn plan(&mut self, dirs: &[f32], tight: bool, i: f32) -> bool {
        let s = self.scale;
        // цель блуждания: дуги выбираются так, чтобы понемногу объезжать весь экран
        if self.roam_t <= 0.0 || (self.roam[0] - self.x).hypot(self.roam[1] - self.y) < s * 4.0 {
            let m = if self.rects.len() > 1 && self.rng.f() < 0.3 { let k = (self.rng.f() * self.rects.len() as f32) as usize; self.rects[k.min(self.rects.len() - 1)] } else { self.home() };
            self.roam = [self.rng.r(m.x0, m.x1), self.rng.r(m.y0, m.y1) / self.ky];
            self.roam_t = 14.0;
        }
        for d in dirs.iter().copied() {
            let mut best: Option<(f32, f32, [f32; 2], f32)> = None;
            for n in 0..10 {
                let r = if tight { self.rng.r(2.1, 2.7) } else if self.rng.f() < 0.3 { self.rng.r(2.4, 3.3) } else { self.rng.r(3.4, 7.0) };
                let r = if self.carousel { self.rng.r(3.0, 5.2) } else { r };
                let r = (r * self.tight * if n > 5 { 0.65 } else { 1.0 }).max(2.3).max(self.min_r) * s;
                let Some((c, t, line)) = self.entry(d, r, i) else { continue };
                if !self.fits(c[0], c[1], r + s * 1.1 + self.pad) { continue; }
                let hits = self.crossing(&line, c, d, r);
                if self.careful && hits > 0.0 { continue; }
                let far = ((c[0] - self.roam[0]).hypot(c[1] - self.roam[1]) - r).abs() + self.rng.r(0.0, 3.0) * s
                    + self.zones.iter().map(|(z, zr)| { let d = (c[0] - z[0]).hypot(c[1] - z[1]); // насколько дорожки пересекаются
                        let clash = (r + zr + s * 2.8 - d).min(d - (r - zr).abs() + s * 2.8).max(0.0); clash * 2.5 }).sum::<f32>()
                    + hits * s * 5.0;
                if best.map_or(true, |b| far < b.0) { best = Some((far, r, c, t)); }
            }
            // ровно отсюда круг не помещается: берём ближайший, который помещается, и выруливаем на него
            let near = || {
                let m = self.home();
                let edge = s * 1.1 + self.pad;
                let (w, h) = (m.x1 - m.x0, (m.y1 - m.y0) / self.ky);
                let r = (w.min(h) / 2.0 - edge).min(s * 3.0).max(0.0);
                if r < s * self.min_r.max(2.0) * 0.95 { return None; }
                let k = self.v * 0.5;
                let c = [self.x + self.phi.cos() * k - self.phi.sin() * d * r, self.y + self.phi.sin() * k + self.phi.cos() * d * r];
                let q = [c[0].clamp(m.x0 + r + edge, (m.x1 - r - edge).max(m.x0 + r + edge)), c[1].clamp(m.y0 / self.ky + r + edge, (m.y1 / self.ky - r - edge).max(m.y0 / self.ky + r + edge))];
                ((q[0] - c[0]).hypot(q[1] - c[1]) < s * 2.5).then_some((0.0, r, q, 0.9))
            };
            let Some((_, r, c, enter)) = best.or_else(|| if self.careful { None } else { near() }) else { continue };
            self.dir = d; self.center = c; self.radius = r; self.enter = enter;
            let u = ((r / s - 2.2) / 4.0).clamp(0.0, 1.0);
            self.angle = 1.08 - 0.36 * u + self.rng.r(-0.07, 0.07); // узкий круг — больше угол
            let v = self.drift_speed(i);
            let laps = if tight { self.rng.r(2.0, 3.2) } else { self.rng.r(1.5, 2.4) * (1.0 - u) + self.rng.r(0.75, 1.3) * u };
            let laps = if self.carousel { self.rng.r(1.8, 3.0) } else { laps };
            let t = laps * std::f32::consts::TAU * r / v + enter * 0.6;
            self.set(Mode::Drift, t);
            return true;
        }
        false
    }

    /// Как быстро машина слушается руля и как быстро может меняться поворот траектории.
    fn helm(&self) -> (f32, f32) { let w = self.tune.weight.sqrt(); (if self.mode == Mode::Track { 11.0 } else { 6.0 } / w, 3.8 / w) }

    /// Перекладка не мгновенная: проезжаем её в уме и узнаём, куда ляжет новая дуга и за сколько секунд машина на неё выйдет.
    fn entry(&self, d: f32, r: f32, i: f32) -> Option<([f32; 2], f32, Vec<[f32; 2]>)> {
        let s = self.scale;
        let (k, lim) = self.helm();
        let (mut x, mut y, mut phi, mut v, mut w, mut b) = (self.x, self.y, self.phi, self.v.max(s * 1.5), self.omega, self.bend);
        let goal = (self.lateral(i) * r / s).sqrt() * 0.86 * s * self.tune.speed;
        let (dt, mut t, mut l, mut line) = (1.0 / 60.0, 0.0f32, 0.0f32, vec![]);
        while t < 2.5 {
            let want = d * v / r;
            if (want - w).abs() < 0.12 && t > 0.05 { break; }
            b += (((want - w) * k / 2.0).clamp(-lim, lim) - b) * lag(dt, 0.5 / k);
            w += b * dt; phi += w * dt; v += (goal - v) * lag(dt, 0.8);
            x += phi.cos() * v * dt; y += phi.sin() * v * dt; t += dt; l += v * dt / s;
            if l * 2.0 > line.len() as f32 { line.push([x, y]); }
            if (t * 60.0) as u32 % 6 == 0 && !self.fits(x, y, s * 0.8 + self.pad) { return None; }
        }
        Some(([x - phi.sin() * d * r, y + phi.cos() * d * r], t, line))
    }

    /// Сколько раз новая дуга пройдёт сквозь собственную колонну. Считаем вперёд: где будет ведущий и где в этот миг хвост.
    fn crossing(&self, line: &[[f32; 2]], c: [f32; 2], d: f32, r: f32) -> f32 {
        let s = self.scale;
        if self.tail.is_empty() { return 0.0; }
        let from = line.last().copied().unwrap_or([self.x, self.y]);
        let a0 = (from[1] - c[1]).atan2(from[0] - c[0]);
        let (mut hits, mut k) = (0.0, 4usize);
        // сначала сама перекладка, потом круг; точки через каждые полдлины s
        while (k as f32) < line.len() as f32 + std::f32::consts::TAU * r / s * 2.0 {
            let l = k as f32 * 0.5;
            let p = line.get(k).copied().unwrap_or_else(|| { let a = a0 + d * (k + 1 - line.len()) as f32 * 0.5 * s / r; [c[0] + r * a.cos(), c[1] + r * a.sin()] });
            for b in &self.tail {
                if *b <= l { continue; }
                if let Some(q) = self.trail.get(((b - l) * 2.0) as usize) { if (p[0] - q[0]).hypot(p[1] - q[1]) < s * 2.1 { hits += 1.0; } }
            }
            k += 1;
        }
        hits
    }

    fn drift_speed(&self, i: f32) -> f32 { (self.lateral(i) * self.radius / self.scale).sqrt() * 0.90 * self.scale * self.tune.speed }

    fn start_drift(&mut self) {
        self.dir = if self.rng.f() < 0.5 { 1.0 } else { -1.0 };
        let t = self.rng.r(0.62, 0.82) * self.tune.weight.powf(0.35);
        self.set(Mode::Feint, t);
    }

    /// Режим слежения: положение курсора на экране или None.
    pub fn set_cursor(&mut self, c: Option<[f32; 2]>) { self.cursor_in = c; }

    /// Середина восьмёрки: курсор, сдвинутый от края настолько, чтобы фигура поместилась.
    fn eight_center(&self, c: [f32; 2], axis: [f32; 2], r: f32) -> [f32; 2] {
        let sy = c[1] * self.ky;
        let d = |m: &Rect| (c[0].clamp(m.x0, m.x1) - c[0]).powi(2) + (sy.clamp(m.y0, m.y1) - sy).powi(2);
        let m = *self.rects.iter().min_by(|a, b| d(a).total_cmp(&d(b))).unwrap();
        let g = self.scale * 0.95 + self.pad;
        let fit = |v: f32, a: f32, b: f32, k: f32| { let e = r + r * k.abs() + g; if e * 2.0 >= b - a { (a + b) / 2.0 } else { v.clamp(a + e, b - e) } };
        [fit(c[0], m.x0, m.x1, axis[0]), fit(c[1], m.y0 / self.ky, m.y1 / self.ky, axis[1])]
    }

    fn follow(&mut self, dt: f32, silent: bool) {
        let s = self.scale;
        let Some(c) = self.cursor_in else { return };
        let c = [c[0], c[1] / self.ky];
        let last = self.cur.replace(c).unwrap_or(c);
        for k in 0..2 { self.cur_v[k] += ((c[k] - last[k]) / dt.max(1e-3) - self.cur_v[k]) * lag(dt, 0.16); }
        let speed = self.cur_v[0].hypot(self.cur_v[1]);
        if speed < s * 0.5 { self.still += dt } else { self.still = 0.0 }
        // музыки нет и мышь давно не трогали: паркуемся
        if silent && self.still > 30.0 { if self.mode != Mode::Park { self.set(Mode::Park, 0.0); } return; }
        if !matches!(self.mode, Mode::Chase | Mode::Eight) { self.set(Mode::Chase, 0.0); self.slide = 0.0; }

        if self.mode == Mode::Eight {
            let moved = (c[0] - self.target[0]).hypot(c[1] - self.target[1]);
            if moved > s * 1.3 { self.slide = self.dir; self.set(Mode::Chase, 0.0); }
            else {
                // круг пройден почти до середины — перекладка на второй. Начинаем заранее: масса
                let a = |p: [f32; 2]| (p[1] - self.center[1]).atan2(p[0] - self.center[0]);
                let left = (self.dir * (a(self.anchor) - a([self.x, self.y]))).rem_euclid(std::f32::consts::TAU);
                let lap = std::f32::consts::TAU * self.radius / self.v.max(s);
                if self.in_mode > lap * 0.45 && left * self.radius / self.v.max(s) < 0.42 * self.tune.weight.sqrt() {
                    for k in 0..2 { self.home_c[k] = 2.0 * self.anchor[k] - self.home_c[k]; }
                    self.dir = -self.dir;
                    (self.center, self.enter) = self.entry(self.dir, self.radius, 0.7).map_or((self.home_c, 0.8), |e| (e.0, e.1));
                    self.set(Mode::Eight, 0.0);
                    self.pops.push((0.05, 0.85)); // сброс газа в перекладке
                }
            }
        }
        // после перекладки круг лежит там, куда машина вышла, и понемногу сползает на своё место
        if self.mode == Mode::Eight { for k in 0..2 { self.center[k] += (self.home_c[k] - self.center[k]) * lag(dt, 1.2); } }
        if self.mode == Mode::Chase && self.still > 0.30 {
            let d = if self.slide.abs() > 0.2 { self.slide.signum() } else if self.rng.f() < 0.5 { 1.0 } else { -1.0 };
            let m = self.home();
            let r = (s * self.min_r.max(2.9)).min((m.x1 - m.x0) / 4.0 - s * 0.5).min((m.y1 - m.y0) / self.ky / 2.0 - s).max(s * 1.6);
            let axis = [-self.phi.sin(), self.phi.cos()];
            let q = self.eight_center(c, axis, r);
            let dist = (q[0] - self.x).hypot(q[1] - self.y);
            let to = wrap((q[1] - self.y).atan2(q[0] - self.x) - self.phi);
            // поймали середину: ставим первый круг
            if dist < s * 0.9 + self.v * 0.12 || (dist < s * 2.2 && to.abs() > 1.2) {
                self.anchor = q; self.target = c; self.radius = r; self.dir = d; self.angle = 1.0;
                self.center = [q[0] + axis[0] * r * d, q[1] + axis[1] * r * d];
                self.home_c = self.center; self.enter = 0.8;
                self.set(Mode::Eight, 0.0);
            } else { self.target = q; return; }
        }
        if self.mode == Mode::Chase { self.target = [c[0] + self.cur_v[0] * 0.25, c[1] + self.cur_v[1] * 0.25]; }
    }

    pub fn step(&mut self, dt: f32, f: &Features) {
        self.time += dt;
        let s = self.scale;
        let following = self.cursor_in.is_some();
        // за курсором машина едет и без музыки, музыка добавляет злости
        let i = if following { 0.45 + 0.55 * f.intensity } else { f.intensity };
        let beat = f.beats != self.beats; self.beats = f.beats;
        let drop = f.drops != self.drops; self.drops = f.drops;
        self.timer -= dt; self.in_mode += dt; self.since_pop += dt; self.dizzy -= dt; self.roam_t -= dt;

        if self.letgo && self.v >= 0.0 { self.release(); }
        if let Some(h) = self.hands { return self.manual(dt, i, h); }

        // --- решения водителя ---
        if self.track.is_some() { if self.mode != Mode::Track { self.set(Mode::Track, 0.0); self.locked = 0.0; } }
        else if following { self.follow(dt, f.silent); }
        else if f.silent { if self.mode != Mode::Park { self.set(Mode::Park, 0.0); } }
        else {
            match self.mode {
                Mode::Park => self.cruise(),
                Mode::Cruise => {
                    let near = (self.target[0] - self.x).hypot(self.target[1] - self.y) < s * 2.2;
                    if i > 0.46 && self.v > s * 2.0 && self.dizzy <= 0.0 { self.start_drift(); }
                    else if near || self.timer <= 0.0 { self.cruise(); }
                }
                Mode::Feint => if self.timer <= 0.0 {
                    let d = self.dir;
                    if !self.plan(&[d, d, -d], false, i) {
                        // места нет: едем к середине экрана и пробуем снова
                        self.cruise(); let r = self.home();
                        self.target = [(r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0 / self.ky];
                        self.dizzy = 0.9;
                    }
                },
                Mode::Drift => {
                    let g = wrap((self.roam[1] - self.y).atan2(self.roam[0] - self.x) - self.phi);
                    let swap = (beat && self.in_mode > 2.6 && self.rng.f() < 0.08) || (self.timer < 1.6 && self.in_mode > 2.2 && g.abs() < 0.25);
                    if i < 0.34 { self.cruise(); }
                    else if drop { let d = self.dir; self.careful = true; self.plan(&[d], true, i); self.careful = false; }
                    else if self.timer <= 0.0 || swap {
                        let d = self.dir;
                        // чаще перекладка в другую сторону, иначе новая дуга туда же, иначе выход
                        let d = if self.rng.f() < 0.8 { -d } else { d };
                        self.careful = !self.tail.is_empty();
                        let mut ok = self.careful && (self.plan(&[d], false, i) || self.plan(&[-d], false, i));
                        self.careful = false;
                        // пока любая новая дуга режет хвост колонны, остаёмся на этой
                        if !ok && !self.tail.is_empty() && self.in_mode < 25.0 { self.timer = 0.3; ok = true; }
                        let ok = ok || self.plan(&[d], false, i) || self.plan(&[-d], false, i);
                        if !ok { self.cruise(); self.dizzy = 0.8; }
                    }
                }
                Mode::Recover => if self.fits(self.x, self.y, s * 1.7 + self.pad) || self.timer <= 0.0 { self.cruise(); },
                Mode::Chase | Mode::Eight | Mode::Track | Mode::Manual => { self.cur = None; self.cruise(); }
            }
            let ahead = if self.mode == Mode::Drift { 0.0 } else { self.v * 0.5 }; // тяжёлой машине край виден заранее
            if self.mode != Mode::Recover && !self.fits(self.x + self.phi.cos() * ahead, self.y + self.phi.sin() * ahead, s * if self.mode == Mode::Drift { 0.72 } else { 1.0 } + self.pad) && {
                let r = self.home(); // едем наружу?
                let (cx, cy) = ((r.x0 + r.x1) / 2.0 - self.x, (r.y0 + r.y1) / 2.0 / self.ky - self.y);
                self.phi.cos() * cx + self.phi.sin() * cy < 0.0 || self.mode != Mode::Drift
            } {
                let r = self.home();
                self.target = [(r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0 / self.ky];
                self.set(Mode::Recover, 2.4);
            }
        }

        // --- куда рулим и с какой скоростью ---
        self.kick = (self.kick - dt * 1.4).max(0.0);
        if drop { self.kick = 1.0; }
        let mut to = wrap((self.target[1] - self.y).atan2(self.target[0] - self.x) - self.phi);
        // цель позади: продолжаем поворачивать туда же, куда уже поворачиваем, а не мечемся
        if to.abs() > 2.0 && to * self.omega < 0.0 && self.omega.abs() > 0.25 { to += std::f32::consts::TAU * self.omega.signum(); }
        let tn = self.tune;
        let heavy = tn.weight.sqrt();
        self.bass += (f.bass - self.bass) * lag(dt, 0.30);
        let mut alat = self.lateral(i) * 0.62 * tn.speed.max(1.0);
        let (mut vt, want, bt);
        // чего ждать от своего места в строю: скорость вращения кузова, её изменение, изменение поворота
        let (mut ahead, mut hint) = ((0.0, 0.0, 0.0), 0.0);
        match self.mode {
            Mode::Park | Mode::Manual => { vt = 0.0; want = 0.0; bt = 0.0; }
            Mode::Cruise => {
                vt = s * (1.1 + 6.0 * i) * tn.speed;
                if to.abs() > 0.9 { vt = vt.min(s * 3.2); }
                want = (to * 1.4).clamp(-1.7, 1.7); bt = self.omega * 0.07;
            }
            Mode::Recover => { vt = s * 2.6; want = if self.ghost { let k = self.v / (s * 1.8); (to * 2.4).clamp(-k, k) } else { (to * 2.4).clamp(-2.4, 2.4) }; bt = self.omega * 0.05; alat = 10.0; }
            Mode::Feint => { vt = s * (3.0 + 2.5 * i); want = -self.dir * 1.0; bt = -self.dir * 0.26; }
            Mode::Chase => {
                let d = (self.target[0] - self.x).hypot(self.target[1] - self.y);
                vt = (d * 1.4 + 0.5 * self.cur_v[0].hypot(self.cur_v[1])).clamp(s * 2.0, s * (7.4 + 4.6 * i) * tn.speed.max(0.4));
                if to.abs() > 0.8 { vt = vt.min(s * 5.0); }
                let k = if self.ghost { (self.v / (s * (self.min_r * 0.92).max(1.8))).min(2.3) } else { 2.3 };
                want = (to * 2.4).clamp(-k, k); alat = 11.0;
                // курсор ушёл с прямой: срываем зад и держим занос, пока не довернём
                let need = if to.abs() < 0.13 { 0.0 } else { (to * 1.35).clamp(-1.0, 1.0) };
                self.slide += (need - self.slide) * lag(dt, if need.abs() > self.slide.abs() || need * self.slide < 0.0 { 0.24 } else { 0.70 } * heavy);
                bt = self.slide * 0.98 * (self.v / (s * 2.6)).min(1.0);
            }
            Mode::Track => {
                let t = self.track.unwrap_or(Track { x: self.x, y: self.y, phi: self.phi, v: 0.0, omega: 0.0, beta: 0.0, bend: 0.0, yaw: 0.0, turn: 0.0, acc: 0.0 });
                let (tc, ts) = (t.phi.cos(), t.phi.sin());
                let (dx, dy) = (self.x - t.x, self.y - t.y);
                let off = wrap(t.phi - self.phi);
                let d = dx.hypot(dy) / s;
                let near = { let u = ((4.2 - d) / 2.6).clamp(0.0, 1.0) * ((1.9 - off.abs()) / 0.7).clamp(0.0, 1.0); u * u * (3.0 - 2.0 * u) };
                self.near += (near - self.near) * lag(dt, 0.25);
                let near = self.near;
                // Прийти в точку места за T секунд сразу с нужной скоростью и направлением: такая сила растёт и гаснет
                // сама собой. Издалека времени даём больше и целимся туда, где место окажется к тому моменту.
                let time = 1.2 + ((d - 1.0).max(0.0) * 0.12).min(0.6);
                let (px, py) = (self.phi.cos() * self.v, self.phi.sin() * self.v);
                let (rx, ry) = (tc * t.v, ts * t.v);
                let hold = [t.acc * tc - ts * t.v * t.omega, t.acc * ts + tc * t.v * t.omega];
                let far = ((d - 2.0) / 3.5).clamp(0.0, 1.0);
                let turn = (t.omega * time).clamp(-2.4, 2.4);
                let (chord, half) = (if turn.abs() < 1e-3 { 1.0 } else { (turn / 2.0).sin() / (turn / 2.0) } * t.v * time, t.phi + turn / 2.0);
                let (ex, ey) = ((t.phi + turn).cos() * t.v, (t.phi + turn).sin() * t.v);
                let meet = [6.0 * chord * half.cos() / (time * time) - (4.0 * rx + 2.0 * ex) / time, 6.0 * chord * half.sin() / (time * time) - (4.0 * ry + 2.0 * ey) / time];
                let ax = hold[0] + (meet[0] - hold[0]) * far - 6.0 * dx / (time * time) + 4.0 * (rx - px) / time;
                let ay = hold[1] + (meet[1] - hold[1]) * far - 6.0 * dy / (time * time) + 4.0 * (ry - py) / time;
                alat = 13.0 * (tn.speed * tn.speed).max(1.0);
                let cut = (alat * s / ax.hypot(ay).max(1.0)).min(1.0);
                let (ax, ay) = (ax * cut, ay * cut);
                let along = ax * self.phi.cos() + ay * self.phi.sin();
                let side = ay * self.phi.cos() - ax * self.phi.sin();
                // место уезжает назад: сбавляем ход и разворачиваемся, а не пятимся
                let back = ((off.abs() - 1.2) / 0.8).clamp(0.0, 1.0);
                want = (side / self.v.max(s * 1.5) + off.signum() * 1.2 * back).clamp(-2.6, 2.6);
                vt = (self.v + along / 5.0).clamp((t.v * 0.4).min(s * 1.4), s * (8.0 + 4.0 * i) * tn.speed.max(0.6));
                // в строю кузов смотрит туда же, куда у ведущего, даже если сама машина ещё подруливает к месту
                let k = (self.v / (s * 2.2)).min(1.0);
                let own = (t.beta * k + off * 0.8).clamp(-1.36, 1.36);
                bt = own * near + (self.omega * 0.26).clamp(-0.85, 0.85) * (1.0 - near) * ((i - 0.3) * 4.0).clamp(0.0, 1.0) * k;
                ahead = (t.yaw - t.omega, t.turn - t.bend, t.bend); hint = near * k;
                let ok = near > 0.9 && d < 1.1;
                self.locked += (ok as u8 as f32 - self.locked) * lag(dt, 0.35);
            }
            Mode::Drift | Mode::Eight => {
                // держим круг: касательная плюс поправка, если снесло наружу или внутрь
                let (rx, ry) = (self.x - self.center[0], self.y - self.center[1]);
                let e = (rx.hypot(ry) - self.radius) / self.radius;
                let tangent = ry.atan2(rx) + self.dir * std::f32::consts::FRAC_PI_2;
                let aim = tangent + self.dir * (e * 1.3).clamp(-0.6, 0.7);
                vt = self.drift_speed(i) * (1.0 + (0.06 + 0.10 * f.rush) * self.bass);
                // пока идёт перекладка, круг ещё впереди: поправки включаются, когда машина на него вышла
                let u = ((self.in_mode - self.enter * 0.5) / (self.enter * 0.7 + 0.1)).clamp(0.0, 1.0);
                want = self.dir * self.v / self.radius + (1.8 * wrap(aim - self.phi)).clamp(-1.2, 1.2) * u * u * (3.0 - 2.0 * u);
                alat = self.lateral(i) * 1.25 * (tn.speed * tn.speed).max(1.0);
                // водитель всё время чуть подрабатывает газом, угол дышит
                let live = 0.07 * (self.time * 1.5).sin() + 0.035 * (self.time * 2.9).sin() + 0.07 * self.bass * i;
                bt = self.dir * (self.angle + live) * (self.v / (s * 2.4)).min(1.0);
            }
        }
        // впереди край экрана: сбрасываем газ заранее, как перед стеной
        if (following || tn.speed > 1.1) && self.v > s * 3.0 {
            let k = self.v * 0.45;
            if !self.fits(self.x + self.phi.cos() * k, self.y + self.phi.sin() * k, s * 0.6 + self.pad) { vt = vt.min(s * 3.0); alat = 17.0; }
        }
        let tracking = self.mode == Mode::Track;
        // угол ведущего уже учитывает ползунок
        let bt = if tracking { bt } else { bt * tn.drift }.clamp(-1.36, 1.36);
        // уклонение появляется и пропадает не за один кадр
        let goal = if self.mode == Mode::Park { (0.0, 1.0) } else { self.dodge };
        self.evade.0 += (goal.0 - self.evade.0) * lag(dt, if goal.0.abs() > self.evade.0.abs() { 0.10 } else { 0.35 });
        self.evade.1 += (goal.1 - self.evade.1) * lag(dt, if goal.1 < self.evade.1 { 0.08 } else { 0.40 });
        let slow = self.evade.1;
        vt = (vt * slow).min(self.cap);
        let want = want + self.evade.0 * if matches!(self.mode, Mode::Drift | Mode::Feint) { 0.7 } else { 1.0 };
        let drifting = matches!(self.mode, Mode::Drift | Mode::Eight) || (self.mode == Mode::Chase && self.slide.abs() > 0.35) || (tracking && bt.abs() > 0.3);

        // --- масса: разгон и торможение не мгновенные, занос съедает скорость ---
        let scrub = self.beta.abs().sin();
        if drifting && !tracking { vt *= 1.0 - 0.10 * scrub; }
        let acc = if self.mode == Mode::Park { 3.4 } else if vt > self.v { (2.2 + 3.6 * i + 3.0 * self.kick) * if following { 1.5 } else { 1.0 } } else { (2.4 + 2.0 * scrub) * if following { 2.2 } else { 1.0 } } * s / tn.weight * tn.speed.max(1.0);
        let acc = if tracking { acc.max(s * 10.0) } else if slow < 0.9 { acc.max(s * 7.0) } else { acc };
        // педаль тоже нажимают не мгновенно
        let push = ((vt - self.v) * 5.0).clamp(-acc, acc);
        self.pull += (push - self.pull) * lag(dt, 0.12 * heavy);
        let old = self.v;
        self.v = (self.v + self.pull * dt).max(0.0);
        if self.mode == Mode::Park && self.v < s * 0.02 { self.v = 0.0; self.pull = 0.0; }
        let dv = self.v - old;

        // траектория: центростремительная сила ограничена, а руль выкручивается не сразу
        let lim = alat * s / self.v.max(s * 0.8);
        let want = want.clamp(-lim, lim) * (self.v / (s * 1.0)).min(1.0);
        let (k, top) = self.helm();
        let top = if tracking { top * 2.3 } else if following { top * 1.4 } else { top };
        let bend = ((want - self.omega) * k / 2.0 + ahead.2 * hint).clamp(-top, top);
        self.bend += (bend - self.bend) * lag(dt, 0.5 / k);
        self.omega += self.bend * dt;
        self.phi = wrap(self.phi + self.omega * dt);

        // кузов: момент инерции. Сначала выбираем, как быстро доворачивать (чем ближе к цели, тем медленнее),
        // потом раскручиваем кузов до этой скорости с ограниченным и плавно растущим усилием
        let most = if tracking { 8.5 } else { 6.8 } / tn.weight; // предел углового ускорения, рад/с²
        let e = bt - self.beta;
        let rate = (e.abs() * 2.9 / heavy).min((1.1 * most * e.abs()).sqrt()).min(if tracking { 2.2 } else { 1.7 } / tn.weight.powf(0.35)) * e.signum();
        let k = 9.0 / heavy;
        let spin = (self.omega + ahead.0 * hint + rate).clamp(-4.0, 4.0);
        let turn = ((spin - self.yaw) * k / 2.0 + self.bend * 0.6 + ahead.1 * hint * 0.8).clamp(-most, most);
        self.turn += (turn - self.turn) * lag(dt, 0.5 / k);
        self.yaw += self.turn * dt;
        self.beta = wrap(self.beta + (self.yaw - self.omega) * dt);
        // дальше боком не бывает: траектория сама плавно тянется за кузовом
        let over = self.beta - self.beta.clamp(-1.40, 1.40);
        let pull = (over * 6.0).clamp(-3.0, 3.0) * dt;
        self.beta -= pull; self.phi = wrap(self.phi + pull);

        let dv = if self.rail.is_some() { self.follow_rail(dt, old) } else { self.railed = None; dv };
        self.body(dt, i, dv, acc, drifting, beat, drop);
        if let Some(t) = self.rail { let k = lag(dt, 0.12); self.x += (t.x - self.x) * k; self.y += (t.y - self.y) * k; }
    }

    /// Уже стоит на линии и смотрит куда надо: можно вести точно по ней.
    pub fn on_rail(&self, t: &Track) -> bool {
        let d = (self.x - t.x).hypot(self.y - t.y) / self.scale;
        d < 0.45 && if self.v < self.scale * 0.3 { true } else { self.locked > 0.7 && wrap(self.phi - t.phi).abs() < 0.22 && wrap(self.beta - t.beta).abs() < 0.35 }
    }
    pub fn railed(&self) -> bool { self.railed.is_some() }
    /// Ход, угол и скорость берём с линии, а прежнюю разницу плавно сводим к нулю. Возвращает, как изменилась скорость.
    fn follow_rail(&mut self, dt: f32, old: f32) -> f32 {
        let t = self.rail.unwrap();
        let mut o = self.railed.unwrap_or_else(|| {
            let still = old < self.scale * 0.3;
            let turn = if still { 0.0 } else { wrap(self.phi - t.phi) };
            [turn, wrap(self.phi + self.beta - t.phi - turn - t.beta), old - t.v]
        });
        for v in &mut o { *v *= (-dt / 0.35).exp(); if v.abs() < 1e-4 { *v = 0.0; } }
        self.railed = Some(o);
        self.v = (t.v + o[2]).max(0.0); self.phi = wrap(t.phi + o[0]); self.beta = wrap(t.beta + o[1]);
        (self.omega, self.yaw, self.bend, self.turn, self.pull) = (t.omega, t.yaw, 0.0, 0.0, 0.0);
        // на развороте почти стоит, а колёса буксуют
        if self.beta.abs() > 1.05 && self.mode != Mode::Park { self.kick = self.kick.max(0.45); }
        self.v - old
    }

    /// Край экрана близко, а машина всё ещё едет в него: гасим то, что направлено в стену, заранее и плавно.
    fn near_wall(&mut self) {
        let s = self.scale;
        let (mut vx, mut vy) = (self.phi.cos() * self.v, self.phi.sin() * self.v);
        let r = self.home();
        let brake = |v: f32, d: f32, free: bool| { let top = (2.0 * 9.0 * s * d.max(0.0)).sqrt(); if free || v <= top { v } else { top } };
        let sy = self.y * self.ky;
        let m = s * 0.55;
        let side = |dx: f32, dy: f32| self.on_screen(self.x + dx * s * 0.6 + dx * (if dx > 0.0 { r.x1 - self.x } else { self.x - r.x0 }).max(0.0), sy + dy * s * 0.6 + dy * (if dy > 0.0 { r.y1 - sy } else { sy - r.y0 }).max(0.0));
        vx = if vx > 0.0 { brake(vx, r.x1 - m - self.x, side(1.0, 0.0)) } else { -brake(-vx, self.x - r.x0 - m, side(-1.0, 0.0)) };
        vy = if vy > 0.0 { brake(vy, (r.y1 - sy) / self.ky - m, side(0.0, 1.0)) } else { -brake(-vy, (sy - r.y0) / self.ky - m, side(0.0, -1.0)) };
        let v = vx.hypot(vy);
        if (v - self.v).abs() < s * 1e-4 || v < s * 0.05 { return; }
        // кузов остаётся как стоял, меняется только направление хода
        let phi = vy.atan2(vx);
        self.beta = wrap(self.beta + self.phi - phi);
        (self.phi, self.v) = (phi, v);
    }

    /// Общее для любой езды: сдвиг, края экрана, подвеска, колёса, выхлоп.
    fn body(&mut self, dt: f32, i: f32, dv: f32, acc: f32, drifting: bool, beat: bool, drop: bool) {
        let s = self.scale;
        if self.hands.is_none() && self.mode != Mode::Park { self.near_wall(); }
        self.x += self.phi.cos() * self.v * dt;
        self.y += self.phi.sin() * self.v * dt;
        if !self.fits(self.x, self.y, s * 0.5) { // подстраховка у самого края
            let r = self.home();
            let m = s * 0.51;
            let (ox, oy) = (self.x, self.y);
            let into = |v: f32, a: f32, b: f32| if b - a <= m * 2.0 { (a + b) / 2.0 } else { v.clamp(a + m, b - m) };
            self.x = into(self.x, r.x0, r.x1);
            self.y = into(self.y, r.y0 / self.ky, r.y1 / self.ky);
            if self.hands.is_some() { // вдоль стены скользим, гаснет только то, что в стену
                let th = self.phi + self.beta;
                let (mut vx, mut vy) = (self.phi.cos() * self.v, self.phi.sin() * self.v);
                let (hx, hy) = (ox != self.x, oy != self.y);
                if hx { vx = 0.0; }
                if hy { vy = 0.0; }
                // упёрлись носом: кузов сам доворачивается вдоль стены, а из угла к середине экрана
                let mid = [(r.x0 + r.x1) / 2.0 - self.x, (r.y0 + r.y1) / 2.0 / self.ky - self.y];
                let half = std::f32::consts::FRAC_PI_2;
                let to = match (hx, hy) { (true, true) => mid[1].atan2(mid[0]), (true, _) => half * if th.sin() >= 0.0 { 1.0 } else { -1.0 }, (_, true) => if th.cos() >= 0.0 { 0.0 } else { half * 2.0 }, _ => th };
                let out = if hx { th.cos() * mid[0] } else { 0.0 } < 0.0 || if hy { th.sin() * mid[1] } else { 0.0 } < 0.0;
                let gas = self.hands.map_or(0.0, |h| h.gas);
                self.rub = (if out { (wrap(to - th) * 5.0).clamp(-3.0, 3.0) * gas } else { 0.0 }, 0.12);
                let (vf, vr) = (vx * th.cos() + vy * th.sin(), vy * th.cos() - vx * th.sin());
                let v = vf.hypot(vr);
                if vf >= 0.0 { self.v = v; self.beta = (-vr).atan2(vf); } else { self.v = -v; self.beta = vr.atan2(-vf); }
                if v < 1.0 { self.beta = 0.0; self.v = 0.0; }
                self.phi = wrap(th - self.beta);
            } else if (ox, oy) != (self.x, self.y) { self.v *= 1.0 - 2.5 * dt; }
        }

        // --- подвеска: крен и клевок с раскачкой ---
        let lat = (self.omega * self.v / s / 9.0).clamp(-1.3, 1.3);
        self.roll_v += ((lat - self.roll) * 38.0 - self.roll_v * 6.6) * dt;
        self.roll += self.roll_v * dt;
        let lon = -(dv / dt.max(1e-4) / s / 7.0).clamp(-1.0, 1.0);
        self.pitch_v += ((lon - self.pitch) * 46.0 - self.pitch_v * 7.0) * dt;
        self.pitch += self.pitch_v * dt;
        let slip = ((self.beta.abs() - 0.12) / 0.26).clamp(0.0, 1.0);
        let steer = -self.beta * 0.85 * slip + (self.omega * s * 1.2 / self.v.max(s)).atan() * 1.3 * (1.0 - slip);
        self.steer += (steer.clamp(-0.72, 0.72) - self.steer) * lag(dt, 0.14);
        let wheel_v = self.v * if drifting { 1.9 } else { 1.0 };
        self.spin = (self.spin + wheel_v / s / 0.235 * dt).rem_euclid(std::f32::consts::TAU);
        let br = (dv < -0.3 * acc * dt && !drifting) || (self.mode == Mode::Drift && self.in_mode < 0.22);
        self.brake += (br as u8 as f32 - self.brake) * lag(dt, 0.06);
        self.lights += (((self.mode != Mode::Park) as u8 as f32) - self.lights) * lag(dt, 0.33);
        if self.mode == Mode::Park && self.v == 0.0 { self.brake *= 1.0 - lag(dt, 0.3); }

        // с запасом, чтобы не мигало, когда машина едет почти вертикально
        let side = self.heading().cos();
        let to_side = if side > 0.18 { 1.0 } else if side < -0.18 { -1.0 } else if self.flip >= 0.0 { 1.0 } else { -1.0 };
        self.flip += (to_side - self.flip) * lag(dt, 0.05);
        self.pops(dt, i, beat, drop);
        if !self.ghost { self.effects(dt, i); }
    }

    /// Ведёт человек, управление на шинах (tyre.rs). Место, ход и угол живут в Sim, как и раньше,
    /// поэтому стены, соседи, дым и следы те же, что у остальных. Ползунки скорости, угла и тяжести сюда не доходят.
    fn manual(&mut self, dt: f32, i: f32, h: Hands) {
        let s = self.scale;
        if self.mode != Mode::Manual { self.set(Mode::Manual, 0.0); self.track = None; self.cur = None; self.feel = None; }
        let mut c = self.feel.take().unwrap_or_else(|| { let mut c = TyreCar::new(TyreTune::BASE); c.w = self.omega as f64; c });
        // стена доворачивает кузов плавно и ещё мгновение после касания: иначе на каждом кадре то есть, то нет
        self.rub.1 -= dt;
        self.scrape += (if self.rub.1 > 0.0 { self.rub.0 } else { 0.0 } - self.scrape) * lag(dt, 0.12);
        let (dir, th) = (self.phi, self.phi + self.beta + self.scrape * dt);
        let (v, a) = ((self.v / s) as f64, (dir - th) as f64);
        (c.x, c.y, c.th, c.vx, c.vy) = (0.0, 0.0, th as f64, v * a.cos(), v * a.sin());
        let old = c.vx as f32;
        c.step(dt as f64, &Input { gas: h.gas as f64, brake: h.brake as f64, steer: h.steer as f64, hand: h.hand, drag: h.drag.map(|m| [m[0] as f64, m[1] as f64]) });
        let (vf, vr) = (c.vx as f32, c.vy as f32);
        let v = vf.hypot(vr);
        if vf >= 0.0 { self.v = v * s; self.beta = (-vr).atan2(vf); } else { self.v = -v * s; self.beta = vr.atan2(-vf); }
        if v < 1e-3 { self.v = 0.0; self.beta = 0.0; }
        self.phi = wrap(c.th as f32 - self.beta);
        (self.omega, self.yaw, self.bend, self.turn, self.pull) = (c.w as f32, c.w as f32, 0.0, 0.0, 0.0);
        // сброс газа на скорости: выхлоп хлопает
        if self.was_gas > 0.5 && h.gas < 0.5 && vf > 5.0 && self.since_pop > 0.5 && self.tune.fire_rate > 0.0 {
            self.since_pop = 0.0;
            let p = self.rng.r(0.7, 1.05);
            self.pops.push((0.05, p));
            if self.rng.f() < 0.5 { self.pops.push((0.17, p * 0.8)); }
        }
        self.was_gas = h.gas;
        self.mute = true;
        let slip = self.v > 0.0 && self.beta.abs() > 0.3;
        self.body(dt, i.max(0.35), (vf - old) * s, s * 7.0, slip, false, false);
        self.steer = c.wheels as f32;
        if h.brake > 0.0 && old > 0.1 || h.hand { self.brake += (1.0 - self.brake) * lag(dt, 0.03); }
        self.feel = Some(c);
    }
    /// Машина человека как TyreCar: ход и угол, места нет.
    pub fn tyres(&self) -> TyreCar {
        let mut c = self.feel.unwrap_or_else(|| TyreCar::new(TyreTune::BASE));
        let (v, a) = ((self.v / self.scale) as f64, -self.beta as f64);
        (c.x, c.y, c.th, c.vx, c.vy) = (0.0, 0.0, (self.phi + self.beta) as f64, v * a.cos(), v * a.sin());
        c
    }
    /// Обратно: место в точках, ход и угол. jump: машину переставили, прежнее движение забыть.
    pub fn set_tyres(&mut self, c: &TyreCar, at: [f32; 2], jump: bool) {
        let (vf, vr) = (c.vx as f32, c.vy as f32);
        let v = vf.hypot(vr);
        if vf >= 0.0 { self.v = v * self.scale; self.beta = (-vr).atan2(vf); } else { self.v = -v * self.scale; self.beta = vr.atan2(-vf); }
        if v < 1e-3 { self.v = 0.0; self.beta = 0.0; }
        self.phi = wrap(c.th as f32 - self.beta);
        if jump { (self.x, self.y) = (at[0], at[1]); self.feel = None; self.omega = 0.0; self.yaw = 0.0; self.last_wheels = None; self.wake.fresh = false; }
    }
    /// Экран поехал: сдвинуть машину и всё, что от неё осталось в воздухе.
    pub fn slide(&mut self, d: [f32; 2]) {
        self.x += d[0]; self.y += d[1];
        self.wake.at[0] += d[0]; self.wake.at[1] += d[1];
        if let Some(w) = &mut self.last_wheels { for p in w { p[0] += d[0]; p[1] += d[1]; } }
        for p in &mut self.smoke { p.x += d[0]; p.y += d[1]; }
        for p in &mut self.flames { p.x += d[0]; p.y += d[1]; }
        for p in &mut self.sparks { p.x += d[0]; p.y += d[1]; p.px += d[0]; p.py += d[1]; }
    }
    pub fn bang(&mut self) { if self.since_pop > 0.12 { self.since_pop = 0.0; let p = self.rng.r(0.95, 1.35); self.pops.push((0.0, p)); } }

    fn pops(&mut self, dt: f32, i: f32, beat: bool, drop: bool) {
        if self.mute {}
        else if drop { for k in 0..4 { let p = self.rng.r(1.25, 1.55); self.pops.push((k as f32 * 0.12, p)); } self.since_pop = 0.0; }
        else if beat && i > 0.58 && self.since_pop > 0.26 && self.rng.f() < self.tune.fire_rate * (0.35 + 0.65 * ((i - 0.58) / 0.25).min(1.0)) && self.mode != Mode::Park {
            self.since_pop = 0.0;
            let p = 0.62 + 0.55 * i + self.rng.r(-0.12, 0.15);
            self.pops.push((0.0, p));
            // серия «па-па-пах»: чем выше частота в настройках, тем она длиннее
            let (mut d, mut chance) = (0.0, (0.25 + 0.4 * i) * self.tune.fire_rate);
            for _ in 0..4 {
                if self.rng.f() >= chance { break; }
                d += self.rng.r(0.09, 0.14); chance *= 0.55 * self.tune.fire_rate;
                let q = p * self.rng.r(0.6, 0.95);
                self.pops.push((d, q));
            }
        }
        let th = self.phi + self.beta;
        let (sn, cs) = th.sin_cos();
        let s = self.scale;
        let mut fired = vec![];
        self.pops.retain_mut(|p| { p.0 -= dt; if p.0 <= 0.0 { fired.push(p.1); false } else { true } });
        if self.ghost { self.fired.extend(fired); return; }
        for p in fired {
            let seed = self.rng.r(0.0, 100.0);
            if self.tune.fire < 0.03 { continue; }
            self.pitch_v -= 2.2 * p; // толчок кузова
            let p = p * self.tune.fire;
            let e = [self.x - cs * s * self.exhaust, self.y - sn * s * self.exhaust];
            let (cvx, cvy) = (self.phi.cos() * self.v, self.phi.sin() * self.v);
            self.flames.push(Flame { x: e[0], y: e[1], th, vx: cvx * 0.55, vy: cvy * 0.55, age: 0.0, life: 0.085 + 0.028 * p.min(2.0), power: p, seed });
            for _ in 0..(9.0 * p) as usize {
                let (b, sp, l) = (self.rng.r(-0.5, 0.5) * self.rng.f(), self.rng.r(4.0, 11.0) * s, self.rng.r(0.15, 0.42));
                let (vx, vy) = (cvx * 0.6 - (th + b).cos() * sp, cvy * 0.6 - (th + b).sin() * sp);
                self.sparks.push(Spark { x: e[0], y: e[1], px: e[0], py: e[1], vx, vy, age: 0.0, life: l });
            }
            for _ in 0..(3.0 * self.tune.smoke).round().min(6.0) as usize { // лёгкий дымок после хлопка
                let (d, b) = (self.rng.r(0.4, 1.3), self.rng.r(-0.3, 0.3));
                let v = [cvx * 0.35 - (th + b).cos() * s * 2.4, cvy * 0.35 - (th + b).sin() * s * 2.4];
                self.puff([e[0] - cs * s * d, e[1] - sn * s * d], v, 0.20, 0.62, 1.1, 0.20);
            }
        }
    }

    fn puff(&mut self, p: [f32; 2], v: [f32; 2], r0: f32, r1: f32, life: f32, dens: f32) {
        if self.smoke.len() as f32 >= self.smoke_cap * (self.tune.smoke * self.tune.smoke_life).clamp(1.0, 2.6) { return; }
        let (life, dens) = (life * self.tune.smoke_life, dens * self.tune.smoke_dens);
        let s = self.scale;
        let (a, b, c, d, e) = (self.rng.r(-0.35, 0.35), self.rng.r(-0.35, 0.35), self.rng.r(0.75, 1.3), self.rng.f() * 6.283, self.rng.r(-0.7, 0.7));
        let tex = (self.rng.f() * 8.0) as usize;
        self.smoke.push(Smoke { x: p[0], y: p[1], z: s * 0.05, vx: v[0] + a * s, vy: v[1] + b * s, vz: s * 0.25, r0: r0 * s, r1: r1 * s * c, age: 0.0, life: life * c, rot: d, vr: e, tex, dens, grown: 0.0, tie: 0.0, tied: 0.0, wheel: 0, turn: 0.0, cling: 1.0 - 0.42 * self.rng.f().powi(2) });
    }

    /// Колёса и воздух за машиной в этом кадре.
    fn stir(&mut self, dt: f32, i: f32) {
        let s = self.scale;
        let th = self.phi + self.beta;
        let (sn, cs) = th.sin_cos();
        let slide = ((self.beta.abs() - 0.20) / 0.45).clamp(0.0, 1.0) * (self.v.abs() / (s * 2.6)).min(1.0);
        let drive = self.mode != Mode::Park;
        let burn = if self.kick > 0.35 && drive { 0.8 } else { 0.0 };
        let slip = slide.max(burn);
        let w = &mut self.wake;
        // в заносе газ раскручивает задние колёса, вышли из заноса: цепляются за дорогу и успокаиваются
        let to = slip * (4.5 + 3.5 * i);
        w.spin += (to - w.spin) * lag(dt, if to > w.spin { 0.28 } else { 0.40 });
        w.heat += (slip.min(1.0) - w.heat) * lag(dt, if slip > w.heat { 0.30 } else { 0.65 });
        // первый дым плотный и узкий, пышным он становится, когда занос раскачался
        w.open += (slip.min(1.0) - w.open) * lag(dt, if slip > w.open { 0.9 } else { 0.8 });
        // карман держит дым, пока машина стоит боком; на ходу вперёд его сдувает
        let to = if drive { 0.10 + 0.08 * slip } else { 0.0 };
        w.hold += (to - w.hold) * lag(dt, if to > w.hold { 0.25 } else { 0.95 });
        // в заносе один борт идёт вперёд и режет воздух, карман сидит за другим
        let lee = (self.beta.sin() * 2.2).clamp(-1.0, 1.0);
        w.lee += (lee - w.lee) * lag(dt, 0.10);
        let lee = w.lee;
        let back = 0.80 - 0.10 * lee.abs();
        let at = [self.x + (-cs * back - sn * lee * 0.20) * s, self.y + (-sn * back + cs * lee * 0.20) * s];
        let mv = [(at[0] - w.at[0]) / dt.max(1e-4), (at[1] - w.at[1]) / dt.max(1e-4)];
        w.at = at;
        if !w.fresh || mv[0].hypot(mv[1]) > s * 25.0 { w.fresh = true; w.v = [0.0; 2]; w.ax = [-cs, -sn]; w.wide = 0.6; w.long = 1.1; return; }
        for k in 0..2 { w.v[k] += (mv[k] - w.v[k]) * lag(dt, 0.05); }
        // вытянут туда, откуда машина едет, а не туда, куда смотрит корма
        let (tx, ty) = if self.v > 0.0 { (-self.phi.cos(), -self.phi.sin()) } else { (-cs, -sn) };
        for (k, t) in [tx, ty].into_iter().enumerate() { w.ax[k] += (t - w.ax[k]) * lag(dt, 0.14); }
        let l = w.ax[0].hypot(w.ax[1]).max(1e-3);
        w.ax = [w.ax[0] / l, w.ax[1] / l];
        // боком машина заслоняет больше воздуха, и карман шире
        let across = self.beta.sin().abs();
        w.wide += (0.50 + 0.30 * across - w.wide) * lag(dt, 0.3);
        w.long = 1.2 * 2.0 * w.wide;
        w.yaw = self.yaw;
    }

    fn effects(&mut self, dt: f32, i: f32) {
        let s = self.scale;
        let t = self.time;
        self.stir(dt, i);
        let wake = self.wake;
        let (tsn, tcs) = (self.phi + self.beta).sin_cos();
        let (cx0, cy0, vx0, vy0) = (self.x, self.y, self.phi.cos() * self.v, self.phi.sin() * self.v);
        for p in &mut self.smoke {
            let side = if p.wheel == 0 { 1.0 } else { -1.0 };
            if p.tie > 0.0 { // сошёл с колеса и прижат к кузову: узкий плотный язык по корме к подветренному борту
                p.tie -= dt * (1.0 + 2.6 * (1.0 - wake.spin / 4.0).clamp(0.0, 1.0)); // колесо зацепилось: дым с него сходит
                let u = (1.0 - p.tie / p.tied).clamp(0.0, 1.0);
                p.turn += (4.0 + 0.9 * wake.spin) * dt * (1.0 - 0.45 * u);
                let r = 0.08 + 0.12 * u;
                // дым с борта, которым машина идёт вперёд, встречный воздух перекидывает через багажник на другой борт
                let far = (-side * wake.lee).max(0.0);
                let lx = -0.54 + 0.34 * (1.0 - u) * wake.lee.abs() * (1.0 - 0.6 * far) - 0.10 * u - r * p.turn.cos();
                let ly = side * (0.36 - 0.10 * far) + wake.lee * u * (0.10 + 0.50 * far) + (p.cling - 0.85) * 0.3;
                let (rx, ry) = ((lx * tcs - ly * tsn) * s, (lx * tsn + ly * tcs) * s);
                let roll = r * p.turn.sin() * 2.2 * s; // скорость самого вихря, с ней клуб и сойдёт
                p.vx = vx0 * 0.30 + tcs * roll * 0.5; p.vy = vy0 * 0.30 + tsn * roll * 0.5; // остаётся, где родился, с малой долей хода машины
                p.x = cx0 + rx; p.y = cy0 + ry; p.z = (0.25 + r * p.turn.sin().max(-0.6)) * s;
                p.rot += p.vr * dt * 4.0;
                p.grown += dt * 0.35; p.age += dt * 0.6; // у кузова сжат, распушится уже позади
                continue;
            }
            // завихрения двух масштабов: поле без источников, дым крутит, а не раздувает
            let (x, y) = (p.x / s, p.y / s);
            let (a, b) = (0.9 * x + 0.5 * t, 1.1 * y - 0.4 * t);
            let (c, d) = (2.3 * x - 0.9 * y - 0.8 * t, 1.9 * y + 0.7 * x + 0.6 * t);
            let cx = -1.1 * a.sin() * b.sin() * 0.40 - 1.9 * c.sin() * d.sin() * 0.24;
            let cy = -0.9 * a.cos() * b.cos() * 0.40 - 2.3 * c.cos() * d.cos() * 0.24;
            let ([wx, wy], grab) = wake.air(p.x, p.y, s);
            // борт, которым машина идёт вперёд, обдувает встречный воздух: дым там не держится
            let (bx, by) = (p.x - cx0, p.y - cy0);
            let (lx, ly) = ((bx * tcs + by * tsn) / s, (by * tcs - bx * tsn) / s);
            let bare = ((-ly * wake.lee - 0.10) * 3.0).clamp(0.0, 1.0) * ((lx + 1.5) * 2.0).clamp(0.0, 1.0);
            let g = grab * p.cling * (1.0 - bare);
            // дым тяжёлый: воздух тормозит его не сразу
            let k = lag(dt, (0.30 * (1.0 - grab).powi(2) + 0.075) * (1.0 - 0.7 * bare));
            p.vx += ((cx + 0.16) * s * (1.0 - g) + (wx + cx * 0.9 * s) * g - p.vx) * k;
            p.vy += ((cy - 0.10) * s * (1.0 - g) + (wy + cy * 0.9 * s) * g - p.vy) * k;
            p.x += p.vx * dt; p.y += p.vy * dt; p.z += p.vz * dt;
            p.rot += p.vr * dt * (1.0 + 2.2 * grab);
            p.grown += dt;
            p.age += dt * (1.0 - 0.45 * grab.min(1.0)); // в кармане дым густой и расходится медленнее
        }
        self.smoke.retain(|p| p.age < p.life);
        for f in &mut self.flames { f.age += dt; f.x += f.vx * dt; f.y += f.vy * dt; }
        self.flames.retain(|f| f.age < f.life);
        for p in &mut self.sparks {
            p.age += dt; p.px = p.x; p.py = p.y;
            let d = (-dt * 4.0).exp(); p.vx *= d; p.vy *= d;
            p.x += p.vx * dt; p.y += p.vy * dt;
        }
        self.sparks.retain(|p| p.age < p.life);

        let th = self.phi + self.beta;
        let (sn, cs) = th.sin_cos();
        let world = |lx: f32, ly: f32| [self.x + (lx * cs - ly * sn) * s, self.y + (lx * sn + ly * cs) * s];
        let wheels = [world(-0.60, 0.40), world(-0.60, -0.40), world(0.50, 0.40), world(0.50, -0.40)];
        let slide = ((self.beta.abs() - 0.20) / 0.45).clamp(0.0, 1.0) * (self.v / (s * 2.6)).min(1.0);
        let burn = if self.kick > 0.35 && self.mode != Mode::Park { 0.8 } else { 0.0 };
        let slip = slide.max(burn);
        // нагрузка уходит на внешние колёса: их след темнее, дыма с них больше
        let outer = [0.5 + 0.5 * (-self.roll).clamp(-1.0, 1.0), 0.5 + 0.5 * self.roll.clamp(-1.0, 1.0)];

        if let Some(l) = self.last_wheels {
            for k in 0..4 {
                let load = 0.55 + 0.45 * outer[k % 2];
                let st = if k < 2 { slip * load } else { (slide - 0.55) * 0.8 * load };
                let d = (wheels[k][0] - l[k][0]).hypot(wheels[k][1] - l[k][1]);
                if st > 0.04 && d < s * 2.0 {
                    self.skids.push(Skid { a: [l[k][0], l[k][1] * self.ky], b: [wheels[k][0], wheels[k][1] * self.ky], w: s * 0.062, strength: st });
                }
            }
            // резина дымит, когда колесо крутится быстрее дороги и уже нагрелось; дым увлекает само колесо
            let burnt = self.wake.heat * (self.wake.spin / (4.0 + 3.0 * i)).min(1.2);
            self.emit += dt * (burnt - 0.06).max(0.0).sqrt() * (60.0 + 45.0 * i) * self.tune.smoke;
            while self.emit > 1.0 {
                self.emit -= 1.0;
                let k = (self.rng.f() > 0.5 + 0.22 * self.wake.lee) as usize;
                let open = self.wake.open;
                let gust = 0.82 + 0.30 * (t * 11.0).sin() * (t * 4.7).cos() + 0.14 * (t * 23.0).sin(); // колесо рвёт дым порциями, край шлейфа бугристый
                let (r1, life, dens) = (self.rng.r(1.3, 2.7) * gust * (0.42 + 0.58 * open), self.rng.r(2.0, 3.3), self.rng.r(0.30, 0.50) * (1.6 - 0.6 * open) * (0.15 + 0.85 * burnt.min(1.0).sqrt()));
                let n = self.smoke.len();
                self.puff(wheels[k], self.wake.v, 0.20, r1, life, dens);
                let (t, ph) = (self.rng.r(0.07, 0.25), self.rng.r(-0.5, 0.9));
                if let Some(p) = self.smoke.get_mut(n) { p.tie = t; p.tied = t; p.wheel = k; p.turn = ph; }
            }
        }
        self.last_wheels = Some(wheels);
        self.last_heading = th;
    }

    pub fn idle(&self) -> bool {
        !self.woken() && self.mode == Mode::Park && self.v == 0.0 && self.smoke.is_empty() && self.flames.is_empty() && self.sparks.is_empty() && self.pops.is_empty()
            && (self.beta.abs() < 0.01 || self.rail.is_some()) && self.lights < 0.01 && self.brake < 0.01 && self.roll.abs() < 0.01 && self.pitch.abs() < 0.01
    }

    /// Курсором только что двинули (или слежение только включили).
    pub fn woken(&self) -> bool {
        match (self.cursor_in, self.cur) { (Some(a), Some(b)) => (a[0] - b[0]).abs() + (a[1] - b[1] * self.ky).abs() > 1.0, (Some(_), None) => true, _ => false }
    }

    pub fn omega(&self) -> f32 { self.omega }
    /// Вращение кузова и ускорения поворота: по ним остальные знают, что ведущий сделает дальше.
    pub fn motion(&self) -> (f32, f32, f32) { (self.bend, self.yaw, self.turn) }
    pub fn pull(&self) -> f32 { self.pull }
    /// Продолжить движение другой машины с того же места.
    pub fn copy_motion(&mut self, c: &Sim) {
        (self.x, self.y, self.phi, self.v, self.beta) = (c.x, c.y, c.phi, c.v.max(0.0), c.beta);
        (self.omega, self.yaw, self.bend, self.turn, self.pull) = (c.omega, c.yaw, c.bend, c.turn, c.pull);
    }
    pub fn turn_radius(&self) -> f32 { self.radius }
    pub fn pop_in(&mut self, delay: f32, power: f32) { self.pops.push((delay, power)); }
    /// Сменился режим: забыть старый манёвр и выбрать новый.
    pub fn regroup(&mut self) {
        self.track = None; self.rail = None; self.railed = None; self.locked = 0.0; self.cur = None; self.pad = 0.0; self.min_r = 0.0; self.carousel = false;
        if self.mode != Mode::Park { self.cruise(); }
    }
    /// Столкнулись на одной дуге: бросить её и уйти в сторону.
    pub fn bail(&mut self, from: [f32; 2]) {
        if self.mode == Mode::Drift && self.in_mode > 0.3 { self.cruise(); self.leave(from); }
    }
    /// Отпустили руль: дальше едет сама.
    pub fn release(&mut self) {
        // ехала задом: сперва сама гасит задний ход, развернуть её на месте нельзя
        if self.v < 0.0 { self.letgo = true; self.hands = Some(Hands { gas: 1.0, ..Default::default() }); return; }
        self.letgo = false;
        self.hands = None; self.mute = false;
        self.beta = self.beta.clamp(-1.4, 1.4);
        self.last_wheels = None;
        self.regroup();
    }
    /// Уехать от толпы: цель на противоположной от неё стороне, без заноса первые мгновения.
    pub fn leave(&mut self, from: [f32; 2]) {
        if self.mode != Mode::Cruise { return; }
        let r = self.home();
        let m = self.scale * 2.0;
        let d = [self.x - from[0], self.y - from[1]];
        let l = d[0].hypot(d[1]).max(1.0);
        let t = [self.x + d[0] / l * self.scale * 9.0, self.y + d[1] / l * self.scale * 9.0];
        let into = |v: f32, a: f32, b: f32| if b - a <= m * 2.0 { (a + b) / 2.0 } else { v.clamp(a + m, b - m) };
        self.target = [into(t[0], r.x0, r.x1), into(t[1], r.y0 / self.ky, r.y1 / self.ky)];
        self.dizzy = 1.1;
    }
    /// Место, которое машина займёт в ближайшие секунды.
    pub fn zone(&self) -> ([f32; 2], f32) {
        if self.mode == Mode::Drift { (self.center, self.radius) }
        else { ([self.x + self.phi.cos() * self.v * 0.6, self.y + self.phi.sin() * self.v * 0.6], self.scale) }
    }

    /// Пробный выстрел из окна настроек.
    pub fn pop_now(&mut self) { self.pops.push((0.0, 1.15)); self.pops.push((0.13, 0.9)); }

    pub fn heading(&self) -> f32 { self.phi + self.beta }

    pub fn pose(&self, f: &Features, color: [f32; 3]) -> Pose {
        let park = self.mode == Mode::Park;
        Pose {
            heading: self.heading(), roll: self.roll, pitch: self.pitch, steer: self.steer, spin: self.spin,
            squash: 1.0 + 0.07 * f.bass * (0.3 + f.intensity) * if park { 0.0 } else { 1.0 }, lift: 0.0, lights: self.lights,
            brake: self.brake, color, flip: self.flip,
        }
    }

    pub fn sprite_center(&self) -> [f32; 2] { [self.x, self.y * self.ky - 0.35 * self.kz * self.scale] }
}
