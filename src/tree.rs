//! Маршрут Christmas: ёлка посередине и гирлянды от неё к машинам.
//! Здесь путь машин (наматывают гирлянду, обходят ёлку вплотную, разматывают обратно), качание ёлки, верёвки и свет.
use crate::audio::Features;
use crate::game::Label;
use crate::scene::{over, Band, IRect};
use crate::sim::{Rng, Sim, Track};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

const TURNS: f32 = 3.3;    // оборотов от полной длины до упора, последний вплотную к ёлке
const CLOSE: f32 = 3.5;   // насколько близко подъезжают, в полудлинах машины
const TALL: f32 = 4.25;     // рост ёлки
const STEP: f32 = 0.36;    // расстояние между лампочками
const DT: f32 = 1.0 / 60.0;
const BEND: f32 = 1.25;     // как гнётся ёлка: 1 целиком от горшка, больше только верхушкой
const TILT: f32 = 0.55;     // наклон к нам и от нас сверху виден слабее, чем вбок
fn wrap(a: f32) -> f32 { (a + PI).rem_euclid(TAU) - PI }
fn smooth(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }

/// Качание туда и обратно. psi: сколько намотано, со знаком стороны; 0 значит гирлянда размотана целиком.
/// Дальняя точка проезжается насквозь (там намотка сменяет размотку сама), а у ёлки машина разворачивается заносом.
pub struct Swing { half: Vec<[f32; 2]>, far: f32, near: f32, vin: f32, pub at: [f32; 2], pub u: f32, pub turn: f32, pub go: bool, pub wait: f32 }
impl Swing {
    pub fn new(at: [f32; 2], far: f32, s: f32) -> Swing {
        let far = far.max(s * 2.9);
        let near = (s * CLOSE).min(far - s * 0.2);
        let mut w = Swing { half: vec![], far, near, vin: 1.0, at, u: 0.0, turn: 0.0, go: false, wait: 0.0 };
        // скорость по сцеплению, на концах полная остановка
        const N: usize = 4000;
        let top = TURNS * TAU;
        let d = 2.0 * top / N as f32;
        let psi = |i: usize| -top + d * i as f32;
        let fast = |r: f32| (8.0 * s * r).sqrt().min(6.6 * s);
        w.vin = fast(near);
        let len: Vec<f32> = (0..N).map(|i| { let (r, q) = w.r(psi(i) + d / 2.0); r.hypot(q) * d }).collect();
        let mut v: Vec<f32> = (0..=N).map(|i| fast(w.r(psi(i)).0)).collect();
        (v[0], v[N]) = (0.0, 0.0);
        let a2 = 2.0 * 6.0 * s;
        for i in 0..N { v[i + 1] = v[i + 1].min((v[i] * v[i] + a2 * len[i]).sqrt()); }
        for i in (0..N).rev() { v[i] = v[i].min((v[i + 1] * v[i + 1] + a2 * len[i]).sqrt()); }
        let mut t = vec![0.0f32];
        for i in 0..N { t.push(t[i] + 2.0 * len[i] / (v[i] + v[i + 1])); }
        let (m, mut j) = ((t[N] / DT) as usize, 0);
        w.half = (0..=m).map(|k| {
            let q = t[N] * k as f32 / m as f32;
            while j + 1 < N && t[j + 1] < q { j += 1; }
            let f = ((q - t[j]) / (t[j + 1] - t[j]).max(1e-6)).clamp(0.0, 1.0);
            // у самых концов ход растёт равномерно, значит путь растёт как квадрат времени
            let g = if j == 0 { f * f } else if j == N - 1 { 1.0 - (1.0 - f) * (1.0 - f) } else { f };
            [psi(j) + d * g, v[j] + (v[j + 1] - v[j]) * f]
        }).collect();
        w.u = w.time() / 2.0;
        w
    }
    /// Расстояние до ёлки и как быстро оно меняется с намоткой.
    fn r(&self, psi: f32) -> (f32, f32) {
        let m = TURNS * TAU - TAU * 1.05;
        let x = (psi.abs() / m).min(1.0);
        // каждый виток съедает одинаковый кусок гирлянды, поэтому сближаются равномерно, только начало и конец скруглены
        const E: f32 = 0.16;
        let (g, d) = if x < E { (x * x / (2.0 * E), x / E) } else if x > 1.0 - E { let y = 1.0 - x; (1.0 - E - y * y / (2.0 * E), y / E) } else { (x - E / 2.0, 1.0) };
        let (g, d) = (g / (1.0 - E), d / (1.0 - E));
        (self.far + (self.near - self.far) * g, (self.near - self.far) * d / m * psi.signum())
    }
    fn time(&self) -> f32 { (self.half.len() - 1) as f32 * DT }
    /// Намотка, скорость и сторона.
    fn now(&self) -> (f32, f32, f32) {
        let t = self.time();
        let u = self.u.rem_euclid(2.0 * t);
        let (u, dir) = if u < t { (u, 1.0) } else { (u - t, -1.0) };
        let i = ((u / DT) as usize).min(self.half.len() - 2);
        let f = (u / DT - i as f32).clamp(0.0, 1.0);
        let (a, b) = (self.half[i], self.half[i + 1]);
        ((a[0] + (b[0] - a[0]) * f) * dir, a[1] + (b[1] - a[1]) * f, dir)
    }
    /// Начать с той стороны ёлки, где машина, и в ту сторону, куда она едет.
    pub fn start(&mut self, c: &Sim) {
        let (x, y) = (c.x - self.at[0], c.y - self.at[1]);
        self.turn = y.atan2(x);
        let side = x * c.phi.sin() - y * c.phi.cos();
        self.u = self.time() * if side >= 0.0 { 0.5 } else { 1.5 };
    }
    /// Пока не все на местах, ездят по внешнему кругу и гирлянду не наматывают.
    pub fn step(&mut self, dt: f32) {
        if self.go { self.u = (self.u + dt).rem_euclid(2.0 * self.time()); }
        else { let (_, v, d) = self.now(); self.turn = wrap(self.turn + d * v / self.far * dt); self.wait += dt; }
    }
    pub fn psi(&self) -> f32 { self.now().0 }
    /// Разворот у ёлки: насколько он близко, 0..1.
    pub fn flip(&self) -> f32 { 1.0 - (self.now().1 / self.vin).min(1.0) }
    /// Место машины k из n. rate: насколько быстро идёт время, lean: насколько боком едут.
    pub fn place(&self, k: usize, n: usize, rate: f32, lean: f32) -> Track {
        let (psi, v, dir) = self.now();
        let (r, q) = self.r(psi);
        let th = self.turn + psi + TAU * k as f32 / n as f32;
        let phi = wrap(th + (r * dir).atan2(q * dir));
        let w = dir * v / r.hypot(q);
        // у ёлки едут ровнее, а в конце зад уходит, пока машина не встанет к ёлке носом: оттуда же начинается путь обратно
        let own = lean * (0.50 + 0.22 * ((r - self.near) / (self.far - self.near).max(1.0)).clamp(0.0, 1.0));
        let k = self.flip();
        let b = own + (FRAC_PI_2 - own) * k * k * (2.0 - k);
        Track { x: self.at[0] + r * th.cos(), y: self.at[1] + r * th.sin(), phi, v: v * rate, omega: w * rate, beta: b * dir, bend: 0.0, yaw: w * rate, turn: 0.0, acc: 0.0 }
    }
}

