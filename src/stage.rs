//! Маршрут «Дрифтер»: в середине круг с надписью, на нём стоит красная Trueno, рядом гуляет человек, остальные едут вокруг.
//! Всё это лежит под машинами. Картинки готовит tools/make_stage.py.
use crate::audio::Features;
use crate::car3d::{Pose, Sprite};
use crate::cartop::TopCar;
use crate::game::Label;
use crate::sim::Rng;
use crate::skins::Look;
use std::sync::Arc;

const UNIT: f32 = 4.9;       // радиус площадки в полудлинах, на который рассчитана расстановка
const CAR: [f32; 3] = [-1.20, -0.46, 1.80]; // где стоит машина и куда смотрит: носом вниз, с небольшим наклоном
// человек обходит машину кругом, у самого кузова: насколько далеко от её середины ступни вдоль и поперёк
const ROUND: [f32; 2] = [1.17, 0.76];
const TALL: f32 = 1.30;      // рост человека на экране
const SPEED: f32 = 0.30;     // полудлин в секунду: прогулочный шаг
const STEP: f32 = 0.46;      // путь за пару шагов

/// Картинка: ширина, высота, точки с цветом, умноженным на непрозрачность.
pub(crate) struct Pic { pub w: usize, pub h: usize, pub px: Vec<[f32; 4]> }
pub(crate) fn load(d: &[u8]) -> Pic {
    let mut r = png::Decoder::new(std::io::Cursor::new(d)).read_info().expect("png");
    let mut b = vec![0; r.output_buffer_size().expect("png")];
    r.next_frame(&mut b).expect("png");
    let i = r.info();
    Pic { w: i.width as usize, h: i.height as usize, px: b.chunks_exact(4).map(|p| { let a = p[3] as f32 / 255.0; [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, p[3] as f32] }).collect() }
}
impl Pic {
    /// Кусок x0..x1 в новом размере: при уменьшении среднее по площади, при увеличении плавно.
    pub(crate) fn cut(&self, x0: usize, x1: usize, w: usize, h: usize, flip: bool) -> Vec<u32> {
        let (kx, ky) = ((x1 - x0) as f32 / w as f32, self.h as f32 / h as f32);
        let span = |i: usize, k: f32, n: usize| -> Vec<(usize, f32)> {
            let (c, r) = ((i as f32 + 0.5) * k - 0.5, k.max(1.0));
            let v: Vec<(usize, f32)> = ((c - r).ceil().max(0.0) as usize..=((c + r).floor().max(0.0) as usize).min(n - 1)).map(|j| (j, (1.0 - (j as f32 - c).abs() / r).max(0.0))).collect();
            let s: f32 = v.iter().map(|q| q.1).sum();
            v.into_iter().map(|q| (q.0, q.1 / s.max(1e-6))).collect()
        };
        let (cols, rows): (Vec<_>, Vec<_>) = ((0..w).map(|i| span(i, kx, x1 - x0)).collect(), (0..h).map(|i| span(i, ky, self.h)).collect());
        // сначала по строкам, потом по столбцам
        let mut mid = vec![[0f32; 4]; w * self.h];
        for y in 0..self.h { for x in 0..w { for (j, k) in &cols[x] { let p = &self.px[y * self.w + x0 + j]; for c in 0..4 { mid[y * w + x][c] += p[c] * k; } } } }
        let mut out = vec![0u32; w * h];
        for y in 0..h { for x in 0..w {
            let mut q = [0f32; 4];
            for (j, k) in &rows[y] { for c in 0..4 { q[c] += mid[j * w + x][c] * k; } }
            let a = (q[3] + 0.5) as u32;
            let u = |v: f32| ((v + 0.5) as u32).min(a);
            out[y * w + if flip { w - 1 - x } else { x }] = a << 24 | u(q[0]) << 16 | u(q[1]) << 8 | u(q[2]);
        } }
        out
    }
}

#[derive(Clone)]
struct Shot { w: i32, h: i32, px: Arc<Vec<u32>> }
impl Shot { fn at(&self, x: f32, y: f32, a: f32) -> Label { Label { x: x.round() as i32, y: y.round() as i32, w: self.w, px: self.px.clone(), a } } }

/// Поза человека: фаза шага, насколько он в движении, медленное дыхание, кивок.
#[derive(Clone, Copy)]
struct Pose2 { back: bool, step: f32, go: f32, rest: f32, nod: f32 }

