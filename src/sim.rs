//! Поведение машинки. Модель тяжёлого заднеприводного купе:
//! шины дают ограниченную боковую силу, поэтому траектория меняется плавно и широко,
//! а кузов вращается отдельно от траектории и со своей инерцией.
//! Занос идёт по фазам: качок в обратную сторону -> срыв -> долгое удержание -> перекладка или выход.
//! Все длины в единицах s = половина длины машины.
use crate::audio::Features;
use crate::car3d::{Pose, KY, KZ};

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
}
impl Smoke {
    pub fn radius(&self) -> f32 { let u = self.age / self.life; self.r0 + (self.r1 - self.r0) * (1.0 - (1.0 - u).powf(2.4)) }
    /// Плотность: быстро набирается, потом расплывается вместе с объёмом.
    pub fn density(&self) -> f32 {
        let u = self.age / self.life;
        self.dens * (self.age / 0.07).min(1.0) * (1.0 - u).powf(1.25) * (self.r1 / self.radius()).powf(0.55)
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

/// Руки на руле: газ и тормоз 0..1, руль -1..1 (плюс = вправо), ручник.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hands { pub gas: f32, pub brake: f32, pub steer: f32, pub hand: bool }

/// Место в строю: где быть, куда смотреть и как быстро ехать.
#[derive(Clone, Copy, Debug)]
pub struct Track { pub x: f32, pub y: f32, pub phi: f32, pub v: f32, pub omega: f32, pub beta: f32 }

pub struct Sim {
    pub hands: Option<Hands>, was_gas: f32, // едет от руля: человек или водитель гонки
    pub human: bool, // за рулём человек, над машиной стрелка
    pub track: Option<Track>, pub locked: f32, // 1 = стоит на своём месте в строю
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
    pub mode: Mode, timer: f32, in_mode: f32,
    dir: f32, center: [f32; 2], radius: f32, angle: f32, dizzy: f32,
    target: [f32; 2],
    cursor_in: Option<[f32; 2]>, cur: Option<[f32; 2]>, cur_v: [f32; 2], still: f32, slide: f32, anchor: [f32; 2], roam: [f32; 2], roam_t: f32,
    roll: f32, roll_v: f32, pitch: f32, pitch_v: f32, steer: f32, spin: f32, brake: f32, lights: f32, kick: f32,
    beats: u32, drops: u32, emit: f32, since_pop: f32, pops: Vec<(f32, f32)>,
    last_wheels: Option<[[f32; 2]; 4]>, last_heading: f32,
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
            hands: None, human: false, was_gas: 0.0, track: None, locked: 0.0, dodge: (0.0, 1.0), zones: vec![], ghost: false, mute: false, fired: vec![], smoke_cap: 260.0, pad: 0.0, min_r: 0.0, carousel: false, tight: 1.0, flip: 1.0, trail: vec![], tail: vec![],
            scale, ky, kz, rects, x: (r.x0 + r.x1) / 2.0, y: (r.y0 + r.y1) / 2.0 / ky, phi: 0.45, v: 0.0, omega: 0.0,
            beta: 0.0, yaw: 0.0, mode: Mode::Park, timer: 0.0, in_mode: 0.0, dir: 1.0, center: [0.0; 2], radius: 1.0, angle: 0.8, dizzy: 0.0,
            target: [0.0; 2], cursor_in: None, cur: None, cur_v: [0.0; 2], still: 0.0, slide: 0.0, anchor: [0.0; 2], roam: [0.0; 2], roam_t: 0.0, roll: 0.0, roll_v: 0.0, pitch: 0.0, pitch_v: 0.0, steer: 0.0, spin: 0.0, brake: 0.0, lights: 0.0, kick: 0.0,
            beats: 0, drops: 0, emit: 0.0, since_pop: 1.0, pops: vec![], last_wheels: None, last_heading: 0.45,
            smoke: vec![], flames: vec![], sparks: vec![], skids: vec![], tune: Tune::default(), exhaust: 1.0, rng: Rng(seed | 1), time: 0.0,
        }
    }