/// Лампочка на картинке: место и размер в точках картинки, чистый цвет.
#[derive(Clone, Copy)]
pub struct Bulb { pub x: f32, pub y: f32, pub col: [f32; 3] }
/// Найти на картинке огоньки: яркие точки с цветным ореолом. near: как близко они бывают друг к другу.
pub fn bulbs(px: &[[f32; 4]], w: usize, h: usize, near: usize) -> Vec<Bulb> {
    let m = near as i32;
    let val = |x: i32, y: i32| -> [f32; 4] { if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 { [0.0; 4] } else { px[y as usize * w + x as usize] } };
    let power: Vec<f32> = (0..w * h).map(|i| {
        let (x, y) = ((i % w) as i32, (i / w) as i32);
        if px[i][3] < 200.0 || px[i][0].max(px[i][1]).max(px[i][2]) < 150.0 { return 0.0; }
        let r = (m / 2).max(1);
        let mut s = 0.0;
        for b in -r..=r { for a in -r..=r { let p = val(x + a, y + b); s += p[0].max(p[1]).max(p[2]) / (1.0 + (a * a + b * b) as f32); } }
        s
    }).collect();
    let mut out = vec![];
    for y in 0..h as i32 { for x in 0..w as i32 {
        let me = power[y as usize * w + x as usize];
        if me <= 0.0 { continue; }
        let top = (-m..=m).all(|b| (-m..=m).all(|a| {
            if (a, b) == (0, 0) || x + a < 0 || y + b < 0 || x + a >= w as i32 || y + b >= h as i32 { return true; }
            let o = power[(y + b) as usize * w + (x + a) as usize];
            o < me || o == me && (b, a) > (0, 0)
        }));
        if !top { continue; }
        // цвет берём из ореола: сама середина почти белая
        let (mut c, mut k) = ([0f32; 3], 0.0);
        for b in -m..=m { for a in -m..=m {
            let p = val(x + a, y + b);
            let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
            let g = (hi - lo) * (hi - lo) / 255.0;
            for i in 0..3 { c[i] += p[i] * g; }
            k += g;
        } }
        if k < 40.0 * (m * m) as f32 { continue; } // снег и блики на стекле
        let c = c.map(|v| v / k);
        let lo = c[0].min(c[1]).min(c[2]) * 0.75;
        let hi = (c[0].max(c[1]).max(c[2]) - lo).max(1.0);
        out.push(Bulb { x: x as f32 + 0.5, y: y as f32 + 0.5, col: c.map(|v| (v - lo) / hi * 255.0) });
    } }
    out
}
/// Как горит лампочка номер i: каждая переливается сама, под удар вспыхивает каждая третья.
pub fn shine(i: usize, t: f32, beats: u32, hit: f32) -> f32 {
    let own = 0.5 + 0.5 * (t * (1.5 + (i * 7 % 11) as f32 * 0.17) + i as f32 * 2.4).sin();
    let on = (i as u32).wrapping_mul(2654435761).wrapping_shr(7).wrapping_add(beats) % 3 == 0;
    (0.32 + 0.68 * own * own + if on { hit * 0.6 } else { 0.0 }).min(1.0)
}