/// Человек сделан из одной картинки: ноги и корпус двигаются отдельно, поэтому шаг плавный на любой частоте кадров.
struct Man { sides: [Pic; 2], w: usize, h: usize, tall: usize } // tall: с запасом снизу под вынесенную ступню
const FINE: usize = 2; // сглаживание
const HIP: f32 = 0.60; const FOOT: f32 = 0.95; const MID: [f32; 2] = [0.478, 0.489]; // где просвет между ногами спереди и сзади
impl Man {
    fn new(h: usize) -> Man {
        let (a, b) = (load(include_bytes!("../assets/stage/front.png")), load(include_bytes!("../assets/stage/back.png")));
        let w = (h * a.w / a.h).max(4);
        let fit = |p: &Pic| Pic { w: w * FINE, h: h * FINE, px: p.cut(0, p.w, w * FINE, h * FINE, false).iter().map(|v| [(v >> 16 & 255) as f32, (v >> 8 & 255) as f32, (v & 255) as f32, (v >> 24) as f32]).collect() };
        Man { sides: [fit(&a), fit(&b)], w, h, tall: h + h / 12 + 1 }
    }
    fn draw(&self, p: Pose2) -> Vec<u32> {
        let src = &self.sides[p.back as usize];
        let (fw, fh) = (src.w as f32, src.h as f32);
        let get = |x: f32, y: f32| -> [f32; 4] { // x, y в долях роста
            let (x, y) = (x * fh - 0.5, y * fh - 0.5);
            let (i, j) = (x.floor(), y.floor());
            let (u, v) = (x - i, y - j);
            let mut o = [0f32; 4];
            for (dx, dy, k) in [(0.0, 0.0, (1.0 - u) * (1.0 - v)), (1.0, 0.0, u * (1.0 - v)), (0.0, 1.0, (1.0 - u) * v), (1.0, 1.0, u * v)] {
                let (a, b) = (i + dx, j + dy);
                if a < 0.0 || b < 0.0 || a >= fw || b >= fh || k == 0.0 { continue; }
                let q = src.px[b as usize * src.w + a as usize];
                for c in 0..4 { o[c] += q[c] * k; }
            }
            o
        };
        let mid = MID[p.back as usize] * fw / fh;
        let (sn, cs) = p.step.sin_cos();
        let breath = p.rest.sin();
        // вес переходит с ноги на ногу: таз плывёт к опорной ноге, плечи чуть навстречу, голова почти на месте
        let hips = -cs_side(p.step) * 0.020 * p.go + breath * 0.007 * (1.0 - p.go);
        let bob = -0.010 * (2.0 * p.step).cos() * p.go;
        let toward = if p.back { -1.0 } else { 1.0 }; // шаг вперёд: на нас или от нас
        let leg = |i: usize, x: f32, y: f32| -> [f32; 4] {
            if y < HIP - 0.04 { return [0.0; 4]; }
            let side = if i == 0 { 1.0 } else { -1.0 };
            let (c, s) = (cs * side, sn * side);
            let lift = 0.040 * (-s).max(0.0).powf(1.5);
            let reach = 0.050 * c * toward - lift;
            let k = 1.0 + reach * p.go / (FOOT - HIP);
            let sy = HIP + (y - HIP - bob * 0.5) / k;
            let u = ((sy - HIP) / (FOOT - HIP)).clamp(0.0, 1.1);
            // ступни ставит ближе к одной линии
            let out = if i == 0 { -1.0 } else { 1.0 };
            let sx = x - hips * (1.0 - u) + out * 0.016 * (0.5 + 0.5 * c) * u * p.go;
            if (sx < mid) != (i == 0) || sy < HIP - 0.02 { return [0.0; 4]; }
            get(sx, sy)
        };
        let body = |x: f32, y: f32| -> [f32; 4] {
            let y = y - bob - breath * 0.003 * ((HIP - y) / HIP).max(0.0) * (1.0 - p.go);
            if y > HIP + 0.02 { return [0.0; 4]; }
            let v = (y / HIP).clamp(0.0, 1.0); // 0 макушка, 1 пояс
            let lean = hips * (v * 1.35 - 0.35) - hips * 0.55 * (1.0 - (2.0 * v - 0.9).abs().min(1.0));
            let head = ((0.30 - y) / 0.08).clamp(0.0, 1.0);
            get(x - lean, y - p.nod * 0.016 * head)
        };
        let first = if (cs > 0.0) != p.back { 1 } else { 0 }; // дальняя нога рисуется раньше ближней
        let mut out = vec![0u32; self.w * self.tall];
        let one = 1.0 / fh;
        for y in 0..self.tall { for x in 0..self.w {
            let mut q = [0f32; 4];
            for k in 0..FINE * FINE {
                let (px, py) = (((x * FINE + k % FINE) as f32 + 0.5) * one, ((y * FINE + k / FINE) as f32 + 0.5) * one);
                let mut d = [0f32; 4];
                for s in [leg(first, px, py), leg(1 - first, px, py), body(px, py)] { let t = 1.0 - s[3] / 255.0; for c in 0..4 { d[c] = s[c] + d[c] * t; } }
                for c in 0..4 { q[c] += d[c]; }
            }
            let u = |v: f32| (v / (FINE * FINE) as f32 + 0.5) as u32;
            let a = u(q[3]).min(255);
            out[y * self.w + x] = a << 24 | u(q[0]).min(a) << 16 | u(q[1]).min(a) << 8 | u(q[2]).min(a);
        } }
        out
    }
}
/// Дорожка вокруг машины: точки через равные расстояния и её длина. Прямо вдоль бортов, плавно на углах.
fn track() -> (Vec<[f32; 2]>, f32) {
    let (s, c) = CAR[2].sin_cos();
    let p: Vec<[f32; 2]> = (0..720).map(|i| {
        let t = i as f32 / 720.0 * std::f32::consts::TAU;
        let q = |v: f32| v.signum() * v.abs().powf(0.55);
        let (a, b) = (ROUND[0] * q(t.cos()), ROUND[1] * q(t.sin()));
        [CAR[0] + a * c - b * s, CAR[1] + a * s + b * c]
    }).collect();
    let step = |i: usize| { let (a, b) = (p[i], p[(i + 1) % p.len()]); (b[0] - a[0]).hypot(b[1] - a[1]) };
    let len: f32 = (0..p.len()).map(step).sum();
    let (mut out, mut i, mut run) = (vec![], 0, 0.0);
    const N: usize = 240;
    for k in 0..N {
        let d = len * k as f32 / N as f32;
        while run + step(i) < d && i + 1 < p.len() { run += step(i); i += 1; }
        let (a, b, u) = (p[i], p[(i + 1) % p.len()], ((d - run) / step(i).max(1e-6)).clamp(0.0, 1.0));
        out.push([a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u]);
    }
    (out, len)
}