    pub fn set_view(&mut self, scale: f32, top_view: bool) {
        let sy = self.y * self.ky;
        let (ky, kz) = if top_view { (1.0, 0.0) } else { (KY, KZ) };
        if (self.scale, self.ky) == (scale, ky) { return; }
        self.v *= scale / self.scale;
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

    fn lateral(&self, i: f32) -> f32 { (7.0 + 4.0 * i) * self.tune.weight.powf(-0.5) } // предел боковой силы, s/с²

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
            let mut best: Option<(f32, f32, [f32; 2])> = None;
            for n in 0..10 {
                let r = if tight { self.rng.r(2.1, 2.7) } else if self.rng.f() < 0.3 { self.rng.r(2.4, 3.3) } else { self.rng.r(3.4, 7.0) };
                let r = if self.carousel { self.rng.r(3.0, 5.2) } else { r };
                let r = (r * self.tight * if n > 5 { 0.65 } else { 1.0 }).max(1.9).max(self.min_r) * s;
                let c = [self.x - self.phi.sin() * d * r, self.y + self.phi.cos() * d * r];
                if !self.fits(c[0], c[1], r + s * 1.2 + self.pad) { continue; }
                let far = ((c[0] - self.roam[0]).hypot(c[1] - self.roam[1]) - r).abs() + self.rng.r(0.0, 3.0) * s
                    + self.zones.iter().map(|(z, zr)| { let d = (c[0] - z[0]).hypot(c[1] - z[1]); // насколько дорожки пересекаются
                        let clash = (r + zr + s * 2.8 - d).min(d - (r - zr).abs() + s * 2.8).max(0.0); clash * 2.5 }).sum::<f32>()
                    + self.crossing(c, d, r) * s * 5.0;
                if best.map_or(true, |b| far < b.0) { best = Some((far, r, c)); }
            }
            let Some((_, r, c)) = best else { continue };
            self.dir = d; self.center = c; self.radius = r;
            let u = ((r / s - 2.2) / 4.0).clamp(0.0, 1.0);
            self.angle = 1.08 - 0.36 * u + self.rng.r(-0.07, 0.07); // узкий круг — больше угол
            let v = self.drift_speed(i);
            let laps = if tight { self.rng.r(2.0, 3.2) } else { self.rng.r(1.5, 2.4) * (1.0 - u) + self.rng.r(0.75, 1.3) * u };
            let laps = if self.carousel { self.rng.r(1.8, 3.0) } else { laps };
            let t = laps * std::f32::consts::TAU * r / v;
            self.set(Mode::Drift, t);
            return true;
        }
        false
    }

    /// Сколько раз новая дуга пройдёт сквозь собственную колонну. Считаем вперёд: где будет ведущий и где в этот миг хвост.
    fn crossing(&self, c: [f32; 2], d: f32, r: f32) -> f32 {
        let s = self.scale;
        if self.tail.is_empty() { return 0.0; }
        let a0 = (self.y - c[1]).atan2(self.x - c[0]);
        let (mut hits, mut l) = (0.0, 2.6f32);
        while l < std::f32::consts::TAU * r / s {
            let a = a0 + d * l * s / r;
            let p = [c[0] + r * a.cos(), c[1] + r * a.sin()];
            for b in &self.tail {
                if *b <= l { continue; }
                if let Some(q) = self.trail.get(((b - l) * 2.0) as usize) { if (p[0] - q[0]).hypot(p[1] - q[1]) < s * 2.1 { hits += 1.0; } }
            }
            l += 0.5;
        }
        hits
    }

    fn drift_speed(&self, i: f32) -> f32 { (self.lateral(i) * self.radius / self.scale).sqrt() * 0.90 * self.scale * self.tune.speed }

    fn start_drift(&mut self) {
        self.dir = if self.rng.f() < 0.5 { 1.0 } else { -1.0 };
        let t = self.rng.r(0.34, 0.46);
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
        for k in 0..2 { self.cur_v[k] += ((c[k] - last[k]) / dt.max(1e-3) - self.cur_v[k]) * lag(dt, 0.09); }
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
                if self.in_mode > lap * 0.45 && left * self.radius / self.v.max(s) < 0.34 * self.tune.weight.sqrt() {
                    for k in 0..2 { self.center[k] = 2.0 * self.anchor[k] - self.center[k]; }
                    self.dir = -self.dir;
                    self.set(Mode::Eight, 0.0);
                    self.pops.push((0.05, 0.85)); // сброс газа в перекладке
                }
            }
        }
        if self.mode == Mode::Chase && self.still > 0.30 {
            let d = if self.slide.abs() > 0.2 { self.slide.signum() } else if self.rng.f() < 0.5 { 1.0 } else { -1.0 };
            let m = self.home();
            let r = (s * self.min_r.max(2.7)).min((m.x1 - m.x0) / 4.0 - s * 0.5).min((m.y1 - m.y0) / self.ky / 2.0 - s).max(s * 1.6);
            let axis = [-self.phi.sin(), self.phi.cos()];
            let q = self.eight_center(c, axis, r);
            let dist = (q[0] - self.x).hypot(q[1] - self.y);
            let to = wrap((q[1] - self.y).atan2(q[0] - self.x) - self.phi);
            // поймали середину: ставим первый круг
            if dist < s * 0.9 + self.v * 0.12 || (dist < s * 2.2 && to.abs() > 1.2) {
                self.anchor = q; self.target = c; self.radius = r; self.dir = d; self.angle = 1.0;
                self.center = [q[0] + axis[0] * r * d, q[1] + axis[1] * r * d];
                self.set(Mode::Eight, 0.0);
            } else { self.target = q; return; }
        }
        if self.mode == Mode::Chase { self.target = [c[0] + self.cur_v[0] * 0.12, c[1] + self.cur_v[1] * 0.12]; }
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
                    else if drop { let d = self.dir; self.plan(&[d], true, i); }
                    else if self.timer <= 0.0 || swap {
                        let d = self.dir;
                        // чаще перекладка в другую сторону, иначе новая дуга туда же, иначе выход
                        let ok = if self.rng.f() < 0.8 { self.plan(&[-d], false, i) || self.plan(&[d], false, i) } else { self.plan(&[d], false, i) || self.plan(&[-d], false, i) };
                        if !ok { self.cruise(); self.dizzy = 0.8; }
                    }
                }
                Mode::Recover => if self.fits(self.x, self.y, s * 1.7 + self.pad) || self.timer <= 0.0 { self.cruise(); },
                Mode::Chase | Mode::Eight | Mode::Track | Mode::Manual => { self.cur = None; self.cruise(); }
            }
            if self.mode != Mode::Recover && !self.fits(self.x, self.y, s * if self.mode == Mode::Drift { 0.72 } else { 1.0 } + self.pad) && {
                let r = self.home(); // едем наружу?
                let (cx, cy) = ((r.x0 + r.x1) / 2.0 - self.x, (r.y0 + r.y1) / 2.0 / self.ky - self.y);
                self.phi.cos() * cx + self.phi.sin() * cy < 0.0 || self.mode != Mode::Drift
            } {
                let r = self.home();
                self.target = [(r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0 / self.ky];
                self.set(Mode::Recover, 1.8);
            }
        }

        // --- куда рулим и с какой скоростью ---
        self.kick = (self.kick - dt * 1.4).max(0.0);
        if drop { self.kick = 1.0; }
        let to = wrap((self.target[1] - self.y).atan2(self.target[0] - self.x) - self.phi);
        let tn = self.tune;
        let mut alat = self.lateral(i) * 0.62 * tn.speed.max(1.0);
        let (mut vt, want, bt);
        match self.mode {
            Mode::Park | Mode::Manual => { vt = 0.0; want = 0.0; bt = 0.0; }
            Mode::Cruise => {
                vt = s * (1.1 + 6.5 * i) * tn.speed;
                if to.abs() > 0.9 { vt = vt.min(s * 3.2); }
                want = to * 1.7; bt = self.omega * 0.07;
            }
            Mode::Recover => { vt = s * 2.6; want = if self.ghost { let k = self.v / (s * 1.8); (to * 3.0).clamp(-k, k) } else { to * 3.0 }; bt = self.omega * 0.05; alat = 11.0; }
            Mode::Feint => { vt = s * (3.0 + 2.5 * i); want = -self.dir * 1.5; bt = -self.dir * 0.22; }
            Mode::Chase => {
                let d = (self.target[0] - self.x).hypot(self.target[1] - self.y);
                vt = (d * 1.7 + 0.5 * self.cur_v[0].hypot(self.cur_v[1])).clamp(s * 2.0, s * (8.0 + 5.0 * i) * tn.speed.max(0.4));
                if to.abs() > 0.8 { vt = vt.min(s * 5.5); }
                want = if self.ghost { let k = self.v / (s * (self.min_r * 0.92).max(1.8)); (to * 3.2).clamp(-k, k) } else { to * 3.2 }; alat = 12.5;
                // курсор ушёл с прямой: срываем зад и держим занос, пока не довернём
                let need = if to.abs() < 0.13 { 0.0 } else { (to * 1.35).clamp(-1.0, 1.0) };
                self.slide += (need - self.slide) * lag(dt, if need.abs() > self.slide.abs() || need * self.slide < 0.0 { 0.10 } else { 0.50 });
                bt = self.slide * 0.98 * (self.v / (s * 2.6)).min(1.0);
            }
            Mode::Track => {
                let t = self.track.unwrap_or(Track { x: self.x, y: self.y, phi: self.phi, v: 0.0, omega: 0.0, beta: 0.0 });
                let (tc, ts) = (t.phi.cos(), t.phi.sin());
                let (dx, dy) = (self.x - t.x, self.y - t.y);
                let (along, lat) = (dx * tc + dy * ts, dy * tc - dx * ts);
                let off = wrap(t.phi - self.phi);
                let d = dx.hypot(dy);
                let waiting = along > 0.0 && lat.abs() < s * 2.2 && off.abs() < 1.2; // обогнал своё место: притормозить и дождаться
                let near = if waiting { 1.0 } else { let u = ((s * 4.2 - d) / (s * 2.6)).clamp(0.0, 1.0) * ((1.9 - off.abs()) / 0.7).clamp(0.0, 1.0); u * u * (3.0 - 2.0 * u) };
                // на месте: повторяем дугу ведущего и гасим мелкие ошибки
                let on_w = t.omega + 3.4 * off - 3.4 * lat / self.v.max(s * 2.0);
                let on_v = (t.v - 2.4 * along).clamp(s * 0.5 * (t.v / s).min(1.0), t.v + s * 5.0);
                // далеко: едем наперерез
                let lead = (d * 0.35).min(t.v * 0.6);
                let aim = wrap((t.y + ts * lead - self.y).atan2(t.x + tc * lead - self.x) - self.phi);
                let mut far_v = (d * 1.5 + t.v * 0.5).clamp(s * 1.5, s * (9.0 + 4.0 * i) * tn.speed.max(0.6));
                if aim.abs() > 0.8 { far_v = far_v.min(s * 4.2); }
                want = on_w * near + aim * 3.4 * (1.0 - near);
                vt = on_v * near + far_v * (1.0 - near);
                alat = 18.0 * (tn.speed * tn.speed).max(1.0);
                bt = (t.beta * near + (self.omega * 0.26).clamp(-0.85, 0.85) * (1.0 - near) * ((i - 0.3) * 4.0).clamp(0.0, 1.0)) * (self.v / (s * 2.2)).min(1.0);
                let ok = near > 0.9 && d < s * 1.1;
                self.locked += (ok as u8 as f32 - self.locked) * lag(dt, 0.35);
            }
            Mode::Drift | Mode::Eight => {
                // держим круг: касательная плюс поправка, если снесло наружу или внутрь
                let (rx, ry) = (self.x - self.center[0], self.y - self.center[1]);
                let e = (rx.hypot(ry) - self.radius) / self.radius;
                let tangent = ry.atan2(rx) + self.dir * std::f32::consts::FRAC_PI_2;
                let aim = tangent + self.dir * (e * 1.5).clamp(-0.7, 0.8);
                vt = self.drift_speed(i) * (1.0 + 0.06 * f.bass);
                want = self.dir * self.v / self.radius + 2.4 * wrap(aim - self.phi);
                alat = self.lateral(i) * 1.25 * (tn.speed * tn.speed).max(1.0);
                // водитель всё время чуть подрабатывает газом, угол дышит
                let live = 0.07 * (self.time * 2.3).sin() + 0.04 * (self.time * 5.1).sin() + 0.07 * f.bass * i;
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
        let slow = if self.mode == Mode::Park { 1.0 } else { self.dodge.1 };
        vt *= slow;
        let want = want + self.dodge.0 * if matches!(self.mode, Mode::Drift | Mode::Feint) { 0.7 } else { 1.0 };
        let drifting = matches!(self.mode, Mode::Drift | Mode::Eight) || (self.mode == Mode::Chase && self.slide.abs() > 0.35) || (tracking && bt.abs() > 0.3);

        // --- масса: разгон и торможение не мгновенные, занос съедает скорость ---
        let scrub = self.beta.abs().sin();
        if drifting { vt *= 1.0 - 0.10 * scrub; }
        let acc = if self.mode == Mode::Park { 3.4 } else if vt > self.v { (2.2 + 3.6 * i + 3.0 * self.kick) * if following { 1.7 } else { 1.0 } } else { (2.4 + 2.0 * scrub) * if following { 2.6 } else { 1.0 } } * s / tn.weight * tn.speed.max(1.0);
        let acc = if tracking { acc.max(s * 11.0) } else if slow < 0.9 { acc.max(s * 8.0) } else { acc };
        let dv = (vt - self.v).clamp(-acc * dt, acc * dt);
        self.v = (self.v + dv).max(0.0);

        // траектория: центростремительная сила ограничена и нарастает не сразу
        let lim = alat * s / self.v.max(s * 0.8);
        let want = want.clamp(-lim, lim) * (self.v / (s * 1.0)).min(1.0);
        self.omega += (want - self.omega) * lag(dt, if tracking { 0.10 } else if following { 0.20 } else if drifting { 0.30 } else { 0.22 } * tn.weight.sqrt());
        self.phi = wrap(self.phi + self.omega * dt);

        // кузов: момент инерции. Угол набирается и гасится с раскачкой, как при переносе веса
        let torque = ((13.0 * (bt - self.beta)) / tn.weight + 5.2 * (self.omega - self.yaw) / tn.weight.sqrt()).clamp(-15.0 / tn.weight, 15.0 / tn.weight);
        // в строю водитель заранее знает, что сделает ведущий, поэтому работает рулём резче
        let torque = if tracking { (30.0 * (bt - self.beta) + 8.5 * (self.omega - self.yaw)).clamp(-34.0, 34.0) } else { torque };
        self.yaw += torque * dt;
        self.beta = (self.beta + (self.yaw - self.omega) * dt).clamp(-1.45, 1.45);

        self.body(dt, i, dv, acc, drifting, beat, drop);
    }

    /// Общее для любой езды: сдвиг, края экрана, подвеска, колёса, выхлоп.
    fn body(&mut self, dt: f32, i: f32, dv: f32, acc: f32, drifting: bool, beat: bool, drop: bool) {
        let s = self.scale;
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
                let th = if out { wrap(th + wrap(to - th).clamp(-3.4 * dt, 3.4 * dt) * gas) } else { th };
                let (vf, vr) = (vx * th.cos() + vy * th.sin(), vy * th.cos() - vx * th.sin());
                let v = vf.hypot(vr);
                if vf >= 0.0 { self.v = v; self.beta = (-vr).atan2(vf); } else { self.v = -v; self.beta = vr.atan2(-vf); }
                if v < 1.0 { self.beta = 0.0; self.v = 0.0; }
                self.phi = wrap(th - self.beta);
            } else if (ox, oy) != (self.x, self.y) { self.v *= 1.0 - 2.5 * dt; }
        }

        // --- подвеска: крен и клевок с раскачкой ---
        let lat = (self.omega * self.v / s / 9.0).clamp(-1.3, 1.3);
        self.roll_v += ((lat - self.roll) * 60.0 - self.roll_v * 5.5) * dt;
        self.roll += self.roll_v * dt;
        let lon = -(dv / dt.max(1e-4) / s / 7.0).clamp(-1.0, 1.0);
        self.pitch_v += ((lon - self.pitch) * 70.0 - self.pitch_v * 6.0) * dt;
        self.pitch += self.pitch_v * dt;
        let steer = if self.beta.abs() > 0.25 { -self.beta * 0.85 } else { (self.omega * s * 1.2 / self.v.max(s)).atan() * 1.3 };
        self.steer += (steer.clamp(-0.72, 0.72) - self.steer) * lag(dt, 0.09);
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

    /// Ведёт человек. Кузов поворачивает руль, а скорость тянется за кузовом настолько, насколько держат шины:
    /// с газом и рулём задняя ось срывается, ручник срывает её сразу.
    fn manual(&mut self, dt: f32, i: f32, h: Hands) {
        let (s, tn) = (self.scale, self.tune);
        if self.mode != Mode::Manual { self.set(Mode::Manual, 0.0); self.track = None; self.cur = None; self.yaw = self.omega; }
        let mut th = self.phi + self.beta;
        // скорость в осях машины: вперёд и вправо
        let (mut vf, mut vr) = (self.v * self.beta.cos() / s, -self.v * self.beta.sin() / s);
        let (old, top) = (vf, 10.5 * tn.speed);
        if h.gas > 0.0 { vf += h.gas * if vf < 0.0 { 15.0 } else { 8.5 * (1.0 - vf / top).max(0.0) + 0.6 } * dt; }
        if h.brake > 0.0 { vf -= h.brake * if vf > 0.15 { 15.0 } else { 6.0 * (1.0 + vf / 4.0).max(0.0) } * dt; }
        vf -= vf * if h.hand { 0.75 } else if h.gas > 0.0 { 0.08 } else { 0.55 } * dt;
        if h.gas == 0.0 && h.brake == 0.0 && vf.abs() < 0.12 { vf = 0.0; }
        // руль: чем быстрее, тем шире дуга; в заносе и с ручником кузов вертится охотнее
        let sliding = (vr.abs() / (vf.abs() + 1.0)).min(1.0) * tn.drift.min(1.2);
        let turn = (vf / 1.35).clamp(-2.9, 2.9) / (1.0 + (vf.abs() - 5.0).max(0.0) * 0.045);
        let want = h.steer * turn * (1.0 + 0.45 * sliding + if h.hand { 0.55 } else { 0.0 });
        self.yaw += (want - self.yaw) * lag(dt, if h.hand { 0.13 } else { 0.17 } * tn.weight.sqrt());
        th = wrap(th + self.yaw * dt);
        // кузов повернулся, а машина ещё летит туда же, куда летела
        let (sn, cs) = (self.yaw * dt).sin_cos();
        (vf, vr) = (vf * cs + vr * sn, vr * cs - vf * sn);
        let push = h.gas * (h.steer.abs() * 0.75 + sliding * 0.6).min(1.0) * ((vf - 3.0) / 3.0).clamp(0.0, 1.0) * tn.drift.min(1.5);
        let grip = if h.hand { 0.9 } else { 7.5 - 5.9 * push.min(1.0) } / tn.weight.powf(0.35);
        let lost = vr * lag(dt, 1.0 / grip);
        vr -= lost;
        // то, что шины погасили поперёк, отчасти возвращается вперёд: занос не съедает весь ход
        if vf > 0.5 { vf = (vf + lost.abs() * 0.55 * h.gas).min(top * 1.05); }
        let v = vf.hypot(vr);
        if vf >= -0.05 { self.v = v * s; self.beta = (-vr).atan2(vf.max(0.0)); } else { self.v = -v * s; self.beta = vr.atan2(-vf); }
        if v < 0.02 { self.beta = 0.0; self.v = 0.0; }
        self.phi = wrap(th - self.beta);
        self.omega = self.yaw;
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
        self.steer += (h.steer * 0.62 - self.steer) * lag(dt, 0.05);
        if h.brake > 0.0 && old > 0.1 || h.hand { self.brake += (1.0 - self.brake) * lag(dt, 0.03); }
    }
    pub fn bang(&mut self) { if self.since_pop > 0.12 { self.since_pop = 0.0; let p = self.rng.r(0.95, 1.35); self.pops.push((0.0, p)); } }

    fn pops(&mut self, dt: f32, i: f32, beat: bool, drop: bool) {
        if self.mute {}
        else if drop { for k in 0..4 { let p = self.rng.r(1.25, 1.55); self.pops.push((k as f32 * 0.12, p)); } self.since_pop = 0.0; }
        else if beat && i > 0.48 && self.since_pop > 0.26 && self.rng.f() < self.tune.fire_rate && self.mode != Mode::Park {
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
        self.smoke.push(Smoke { x: p[0], y: p[1], z: s * 0.05, vx: v[0] + a * s, vy: v[1] + b * s, vz: s * 0.25, r0: r0 * s, r1: r1 * s * c, age: 0.0, life: life * c, rot: d, vr: e, tex, dens });
    }

    fn effects(&mut self, dt: f32, i: f32) {
        let s = self.scale;
        let t = self.time;
        for p in &mut self.smoke {
            p.age += dt;
            // завихрения двух масштабов: поле без источников, дым крутит, а не раздувает
            let (x, y) = (p.x / s, p.y / s);
            let (a, b) = (0.9 * x + 0.5 * t, 1.1 * y - 0.4 * t);
            let (c, d) = (2.3 * x - 0.9 * y - 0.8 * t, 1.9 * y + 0.7 * x + 0.6 * t);
            let cx = -1.1 * a.sin() * b.sin() * 0.40 - 1.9 * c.sin() * d.sin() * 0.13;
            let cy = -0.9 * a.cos() * b.cos() * 0.40 - 2.3 * c.cos() * d.cos() * 0.13;
            let k = lag(dt, 0.42);
            p.vx += ((cx + 0.16) * s - p.vx) * k; // лёгкий ветер
            p.vy += ((cy - 0.10) * s - p.vy) * k;
            p.x += p.vx * dt; p.y += p.vy * dt; p.z += p.vz * dt;
            p.rot += p.vr * dt;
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
            // дым выбивает назад крутящимся колесом, дальше его подхватывает воздух
            self.emit += dt * slip * (38.0 + 34.0 * i) * self.tune.smoke;
            while self.emit > 1.0 {
                self.emit -= 1.0;
                let k = (self.rng.f() > 0.25 + 0.5 * outer[0]) as usize;
                let u = self.rng.f();
                let p = [l[k][0] + (wheels[k][0] - l[k][0]) * u, l[k][1] + (wheels[k][1] - l[k][1]) * u];
                let throw = self.rng.r(1.2, 3.2) * s;
                let v = [self.phi.cos() * self.v * 0.22 - cs * throw, self.phi.sin() * self.v * 0.22 - sn * throw];
                let (r1, life, dens) = (self.rng.r(0.75, 1.25), self.rng.r(1.7, 2.9), self.rng.r(0.30, 0.55) * (0.5 + 0.5 * slip));
                self.puff(p, v, 0.15, r1, life, dens);
            }
        }
        self.last_wheels = Some(wheels);
        self.last_heading = th;
    }

    pub fn idle(&self) -> bool {
        !self.woken() && self.mode == Mode::Park && self.v == 0.0 && self.smoke.is_empty() && self.flames.is_empty() && self.sparks.is_empty() && self.pops.is_empty()
            && self.beta.abs() < 0.01 && self.lights < 0.01 && self.brake < 0.01 && self.roll.abs() < 0.01 && self.pitch.abs() < 0.01
    }

    /// Курсором только что двинули (или слежение только включили).
    pub fn woken(&self) -> bool {
        match (self.cursor_in, self.cur) { (Some(a), Some(b)) => (a[0] - b[0]).abs() + (a[1] - b[1] * self.ky).abs() > 1.0, (Some(_), None) => true, _ => false }
    }

    pub fn omega(&self) -> f32 { self.omega }
    pub fn turn_radius(&self) -> f32 { self.radius }
    pub fn pop_in(&mut self, delay: f32, power: f32) { self.pops.push((delay, power)); }
    /// Сменился режим: забыть старый манёвр и выбрать новый.
    pub fn regroup(&mut self) {
        self.track = None; self.locked = 0.0; self.cur = None; self.pad = 0.0; self.min_r = 0.0; self.carousel = false;
        if self.mode != Mode::Park { self.cruise(); }
    }
    /// Столкнулись на одной дуге: бросить её и уйти в сторону.
    pub fn bail(&mut self, from: [f32; 2]) {
        if self.mode == Mode::Drift && self.in_mode > 0.3 { self.cruise(); self.leave(from); }
    }
    /// Отпустили руль: дальше едет сама.
    pub fn release(&mut self) {
        self.hands = None; self.human = false; self.mute = false;
        if self.v < 0.0 { self.v = -self.v; self.phi = wrap(self.phi + std::f32::consts::PI); self.beta = 0.0; self.v *= 0.2; }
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

    /// Поставить на место и сразу ехать; всё, что летело вокруг, забыть.
    pub fn place(&mut self, p: [f32; 2], phi: f32, v: f32) {
        (self.x, self.y, self.phi, self.v) = (p[0], p[1], phi, v);
        self.beta = 0.0; self.yaw = 0.0; self.omega = 0.0; self.last_wheels = None; self.track = None; self.cur = None;
        self.smoke.clear(); self.sparks.clear(); self.flames.clear(); self.skids.clear();
    }
    /// Камера поехала: сдвинуть машину вместе со всем, что вокруг неё летает.
    pub fn shift(&mut self, d: [f32; 2]) {
        self.x += d[0]; self.y += d[1];
        for p in &mut self.smoke { p.x += d[0]; p.y += d[1]; }
        for p in &mut self.flames { p.x += d[0]; p.y += d[1]; }
        for p in &mut self.sparks { p.x += d[0]; p.y += d[1]; p.px += d[0]; p.py += d[1]; }
        for w in self.last_wheels.iter_mut().flatten() { w[0] += d[0]; w[1] += d[1]; }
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