/// Пятно света: середина, радиус, цвет, сила 0..1.
#[derive(Clone, Copy)]
pub struct Spot { pub x: f32, pub y: f32, pub r: f32, pub col: [f32; 3], pub a: f32 }
impl Spot {
    /// Ореол, в середине раскалённая добела точка.
    pub fn draw(&self, out: &mut Band) {
        let r = self.r;
        let mut q = IRect::EMPTY; q.add(self.x - r, self.y - r, self.x + r, self.y + r);
        let q = out.clip(q);
        for y in q.y0..q.y1 { for x in q.x0..q.x1 {
            let (dx, dy) = ((x as f32 + 0.5 - self.x) / r, (y as f32 + 0.5 - self.y) / r);
            let d = dx * dx + dy * dy;
            if d >= 1.0 { continue; }
            let k = (1.0 - d) * (1.0 - d);
            let a = (0.72 * k * k + 0.70 * (1.0 - d * 9.0).max(0.0)).min(1.0) * self.a;
            let a8 = (a * 255.0) as u32;
            if a8 == 0 { continue; }
            let white = (1.0 - d * 14.0).max(0.0) * 0.85;
            let c = |v: f32| (((v + (255.0 - v) * white) * a) as u32).min(a8);
            over(out.px(x, y), a8 << 24 | c(self.col[0]) << 16 | c(self.col[1]) << 8 | c(self.col[2]));
        } }
    }
}

/// Всё, что рисуется поверх машин: провода, ёлка, витки на ней и огни.
#[derive(Default)]
pub struct Garland { pub free: Vec<(Vec<[f32; 2]>, f32, f32)>, pub wound: Vec<(Vec<[f32; 2]>, f32, f32)>, pub tree: Option<Label>, pub spots: Vec<Spot>, pub thick: f32 }
impl Garland {
    pub fn bounds(&self, mut add: impl FnMut(f32, f32, f32, f32)) {
        for (p, ..) in self.free.iter().chain(&self.wound) { for q in p.windows(2) {
            add(q[0][0].min(q[1][0]) - 3.0, q[0][1].min(q[1][1]) - 3.0, q[0][0].max(q[1][0]) + 3.0, q[0][1].max(q[1][1]) + 3.0);
        } }
        if let Some(l) = &self.tree { add(l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h()) as f32); }
        for s in &self.spots { add(s.x - s.r, s.y - s.r, s.x + s.r, s.y + s.r); }
    }
    pub fn wires(&self, out: &mut Band, wound: bool) {
        for (p, a, w) in if wound { &self.wound } else { &self.free } { for q in p.windows(2) {
            let w = self.thick * w;
            let (a0, b0) = (q[0], q[1]);
            let (dx, dy) = (b0[0] - a0[0], b0[1] - a0[1]);
            let l2 = (dx * dx + dy * dy).max(1e-4);
            let m = w * 0.8 + 1.0;
            let mut r = IRect::EMPTY; r.add(a0[0].min(b0[0]) - m, a0[1].min(b0[1]) - m, a0[0].max(b0[0]) + m, a0[1].max(b0[1]) + m);
            let r = out.clip(r);
            for y in r.y0..r.y1 { for x in r.x0..r.x1 {
                let (px, py) = (x as f32 + 0.5 - a0[0], y as f32 + 0.5 - a0[1]);
                let u = (px * dx + py * dy) / l2;
                if !(0.0..1.0).contains(&u) { continue; } // звенья встык, без двойного слоя на стыках
                let d = (px - dx * u).hypot(py - dy * u);
                let k = ((w * 0.8 + 0.5 - d).clamp(0.0, 1.0) * a * 200.0) as u32;
                if k > 0 { over(out.px(x, y), crate::scene::premul([10, 30, 20], k)); }
                // внутри светлая жила: видна и на тёмном столе, и витком на ветках
                let k = ((w * 0.35 + 0.4 - d).clamp(0.0, 1.0) * a * if wound { 215.0 } else { 150.0 }) as u32;
                if k > 0 { over(out.px(x, y), crate::scene::premul([255, 214, 128], k)); }
            } }
        } }
    }
    pub fn lights(&self, out: &mut Band) { for s in &self.spots { s.draw(out); } }
}