/// Плавная волна с задержкой в крайних точках: в них человек на миг замирает, от этого походка мягкая.
fn cs_side(t: f32) -> f32 { let s = t.sin(); s * (1.5 - 0.5 * s * s) }

pub struct Stage {
    key: [i32; 4], mid: [f32; 2], u: f32, // место на экране и полудлина этой расстановки
    circle: Shot, car: Shot, shade: Shot, man: Man, shot: Shot,
    path: (Vec<[f32; 2]>, f32), run: f32, left: f32, way: f32, // дорожка вокруг машины, где он на ней, сколько ещё идти и в какую сторону
    at: [f32; 2], wait: f32, v: f32, pose: Pose2, was: Option<Pose2>, beats: u32, shown: f32, rng: Rng,
}
impl Stage {
    /// place: середина в точках экрана, радиус площадки, полудлина машин.
    pub fn new(place: [f32; 4]) -> Stage {
        let [cx, cy, r, s] = place;
        let u = r / UNIT;
        let n = (r * 2.0).round().max(8.0) as usize;
        let c = load(include_bytes!("../assets/stage/circle.png"));
        let circle = Shot { w: n as i32, h: n as i32, px: Arc::new(c.cut(0, c.w, n, n, false)) };
        // машина вместе с тенью одной картинкой: она никуда не едет
        let mut sp = Sprite { size: 0, argb: vec![], shadow: vec![] };
        TopCar::new(&Look::Png(include_bytes!("../addons/trueno_red.png")), crate::skins::known_wheels("trueno_red"), false).render(&Pose { heading: CAR[2], ..Default::default() }, u.min(s) * 0.97, &mut sp);
        let px = sp.argb.iter().zip(&sp.shadow).map(|(a, s)| { let mut d = (*s as u32 * 105 / 255) << 24; crate::scene::over(&mut d, *a); d }).collect();
        let car = Shot { w: sp.size as i32, h: sp.size as i32, px: Arc::new(px) };
        let man = Man::new((u.min(s * 1.1) * TALL).round().max(8.0) as usize);
        let (sw, sh) = ((man.w as f32 * 0.85) as usize | 1, (man.h as f32 * 0.22) as usize | 1);
        let shade = (0..sw * sh).map(|i| { let (x, y) = (((i % sw) as f32 + 0.5) / sw as f32 * 2.0 - 1.0, ((i / sw) as f32 + 0.5) / sh as f32 * 2.0 - 1.0); (((1.0 - x * x - y * y).max(0.0) * 110.0) as u32) << 24 }).collect();
        let pose = Pose2 { back: false, step: 0.0, go: 0.0, rest: 0.0, nod: 0.0 };
        let shot = Shot { w: man.w as i32, h: man.tall as i32, px: Arc::new(man.draw(pose)) };
        let path = track();
        Stage { key: Self::key(place), mid: [cx, cy], u, circle, car, shade: Shot { w: sw as i32, h: sh as i32, px: Arc::new(shade) }, man, shot,
            at: path.0[0], path, run: 0.0, left: 0.0, way: 1.0, wait: 1.2, v: 0.0, pose, was: None, beats: 0, shown: 0.0, rng: Rng(0x9e3779b97f4a7c15) }
    }
    fn key(p: [f32; 4]) -> [i32; 4] { [p[0] as i32, p[1] as i32, p[2] as i32, (p[3] * 10.0) as i32] }
    pub fn fits(&self, place: [f32; 4]) -> bool { self.key == Self::key(place) }
    /// Полностью растаяла.
    pub fn gone(&self) -> bool { self.shown <= 0.0 }