pub const COLORS: [[f32; 3]; 5] = [[255.0, 40.0, 32.0], [255.0, 176.0, 30.0], [40.0, 235.0, 80.0], [50.0, 120.0, 255.0], [225.0, 60.0, 255.0]];

/// Намотка одной машины: сколько намотано и под каким углом гирлянда привязана.
#[derive(Clone, Copy, Debug)]
pub struct Wind { pub psi: f32, pub from: f32 }

const LINKS: usize = 18;
struct Rope { p: Vec<[f32; 2]>, old: Vec<[f32; 2]>, a: f32, last: Wind, loose: f32, slack: bool } // loose: 1 висит свободно, 0 натянута

pub struct Tree {
    key: [i32; 4], at: [f32; 2], s: f32, // середина и полудлина машины
    w: usize, h: usize, wide: Vec<f32>, pic: Vec<[f32; 4]>, bulbs: Vec<Bulb>, // ёлка нужного размера и её огни
    pool: Label, lean: [f32; 2], lean_v: [f32; 2], stir: f32, // свет на земле, наклон верхушки, дрожь веток
    ropes: Vec<Rope>, t: f32, beats: u32, hit: f32, bass: f32, shown: f32, rng: Rng, lit: f32,
}
impl Tree {
    pub fn new(place: [f32; 4]) -> Tree {
        let [x, y, _, s] = place;
        let c = crate::stage::load(include_bytes!("../assets/stage/tree.png"));
        let h = (s * TALL).round().max(24.0) as usize;
        let w = (h * c.w / c.h).max(8);
        let pic: Vec<[f32; 4]> = c.cut(0, c.w, w, h, false).iter().map(|v| [(v >> 16 & 255) as f32, (v >> 8 & 255) as f32, (v & 255) as f32, (v >> 24) as f32]).collect();
        // огни ищем на большой картинке, там они чёткие
        let k = h as f32 / c.h as f32;
        let bulbs = bulbs(&c.px, c.w, c.h, 9).into_iter().map(|b| Bulb { x: b.x * k, y: b.y * k, ..b }).collect();
        // половина ширины по высоте: по ней ложатся витки. Берём не концы веток, а чуть глубже
        let row = |y: usize| { let v: Vec<f32> = (0..w).filter(|x| pic[y * w + x][3] > 128.0).map(|x| (x as f32 + 0.5 - w as f32 / 2.0).abs()).collect(); v.iter().copied().fold(0.0, f32::max) };
        let raw: Vec<f32> = (0..h).rev().map(row).collect();
        let m = h / 16 + 1;
        let wide = (0..h).map(|i| { let q = &raw[i.saturating_sub(m)..(i + m + 1).min(h)]; q.iter().sum::<f32>() / q.len() as f32 * 0.96 }).collect();
        // на земле: тень у горшка и разноцветный отсвет вокруг
        let r = s * 2.9;
        let n = (r * 2.0) as usize;
        let mut noise = Rng(0x51ed);
        let px = (0..n * n).map(|i| {
            let (u, v) = (((i % n) as f32 + 0.5) / r - 1.0, ((i / n) as f32 + 0.5) / r - 1.0);
            let d = u.hypot(v);
            if d >= 1.0 { return 0; }
            let (mut c, mut k) = ([0f32; 3], 0.0);
            for (j, q) in COLORS.iter().enumerate() {
                let t = j as f32 * TAU / 5.0 + 0.6;
                let g = (-((u - 0.45 * t.cos()).powi(2) + (v - 0.45 * t.sin()).powi(2)) * 7.0).exp();
                for e in 0..3 { c[e] += q[e] * g; }
                k += g;
            }
            let a = ((1.0 - d).powf(1.6) * 0.62 * 255.0 + noise.f() - 0.5).max(0.0);
            let light = crate::scene::premul(c.map(|v| (v / k.max(1e-4)).min(255.0) as u32), a as u32);
            let e = ((u - 0.05) / 0.34).hypot((v - 0.72) / 0.13);
            let mut p = light;
            over(&mut p, ((smooth(1.0 - e) * 130.0) as u32) << 24);
            p
        }).collect();
        let pool = Label { x: (x - r) as i32, y: (y - r) as i32, w: n as i32, px: Arc::new(px), a: 0.0 };
        Tree { key: Self::key(place), at: [x, y], s, w, h, wide, pic, bulbs, pool, lean: [0.0; 2], lean_v: [0.0; 2], stir: 0.0, ropes: vec![], t: 0.0, beats: 0, hit: 0.0, bass: 0.0, shown: 0.0, rng: Rng(0xfeed), lit: 1.0 }
    }
    fn key(p: [f32; 4]) -> [i32; 4] { [p[0] as i32, p[1] as i32, p[2] as i32, (p[3] * 10.0) as i32] }
    pub fn fits(&self, place: [f32; 4]) -> bool { self.key == Self::key(place) }
    pub fn gone(&self) -> bool { self.shown <= 0.0 }
    pub fn lean(&self) -> [f32; 2] { self.lean }

    /// Точка ёлки (доли ширины от оси, доли высоты от земли) на экране с учётом наклона.
    fn spot(&self, x: f32, up: f32) -> [f32; 2] {
        let k = up.max(0.0).powf(BEND) * self.h as f32;
        [self.at[0] + x + self.lean[0] * k, self.at[1] + self.h as f32 * (0.5 - up) + self.lean[1] * k * TILT]
    }
    /// Высота витка: чем больше намотано, тем выше, и половина ширины ёлки там.
    fn coil(&self, turned: f32, k: usize) -> (f32, f32) {
        let up = 0.20 + 0.44 * (turned.abs() / (TURNS * TAU)).min(1.0) + 0.022 * k as f32;
        (up, self.wide[((up * self.h as f32) as usize).min(self.h - 1)])
    }
    fn wrapped(&self, ang: f32, turned: f32, k: usize) -> [f32; 2] {
        let (up, w) = self.coil(turned, k);
        let p = self.spot(w * ang.cos(), up);
        [p[0], p[1] + w * 0.26 * ang.sin()]
    }

    pub fn step(&mut self, dt: f32, f: &Features, on: bool, cars: &[Sim], winds: &[Option<Wind>]) {
        self.shown = (self.shown + if on { dt / 0.7 } else { -dt / 0.4 }).clamp(0.0, 1.0);
        if !f.silent || self.shown < 1.0 { self.t += dt; }
        if f.beats != self.beats { self.beats = f.beats; self.hit = 1.0; }
        self.hit *= (-dt / 0.16).exp();
        self.bass += (f.bass - self.bass) * (1.0 - (-dt / 0.08).exp());
        self.lit += (if f.silent { 0.75 } else { 1.0 } - self.lit) * (1.0 - (-dt / 0.6).exp());
        let s = self.s;
        while self.ropes.len() < cars.len() { self.ropes.push(Rope { p: vec![], old: vec![], a: 0.0, last: Wind { psi: 0.0, from: 0.0 }, loose: 1.0, slack: true }); }
        self.ropes.truncate(cars.len());
        // --- гирлянды: лёгкая цепочка, которая волочится за машиной и отстаёт от неё в поворотах
        let (mut pull, mut shake) = ([0f32; 2], 0.0f32);
        for (k, c) in cars.iter().enumerate() {
            let now = if on { winds.get(k).copied().flatten() } else { None };
            let mut r = std::mem::replace(&mut self.ropes[k], Rope { p: vec![], old: vec![], a: 0.0, last: Wind { psi: 0.0, from: 0.0 }, loose: 1.0, slack: true });
            if let Some(w) = now {
                if (w.psi - r.last.psi).abs() > 1.0 || wrap(w.from - r.last.from).abs() > 0.5 { r.a = 0.0; r.p.clear(); }
                r.last = w;
            }
            r.a = (r.a + if now.is_some() { dt / 0.8 } else { -dt / 0.35 }).clamp(0.0, 1.0);
            let (hs, hc) = c.heading().sin_cos();
            let hook = [c.x - hc * 0.22 * s, (c.y - hs * 0.22 * s) * c.ky];
            let (a, turned) = self.contact(&r.last, hook);
            let root = self.wrapped(a, turned, k);
            if r.a <= 0.0 { r.p.clear(); }
            else {
                let d = [hook[0] - root[0], hook[1] - root[1]];
                if r.p.len() != LINKS + 1 { r.p = (0..=LINKS).map(|i| { let u = i as f32 / LINKS as f32; [root[0] + d[0] * u, root[1] + d[1] * u] }).collect(); r.old = r.p.clone(); }
                // --- натяжение: на ходу гирлянда струной, на развороте провисает и потом натягивается рывком
                let v = c.v / s;
                let want = (1.0 - v / 3.6).clamp(0.0, 1.0);
                r.loose += (want - r.loose) * (1.0 - (-dt / if want > r.loose { 0.12 } else { 0.07 }).exp());
                let l = d[0].hypot(d[1]).max(1.0);
                let out = [d[0] / l, d[1] / l];
                if r.loose > 0.55 { r.slack = true; }
                if r.slack && r.loose < 0.18 { r.slack = false; for e in 0..2 { self.lean_v[e] += out[e] * 0.55 * r.a / (cars.len() as f32).sqrt(); } }
                let link = l * (1.002 + 0.075 * r.loose * r.loose) / LINKS as f32;
                let keep = (-dt * 7.0).exp();
                for i in 0..=LINKS {
                    let p = r.p[i];
                    for e in 0..2 { r.p[i][e] += (p[e] - r.old[i][e]) * keep; }
                    r.old[i] = p;
                }
                // провод держит длину: чем туже, тем меньше ему позволено выгибаться
                for _ in 0..36 {
                    r.p[0] = root; r.p[LINKS] = hook;
                    for i in 0..LINKS {
                        let v = [r.p[i + 1][0] - r.p[i][0], r.p[i + 1][1] - r.p[i][1]];
                        let l = v[0].hypot(v[1]).max(1e-3);
                        let m = (l - link) / l * 0.5;
                        for e in 0..2 { r.p[i][e] += v[e] * m; r.p[i + 1][e] -= v[e] * m; }
                    }
                }
                // натяжение выпрямляет: тугая почти прямая, свободная висит дугой
                let straight = 1.0 - (-dt * 16.0 * (1.0 - r.loose).powi(2)).exp();
                for i in 1..LINKS { let u = i as f32 / LINKS as f32; for e in 0..2 { r.p[i][e] += (root[e] + d[e] * u - r.p[i][e]) * straight; } }
                (r.p[0], r.p[LINKS]) = (root, hook);
                // тянет ёлку к машине. Чем выше намотано, тем длиннее рычаг и сильнее наклон
                let (up, _) = self.coil(turned, k);
                let far = l / s;
                let force = (1.0 - r.loose) * (0.55 + 0.45 * (v * v / far.max(2.0) / 7.0).min(1.6)) + 0.12;
                let live = 1.0 + 0.10 * (self.t * 2.3 + k as f32 * 2.1).sin() + if cars.len() > 1 { 0.35 * (self.t * 1.1 + k as f32 * 2.4).sin() } else { 0.0 };
                for e in 0..2 { pull[e] += out[e] * force * live * (0.45 + 0.95 * up) * r.a; }
            }
            // от близкой машины дрожит земля
            let far = (c.x - self.at[0]).hypot(c.y * c.ky - self.at[1]) / s;
            if on { shake += (c.v / s / 5.0).min(1.3) * (CLOSE / far.max(2.0)).powi(2); }
            self.ropes[k] = r;
        }
        // --- ёлка: гибкая палка, её тянут гирлянды и трясёт земля
        let n = (cars.len().max(1) as f32).sqrt();
        shake /= n;
        self.stir += (shake.min(1.6) - self.stir) * (1.0 - (-dt / 0.15).exp());
        for _ in 0..3 {
            let dt = dt / 3.0;
            for e in 0..2 {
                let force = pull[e] / n * 17.0 + (self.rng.f() - 0.5) * self.stir * 34.0;
                self.lean_v[e] += (force - self.lean[e] * 95.0 - self.lean_v[e] * 2.6) * dt;
                self.lean[e] = (self.lean[e] + self.lean_v[e] * dt).clamp(-0.30, 0.30);
            }
        }
        if self.stir < 0.004 { self.stir = 0.0; if self.lean_v[0].hypot(self.lean_v[1]) < 0.002 { self.lean_v = [0.0; 2]; } }
    }
    /// Где гирлянда сходит с ёлки: угол и сколько до этого места намотано.
    fn contact(&self, w: &Wind, hook: [f32; 2]) -> (f32, f32) {
        let far = (hook[0] - self.at[0]).hypot(hook[1] - self.at[1]).max(1.0);
        let (_, r) = self.coil(w.psi, 0);
        // пока машина не зашла за бок ёлки, гирлянда идёт к ней прямо от узла, дальше ложится по кругу
        let turned = (w.psi.abs() - (r / far).min(0.95).acos()).max(0.0) * w.psi.signum();
        (w.from + turned, turned)
    }
    /// Точка экрана закрыта ёлкой.
    fn hides(&self, p: [f32; 2]) -> bool {
        let up = 0.5 - (p[1] - self.at[1]) / self.h as f32;
        if !(0.0..1.0).contains(&up) { return false; }
        (p[0] - self.spot(0.0, up)[0]).abs() < self.wide[((up * self.h as f32) as usize).min(self.h - 1)]
    }
    pub fn still(&self) -> bool {
        (self.shown <= 0.0 || self.shown >= 1.0) && self.stir == 0.0 && self.lean_v == [0.0; 2] && self.hit < 0.01 && (self.lit - 0.75).abs() < 0.005
            && self.ropes.iter().all(|r| (r.a == 0.0 || r.a == 1.0) && r.p.iter().zip(&r.old).all(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.02))
    }