    /// on: маршрут ещё выбран. Без музыки человек стоит, под музыку прогуливается, а стоя кивает в такт.
    pub fn step(&mut self, dt: f32, f: &Features, on: bool) {
        self.shown = (self.shown + if on { dt / 0.7 } else { -dt / 0.4 }).clamp(0.0, 1.0);
        let d = self.left;
        if f.beats != self.beats { self.beats = f.beats; if self.v < 0.02 { self.pose.nod = 1.0; } }
        self.pose.nod *= (-dt / 0.13).exp();
        if self.pose.nod < 0.01 { self.pose.nod = 0.0; }
        // трогается и останавливается не рывком
        let want = if d < 0.01 || f.silent { 0.0 } else { SPEED.min((d * 0.5).sqrt() * 0.75).max(0.03) };
        self.v += (want - self.v) * (1.0 - (-dt / 0.30).exp());
        if self.v < 0.004 && want == 0.0 { self.v = 0.0; }
        if d > 0.0 && self.v > 0.0 { let k = (self.v * dt).min(d); self.left -= k; self.run = (self.run + k * self.way).rem_euclid(self.path.1); }
        let n = self.path.0.len();
        let spot = |r: f32| { let q = r.rem_euclid(self.path.1) / self.path.1 * n as f32; let (i, u) = (q as usize % n, q.fract()); let (a, b) = (self.path.0[i], self.path.0[(i + 1) % n]); [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u] };
        self.at = spot(self.run);
        // вверх идёт спиной к нам, вниз и поперёк лицом. Между ними запас, чтобы не вертелся на углах
        if d > 0.05 {
            let (a, b) = (spot(self.run - 0.06 * self.way), spot(self.run + 0.12 * self.way));
            let up = -(b[1] - a[1]) / (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-4);
            if up > 0.60 { self.pose.back = true; } else if up < 0.35 { self.pose.back = false; }
        }
        self.pose.go += ((self.v / SPEED).min(1.0).powf(0.6) - self.pose.go) * (1.0 - (-dt / 0.18).exp());
        if self.pose.go < 0.01 { self.pose.go = 0.0; }
        self.pose.step = (self.pose.step + self.v.max(0.10 * self.pose.go) * dt / STEP * std::f32::consts::TAU) % std::f32::consts::TAU;
        if f.silent { return; }
        self.pose.rest = (self.pose.rest + dt * 1.5) % std::f32::consts::TAU;
        if d < 0.01 {
            self.wait -= dt;
            if self.wait <= 0.0 {
                // чаще всего идёт дальше по кругу, изредка разворачивается
                if self.rng.f() < 0.18 { self.way = -self.way; }
                self.left = self.path.1 * self.rng.r(0.35, 1.15);
                self.wait = self.rng.r(1.8, 4.5);
            }
        }
    }
    /// Стоит и не меняется: кадр можно не рисовать.
    pub fn still(&self) -> bool { self.v == 0.0 && self.pose.go == 0.0 && self.pose.nod == 0.0 && (self.shown <= 0.0 || self.shown >= 1.0) }

    pub fn labels(&mut self) -> Vec<Label> {
        let (u, [cx, cy]) = (self.u, self.mid);
        let a = self.shown * self.shown * (3.0 - 2.0 * self.shown);
        let c = |s: &Shot, x: f32, y: f32| s.at(x - s.w as f32 / 2.0, y - s.h as f32 / 2.0, a);
        // позу перерисовываем, только когда она заметно изменилась
        let (p, w) = (self.pose, self.was);
        if w.is_none_or(|w| w.back != p.back || (w.step - p.step).abs() * p.go > 0.05 || (w.go - p.go).abs() > 0.02 || (w.rest - p.rest).abs() > 0.12 || (w.nod - p.nod).abs() > 0.08) {
            self.was = Some(p);
            self.shot.px = Arc::new(self.man.draw(p));
        }
        let (x, y, m) = (cx + self.at[0] * u, cy + self.at[1] * u, &self.shot);
        vec![c(&self.circle, cx, cy), c(&self.car, cx + CAR[0] * u, cy + CAR[1] * u), c(&self.shade, x, y - self.man.h as f32 * 0.02), m.at(x - m.w as f32 * MID[self.pose.back as usize], y - self.man.h as f32 * 0.93, a)]
    }
}