    /// Отсвет на земле, под машинами.
    pub fn ground(&self) -> Vec<Label> {
        let a = smooth(self.shown) * self.lit * (0.70 + 0.30 * self.bass);
        vec![Label { a: (a * 64.0).round() / 64.0, ..self.pool.clone() }]
    }
    pub fn garland(&self) -> Garland {
        let (s, show) = (self.s, smooth(self.shown));
        let mut g = Garland { thick: (s * 0.045).max(1.4), ..Default::default() };
        // --- ёлка: наклон и дрожь веток
        let m = (self.h as f32 * 0.32) as i32 + 3;
        let (w, h) = (self.w as i32 + 2 * m, self.h as i32 + m);
        let (ox, oy) = (self.at[0] - w as f32 / 2.0, self.at[1] - self.h as f32 / 2.0 - m as f32 + 1.0);
        let (x0, y0) = (ox.floor(), oy.floor());
        let mut px = vec![0u32; (w * h) as usize];
        let rustle = |up: f32| self.stir * s * 0.016 * (self.t * 47.0 + up * 23.0).sin() * up.min(0.6);
        for y in 0..h {
            // строка экрана -> высота на ёлке: наклон к нам и от нас чуть сжимает её
            let raw = (self.at[1] + self.h as f32 / 2.0 - (y0 + y as f32 + 0.5)) / self.h as f32;
            let up = (raw + self.lean[1] * raw.max(0.0).powf(BEND) * TILT).max(-0.02);
            let shift = self.lean[0] * up.max(0.0).powf(BEND) * self.h as f32 + rustle(up);
            let sy = (1.0 - up) * self.h as f32 - 0.5;
            let (j, v) = (sy.floor(), sy - sy.floor());
            for x in 0..w {
                let sx = x0 + x as f32 + 0.5 - self.at[0] - shift + self.w as f32 / 2.0 - 0.5;
                if sx <= -1.0 || sx >= self.w as f32 { continue; }
                let (i, u) = (sx.floor(), sx - sx.floor());
                let mut c = [0f32; 4];
                for (a, b, k) in [(i, j, (1.0 - u) * (1.0 - v)), (i + 1.0, j, u * (1.0 - v)), (i, j + 1.0, (1.0 - u) * v), (i + 1.0, j + 1.0, u * v)] {
                    if a < 0.0 || b < 0.0 || a >= self.w as f32 || b >= self.h as f32 { continue; }
                    let p = self.pic[b as usize * self.w + a as usize];
                    for e in 0..4 { c[e] += p[e] * k; }
                }
                let a = (c[3] + 0.5) as u32;
                let q = |v: f32| ((v + 0.5) as u32).min(a);
                px[(y * w + x) as usize] = a << 24 | q(c[0]) << 16 | q(c[1]) << 8 | q(c[2]);
            }
        }
        g.tree = Some(Label { x: x0 as i32, y: y0 as i32, w, px: Arc::new(px), a: show });
        // --- огни самой ёлки
        // чем больше намотано, тем тише свои огни: видно, как ёлку обвивает гирлянда
        let calm = 1.0 - 0.45 * self.ropes.iter().map(|r| r.a * (r.last.psi.abs() / (TURNS * TAU)).min(1.0)).fold(0.0, f32::max);
        for (i, b) in self.bulbs.iter().enumerate() {
            let up = 1.0 - b.y / self.h as f32;
            let p = self.spot(b.x - self.w as f32 / 2.0 + rustle(up), up);
            let star = up > 0.86;
            let k = if star { 0.55 + 0.35 * self.bass } else { shine(i, self.t, self.beats, self.hit) * calm };
            g.spots.push(Spot { x: p[0], y: p[1], r: s * if star { 0.30 } else { 0.21 + 0.07 * k }, col: if star { [255.0, 190.0, 60.0] } else { b.col }, a: k * show * self.lit });
        }
        let top = self.spot(0.0, 0.915);
        g.spots.push(Spot { x: top[0], y: top[1], r: s * (0.95 + 0.20 * self.bass), col: [255.0, 178.0, 50.0], a: (0.42 + 0.30 * self.bass) * show * self.lit });
        // --- гирлянды к машинам и витки на ёлке. Лампочки отсчитываем от машины: наматываясь, они переходят на ёлку
        for (k, r) in self.ropes.iter().enumerate() {
            if r.a <= 0.0 || r.p.len() != LINKS + 1 { continue; }
            let a = smooth(r.a) * show;
            let bulb = |g: &mut Garland, n: usize, p: [f32; 2], big: f32| {
                let b = shine(n * 3 + k * 17, self.t, self.beats, self.hit);
                g.spots.push(Spot { x: p[0], y: p[1], r: s * (0.22 + 0.10 * b) * big, col: COLORS[(n + k) % 5], a: (0.35 + 0.65 * b) * a * self.lit });
            };
            let hook = r.p[LINKS];
            let (ang, turned) = self.contact(&r.last, hook);
            // лампочки считаем от узла на ёлке: что намотано, лежит на месте, а с машины сходят новые
            let (mut run, mut n) = (0.0f32, 0usize);
            let step = STEP * s;
            let m = (turned.abs() / 0.12) as usize + 1;
            let at = |i: usize| { let t = turned * i as f32 / m as f32; (r.last.from + t, self.wrapped(r.last.from + t, t, k), self.coil(t, k).1) };
            let (mut line, mut was) = (vec![], at(0));
            if turned != 0.0 { for i in 1..=m {
                let q = at(i);
                // видна только передняя половина витка
                let front = was.0.sin() > -0.05 && q.0.sin() > -0.05;
                if front { if line.is_empty() { line.push(was.1); } line.push(q.1); }
                else if !line.is_empty() { g.wound.push((std::mem::take(&mut line), a, 1.35)); }
                let l = (q.2 + was.2) * 0.5 * (q.0 - was.0).abs(); // длину меряем по кругу, а не по сплюснутой картинке
                while (n as f32 + 0.5) * step < run + l { if front { let u = (((n as f32 + 0.5) * step - run) / l.max(1e-3)).clamp(0.0, 1.0); bulb(&mut g, n, [was.1[0] + (q.1[0] - was.1[0]) * u, was.1[1] + (q.1[1] - was.1[1]) * u], 1.30); } n += 1; }
                run += l;
                was = q;
            } }
            if !line.is_empty() { g.wound.push((line, a, 1.35)); }
            // свободная часть: сходит с передней стороны поверх веток, с задней выходит из-за ёлки
            let front = ang.sin() > 0.0;
            if front { g.wound.push((r.p.clone(), a, 1.0)); } else { g.free.push((r.p.clone(), a, 1.0)); }
            for i in 0..LINKS {
                let (p, q) = (r.p[i], r.p[i + 1]);
                let l = (q[0] - p[0]).hypot(q[1] - p[1]);
                while (n as f32 + 0.5) * step < run + l {
                    let u = (((n as f32 + 0.5) * step - run) / l.max(1e-3)).clamp(0.0, 1.0);
                    let b = [p[0] + (q[0] - p[0]) * u, p[1] + (q[1] - p[1]) * u];
                    if front || !self.hides(b) { bulb(&mut g, n, b, 1.0); }
                    n += 1;
                }
                run += l;
            }
        }
        g
    }
}
