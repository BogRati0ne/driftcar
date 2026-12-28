//! Дрифт-гонка: бесконечная дорога поверх рабочего стола.
//! Камера держит ведущую машину почти на одном месте экрана, а навстречу из-за края выезжает дорога.
//! Все машины едут обычной физикой руля (Sim::manual): одной может рулить человек, остальных ведёт водитель отсюда.
//! Начало координат ездит вместе с камерой, поэтому дорога, машины, дым и следы сдвигаются каждый кадр.
use crate::scene::{over, premul, Band, IRect};
use crate::sim::{Hands, Rect, Rng, Sim, Skid};
use std::collections::VecDeque;

const STEP: f32 = 0.25;     // шаг осевой линии, в полудлинах машины
const HALF: f32 = 1.55;     // половина ширины асфальта
const SOFT: f32 = 0.43;     // докуда светят края дороги
const LEAN: f32 = 1.12;     // сильнее дорога от направления «вправо» не отклоняется, поэтому сама себя не пересекает
const HEAT: usize = 12;     // ступеней накала линии в повороте («Чёрная лента»)
const ARROW: f32 = 3.4;     // шаг стрелок («Только линии»)
const BAR: f32 = 0.34;      // шаг планок («Эквалайзер»)
const FAR: f32 = 1.0e7;     // стен в гонке нет

fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }

/// Как выглядит дорога. Порядок = порядок в окне настроек.
pub const ROADS: [&str; 4] = ["Неон", "Чёрная лента", "Только линии", "Эквалайзер"];
const RIBBON: usize = 1;
const LINES: usize = 2;
const BARS: usize = 3;

/// Премультиплицированный цвет из долей 0..1 (цвет в 0..255).
fn pack(c: [f32; 3], a: f32, o: f32) -> u32 { ((a * o * 255.0) as u32) << 24 | ((c[0] * o) as u32) << 16 | ((c[1] * o) as u32) << 8 | (c[2] * o) as u32 }
/// Слои снизу вверх: (цвет, непрозрачность).
fn stack(layers: &[([f32; 3], f32)], o: f32) -> u32 {
    let (mut c, mut a) = ([0.0f32; 3], 0.0f32);
    for (col, k) in layers { for q in 0..3 { c[q] = col[q] * k + c[q] * (1.0 - k); } a = k + a * (1.0 - k); }
    pack(c, a, o)
}
const WHITE: [f32; 3] = [255.0; 3];
const INK: [f32; 3] = [11.0, 13.0, 17.0];

/// Точка осевой линии: место в координатах земли, направление и кривизна (1 / полудлина).
#[derive(Clone, Copy)]
struct Point { x: f32, y: f32, a: f32, k: f32 }

/// Где машина на дороге: номер ближайшей точки и отступ от осевой в полудлинах (плюс = справа).
#[derive(Clone, Copy, Default)]
struct Place { i: usize, off: f32 }

pub struct Race {
    road: VecDeque<Point>, base: i64, // номер первой точки от старта
    bend: f32, turn: f32, left: f32,  // кривизна сейчас, куда она идёт и сколько ещё держать дугу
    places: Vec<Place>, lead: usize, slip: [f32; 2], lift: f32, view: f32, pulse: f32,
    marks: VecDeque<(Skid, f32)>,
    pub style: usize, pub opacity: f32, pub mark_life: f32,
    scale: f32, ky: f32, time: f32, rng: Rng,
}

impl Race {
    pub fn new(cars: &mut [Sim], area: Rect, seed: u64) -> Race {
        let (s, ky) = (cars[0].scale, cars[0].ky);
        let mut r = Race {
            road: VecDeque::new(), base: 0, bend: 0.0, turn: 0.0, left: 9.0, places: vec![], lead: 0, slip: [0.0; 2], lift: 0.0, view: 0.0, pulse: 0.0,
            marks: VecDeque::new(), style: 0, opacity: 0.92, mark_life: 4.0, scale: s, ky, time: 0.0, rng: Rng(seed.wrapping_mul(2654435761) | 1),
        };
        let at = r.anchor(area);
        // позади старта прямая до самого края экрана
        let back = ((at[0] / s).max(16.0) / STEP) as usize + 12;
        for k in 0..=back { r.road.push_back(Point { x: at[0] - (back - k) as f32 * STEP * s, y: at[1], a: 0.0, k: 0.0 }); }
        for k in 0..cars.len() { r.places.push(Place { i: back, off: 0.0 }); r.put(&mut cars[k], k, back); }
        r
    }
    /// Подходит ли дорога к нынешнему размеру машин и наклону камеры.
    pub fn fits(&self, c: &Sim) -> bool { self.scale == c.scale && self.ky == c.ky }

    /// Где на экране держится ведущая машина (в координатах земли).
    fn anchor(&self, a: Rect) -> [f32; 2] { [a.x0 + (a.x1 - a.x0) * 0.36, ((a.y0 + a.y1) * 0.5 - (a.y1 - a.y0) * 0.17 * self.lift) / self.ky] }

    /// Место машины k в гонке: на сколько полудлин впереди ведущей и в какой полосе.
    fn slot(&self, k: usize, spacing: f32) -> (f32, f32) {
        let n = if k > self.lead { k } else { k + 1 }; // соседи по порядку: 1, 2, 3…
        if k == self.lead { return (0.0, 0.0); }
        let far = n.div_ceil(2) as f32 * 2.7 * spacing;
        let t = self.time * 0.23 + k as f32 * 2.1;
        (if n % 2 == 1 { -far } else { far } + 0.7 * t.sin(), if n % 4 < 2 { 0.62 } else { -0.62 } + 0.2 * (t * 1.7).cos())
    }

    /// Поставить машину на дорогу рядом с точкой i.
    fn put(&mut self, c: &mut Sim, k: usize, i: usize) {
        let (ahead, lane) = self.slot(k, 1.0);
        let i = (i as f32 + ahead / STEP).clamp(1.0, (self.road.len() - 1) as f32) as usize;
        let p = self.road[i];
        c.place([p.x - p.a.sin() * lane * self.scale, p.y + p.a.cos() * lane * self.scale], p.a, 4.0 * self.scale);
        self.places[k] = Place { i, off: lane };
    }

    fn grow(&mut self) {
        let p = *self.road.back().unwrap();
        if self.left <= 0.0 { // новая дуга: чаще в другую сторону, иногда прямая
            let r = self.rng.r(3.9, 8.0);
            let side = if p.a.abs() > 0.45 { -p.a.signum() } else if self.rng.f() < 0.75 { if self.turn > 0.0 { -1.0 } else { 1.0 } } else if self.rng.f() < 0.5 { -1.0 } else { 1.0 };
            self.turn = if p.a.abs() < 0.35 && self.rng.f() < 0.12 { 0.0 } else { side / r };
            self.left = self.rng.r(4.5, 10.5);
        }
        // дуга упёрлась в предел наклона: заранее перекладываем
        if (p.a + self.bend * 2.2) * self.turn.signum() > LEAN && self.turn != 0.0 { self.turn = -self.turn; self.left = self.rng.r(4.5, 9.0); }
        self.bend += (self.turn - self.bend) * 0.11;
        self.left -= STEP;
        let a = p.a + self.bend * STEP;
        let m = (p.a + a) * 0.5;
        self.road.push_back(Point { x: p.x + m.cos() * STEP * self.scale, y: p.y + m.sin() * STEP * self.scale, a, k: self.bend });
    }

    fn locate(&self, c: &Sim, from: usize) -> (Place, f32) {
        let (mut best, mut at) = (f32::MAX, from);
        for i in from.saturating_sub(16)..(from + 28).min(self.road.len()) {
            let d = (self.road[i].x - c.x).hypot(self.road[i].y - c.y);
            if d < best { best = d; at = i; }
        }
        let p = self.road[at];
        let off = (-(c.x - p.x) * p.a.sin() + (c.y - p.y) * p.a.cos()) / self.scale;
        (Place { i: at, off }, best / self.scale)
    }

    /// Водитель. Сначала решаем, как быстро должна поворачивать траектория, потом какой для этого нужен занос,
    /// и только потом крутим руль: так машина входит в дугу боком, а не просто следует линии.
    fn pilot(&self, c: &Sim, at: Place, lane: f32, want: f32) -> Hands {
        let s = self.scale;
        let v = (c.v / s).max(0.0);
        let look = 1.5 + 0.30 * v;
        let p = self.road[(at.i + (look / STEP) as usize).min(self.road.len() - 1)];
        let aim = [p.x - p.a.sin() * lane * s - c.x, p.y + p.a.cos() * lane * s - c.y];
        let e = wrap(aim[1].atan2(aim[0]) - c.phi).clamp(-1.5, 1.5);
        let w = 2.3 * v * e.sin() / (aim[0].hypot(aim[1]) / s).max(1.0);
        let grip = (7.5 - 5.0 * c.tune.drift.min(1.0)) / c.tune.weight.powf(0.35);
        let slip = ((w / grip).atan() * 1.4).clamp(-1.0, 1.0);
        let yaw = w + 3.6 * (slip - c.beta);
        let turn = (v / 1.35).min(2.9) / (1.0 + (v - 5.0).max(0.0) * 0.045);
        // впереди крутая дуга: подъезжаем к ней не быстрее, чем удержат шины
        let k = (0..46).step_by(2).map(|d| self.road[(at.i + d).min(self.road.len() - 1)].k.abs()).fold(0.02, f32::max);
        let want = want.min((11.0 / k / c.tune.weight.max(1.0).powf(0.6)).sqrt());
        Hands {
            gas: (0.5 + (want - v) * 0.9).clamp(0.0, 1.0), brake: ((v - want) * 0.5 - 0.5).clamp(0.0, 1.0),
            steer: (yaw / turn.max(0.4)).clamp(-1.0, 1.0), hand: v > 4.5 && (slip - c.beta) * slip.signum() > 0.42 && slip.abs() > 0.5,
        }
    }

    /// Кадр. area: экран, на котором едет ведущая; w: ширина всего холста.
    pub fn step(&mut self, cars: &mut [Sim], driver: Option<(usize, Hands)>, spacing: f32, dt: f32, f: &crate::audio::Features, area: Rect, w: f32) {
        let s = self.scale;
        self.time += dt;
        self.pulse += (f.bass.clamp(0.0, 1.0) - self.pulse) * (1.0 - (-dt / 0.06).exp());
        self.places.truncate(cars.len());
        let lead = driver.map_or(0, |d| d.0).min(cars.len() - 1);
        if lead != self.lead { // пересели: камера плавно переезжает к другой машине
            self.slip[0] += cars[lead].x - cars[self.lead.min(cars.len() - 1)].x;
            self.slip[1] += cars[lead].y - cars[self.lead.min(cars.len() - 1)].y;
            self.lead = lead;
        }
        while self.places.len() < cars.len() { let k = self.places.len(); let i = self.places[0].i; self.places.push(Place::default()); self.put(&mut cars[k], k, i); }

        for (c, p) in cars.iter().zip(self.places.clone()).map(|(c, p)| self.locate(c, p.i)).collect::<Vec<_>>().into_iter().zip(self.places.iter_mut()) { *p = c.0; }
        let me = self.places[lead];
        let cruise = 7.2 * cars[lead].tune.speed;
        let pace = if driver.is_some() { (cars[lead].v / s).max(0.0) } else { cruise };
        for k in 0..cars.len() {
            let at = self.places[k];
            let (ahead, lane) = self.slot(k, spacing);
            let h = match driver {
                Some((_, h)) if k == lead => h,
                _ => {
                    let gap = ahead + (me.i as f32 - at.i as f32) * STEP;
                    let want = if k == lead { cruise } else { (pace + gap * 0.8).clamp(0.0, (cruise * 1.45).max(pace * 1.2)) };
                    self.pilot(&cars[k], at, lane, want)
                }
            };
            let c = &mut cars[k];
            if c.rects.len() != 1 || c.rects[0].x0 != -FAR { c.rects = vec![Rect { x0: -FAR, y0: -FAR, x1: FAR, y1: FAR }]; }
            c.dodge = (0.0, 1.0); c.zones.clear();
            c.hands = Some(h); c.human = k == lead && driver.is_some();
            c.step(dt, f);
            // за дорогой рыхло: машина вязнет
            if at.off.abs() > HALF + 0.25 { c.v -= c.v * (1.9 * dt).min(1.0) * ((at.off.abs() - HALF) * 0.8).min(1.0); }
        }
        // улетели далеко или безнадёжно отстали: возвращаем на дорогу
        for k in 0..cars.len() {
            let (p, d) = self.locate(&cars[k], self.places[k].i);
            self.places[k] = p;
            let behind = (me.i as f32 - p.i as f32) * STEP;
            if k == lead && (d > HALF * 3.4 || p.i < 4) {
                let was = [cars[k].x, cars[k].y];
                self.put(&mut cars[k], k, p.i.max(24));
                self.slip = [self.slip[0] + cars[k].x - was[0], self.slip[1] + cars[k].y - was[1]];
            } else if k != lead && (d > HALF * 3.0 || behind.abs() > 26.0) { let i = self.places[lead].i; self.put(&mut cars[k], k, i); }
        }

        for c in cars.iter_mut() {
            let v = std::mem::take(&mut c.skids);
            if self.mark_life > 0.3 { self.marks.extend(v.into_iter().map(|m| (m, 0.0))); }
        }
        for m in &mut self.marks { m.1 += dt; }
        while self.marks.front().is_some_and(|m| m.1 > self.mark_life || m.0.a[0].max(m.0.b[0]) < -s) { self.marks.pop_front(); }

        // --- камера ---
        let q = self.road[(self.places[lead].i + 30).min(self.road.len() - 1)];
        self.lift += (-q.a.sin() - self.lift) * (1.0 - (-dt / 1.1).exp()); // дорога уходит вверх: опускаем машину, чтобы видеть дальше
        let ease = (-dt / 0.30).exp();
        self.slip = [self.slip[0] * ease, self.slip[1] * ease];
        // anchor поднимает машину при lift < 0, поэтому знак обратный
        let mut at = self.anchor(area);
        at[1] = (area.y0 + area.y1) / self.ky - at[1];
        let d = [at[0] + self.slip[0] - cars[lead].x, at[1] + self.slip[1] - cars[lead].y];
        self.view = at[0];
        for c in cars.iter_mut() { c.shift(d); }
        for p in &mut self.road { p.x += d[0]; p.y += d[1]; }
        let sy = d[1] * self.ky;
        for (m, _) in &mut self.marks { m.a[0] += d[0]; m.b[0] += d[0]; m.a[1] += sy; m.b[1] += sy; }

        // --- дорога впереди и позади ---
        let me = self.places[lead];
        while self.road.back().unwrap().x < w + s * 4.0 || self.road.len() < me.i + 130 { self.grow(); }
        let mut cut = 0;
        while self.road[cut + 1].x < -s * 4.0 && cut + 110 < me.i { cut += 1; }
        if cut > 0 { self.road.drain(..cut); self.base += cut as i64; for p in &mut self.places { p.i = p.i.saturating_sub(cut); } }
    }

    /// Сколько полудлин проехала ведущая машина.
    pub fn distance(&self) -> f32 { (self.base + self.places[self.lead].i as i64) as f32 * STEP }
    /// Отступ машины от осевой в долях половины дороги.
    pub fn offset(&self, k: usize) -> f32 { self.places[k].off / HALF }

    /// Позади машины дорога растворяется: 0 у левого края, 1 рядом с ведущей.
    fn fade(&self) -> (f32, f32) { let s = self.scale; (self.view - 7.8 * s, 1.0 / (6.3 * s)) }

    /// Прямоугольники, которые дорога и следы займут на экране.
    pub fn bounds(&self, w: f32, h: f32, mut mark: impl FnMut(f32, f32, f32, f32)) {
        let r = (HALF + SOFT) * self.scale + 2.0;
        let gone = self.fade().0;
        let v: Vec<&Point> = self.road.iter().filter(|p| p.x > (-r).max(gone - r) && p.x < w + r * 2.0).collect();
        for c in v.windows(2) {
            // четырёхугольник поперёк дороги: отмечаем кусками, чтобы не задевать лишнего
            let n = [-c[0].a.sin() * r, c[0].a.cos() * r];
            let m = (STEP * self.scale) + 2.0;
            for u in [-1.0f32, -0.6, -0.2, 0.2, 0.6] {
                let (a, b) = ([c[0].x + n[0] * u, c[0].y + n[1] * u], [c[0].x + n[0] * (u + 0.4), c[0].y + n[1] * (u + 0.4)]);
                let (y0, y1) = ((a[1].min(b[1]) - m) * self.ky, (a[1].max(b[1]) + m) * self.ky);
                let (x0, x1) = ((a[0].min(b[0]) - m).max(gone), a[0].max(b[0]) + m);
                if x1 > x0 && y1 > 0.0 && y0 < h { mark(x0, y0, x1, y1); }
            }
        }
        for (m, _) in &self.marks { if m.a[0].max(m.b[0]) > gone { mark(m.a[0].min(m.b[0]) - m.w - 1.0, m.a[1].min(m.b[1]) - m.w - 1.0, m.a[0].max(m.b[0]) + m.w + 1.0, m.a[1].max(m.b[1]) + m.w + 1.0); } }
    }

    /// Дорога и следы на ней. Место под ними уже очищено.
    /// Цвет зависит от расстояния до осевой, поэтому считается заранее: четверть точки на шаг.
    /// Таблиц две, для левой и правой стороны, а у «Чёрной ленты» ещё по одной на каждую степень накала.
    fn tables(&self) -> Vec<Vec<u32>> {
        let (s, half, o) = (self.scale, HALF * self.scale, self.opacity);
        let n = ((HALF + SOFT) * s * 4.0) as usize + 10;
        let make = |f: &dyn Fn(f32) -> u32| -> Vec<u32> { (0..n).map(|i| f(i as f32 / 4.0)).collect() };
        match self.style {
            // матовый асфальт, две тонкие линии, внешняя в повороте раскаляется
            RIBBON => (0..=HEAT).map(|q| { let q = q as f32 / HEAT as f32; make(&|d| {
                let t = (d - (HALF - 0.19) * s).abs();
                let shade = 0.20 * (1.0 - (d - half) / (0.16 * s)).clamp(0.0, 1.0);
                let glow = 0.45 * q * (1.0 - t / (0.36 * s)).max(0.0).powi(2);
                let line = (((0.020 + 0.055 * q) * s).max(0.8) + 0.5 - t).clamp(0.0, 1.0) * 0.92;
                let body = (half + 0.5 - d).clamp(0.0, 1.0);
                stack(&[([0.0; 3], shade), ([12.0, 13.0, 16.0], body), ([255.0, 52.0, 30.0], glow * body), ([255.0, 240.0 - 180.0 * q.sqrt(), 236.0 - 200.0 * q.sqrt()], line)], o)
            }) }).collect(),
            // два белых контура, рабочий стол виден насквозь
            LINES => { let t = make(&|d| { let t = (d - half).abs(); stack(&[(INK, 0.55 * (0.11 * s + 0.5 - t).clamp(0.0, 1.0)), (WHITE, ((0.056 * s).max(1.2) + 0.5 - t).clamp(0.0, 1.0))], o) }); vec![t.clone(), t] }
            BARS => vec![],
            // тёмное стекло между светящимися трубками, оранжевой слева и голубой справа. Бас раздувает свечение
            _ => [[255.0, 92.0, 40.0], [110.0, 235.0, 255.0]].iter().map(|tube| make(&|d| {
                let t = (d - half).abs();
                let u = (1.0 - t / (s * (0.27 + 0.15 * self.pulse))).max(0.0);
                let core = ((0.024 * s).max(1.0) + 0.5 - t).clamp(0.0, 1.0);
                stack(&[([7.0, 9.0, 14.0], (half + 0.5 - d).clamp(0.0, 1.0) * 0.80), (*tube, (0.62 + 0.25 * self.pulse) * u * u), (WHITE, core)], o)
            })).collect(),
        }
    }

    pub fn draw(&self, b: &mut Band, w: usize) {
        let s = self.scale;
        let (half, soft) = (HALF * s, SOFT * s);
        let n = ((half + soft) * 4.0) as usize + 10;
        let tables = self.tables();
        let rim = stack(&[(INK, 0.69)], self.opacity);
        let mut bar = (f32::MIN, 0.0f32, [0.0f32; 3], 0u32); // последняя планка: номер, длина, цвет
        let r = half + soft + 1.0;
        let (x0, per) = self.fade();
        let fade: Vec<u32> = (0..w).map(|x| { let u = ((x as f32 - x0) * per).clamp(0.0, 1.0); (u * u * (3.0 - 2.0 * u) * 256.0) as u32 }).collect();
        let clip = b.clip(IRect { x0: 0, y0: i32::MIN / 2, x1: w as i32, y1: i32::MAX / 2 });
        for i in 0..self.road.len() - 1 {
            let (p, q) = (self.road[i], self.road[i + 1]);
            if p.x.max(q.x) < (-r - 1.0).max(x0 - r) || p.x.min(q.x) > w as f32 + r { continue; }
            let end = |p: Point, r: f32| [p.x - p.a.sin() * r, (p.y + p.a.cos() * r) * self.ky];
            let v = [end(p, -r), end(q, -r), end(q, r), end(p, r)];
            let (lo, hi) = v.iter().fold((f32::MAX, f32::MIN), |m, c| (m.0.min(c[1]), m.1.max(c[1])));
            let (y0, y1) = (((lo - 0.5).ceil() as i32).max(clip.y0), ((hi - 0.5).ceil() as i32).min(clip.y1));
            if y0 >= y1 { continue; }
            let m = wrap(q.a - p.a) * 0.5 + p.a;
            let (nx, ny) = (-m.sin(), m.cos());
            let (tx, ty) = (m.cos(), m.sin());
            // путь от старта; остаток от деления, чтобы точности хватало и через сутки езды
            let along = ((self.base + i as i64) as f64 * STEP as f64).rem_euclid(BAR as f64 * 5400.0) as f32;
            let heat = (((p.k.abs() - 0.10) / 0.12).clamp(0.0, 1.0) * HEAT as f32) as usize;
            let (left, right): (&[u32], &[u32]) = match self.style {
                BARS => (&[], &[]),
                RIBBON => if p.k > 0.0 { (&tables[heat], &tables[0]) } else { (&tables[0], &tables[heat]) }, // раскаляется внешний край
                _ => (&tables[0], &tables[1]),
            };
            // стрелка попадает на этот кусок?
            let arrow = self.style == LINES && { let u = (along + STEP * 0.5).rem_euclid(ARROW) - ARROW * 0.5; u.abs() < 0.36 + STEP };
            for y in y0..y1 {
                let fy = y as f32 + 0.5;
                let (mut a, mut z) = (f32::MAX, f32::MIN);
                for k in 0..4 {
                    // концы ребра всегда в одном порядке, поэтому у соседних кусков граница совпадает точно
                    let (mut e, mut g) = (v[k], v[(k + 1) % 4]);
                    if (e[1], e[0]) > (g[1], g[0]) { std::mem::swap(&mut e, &mut g); }
                    if fy < e[1] || fy >= g[1] { continue; }
                    let x = e[0] + (g[0] - e[0]) * ((fy - e[1]) / (g[1] - e[1]));
                    a = a.min(x); z = z.max(x);
                }
                let (xa, xb) = (((a - 0.5).ceil().max(0.0)) as i32, ((z - 0.5).ceil().min(w as f32)) as i32);
                if xa >= xb { continue; }
                let mut d = (xa as f32 + 0.5 - p.x) * nx + (fy / self.ky - p.y) * ny;
                let mut e = (xa as f32 + 0.5 - p.x) * tx + (fy / self.ky - p.y) * ty;
                for (t, f) in b.row(y, xa, xb).iter_mut().zip(&fade[xa as usize..xb as usize]) {
                    // вдоль дороги: на внешней стороне дуги то же расстояние длиннее
                    let bow = (1.0 - p.k * d / s).max(0.2);
                    let c = if self.style == BARS {
                        let u = along + e / s / bow;
                        let j = (u / BAR).floor();
                        let (q, v) = (((u - (j + 0.5) * BAR) * bow * s).abs(), d.abs());
                        if q >= 0.118 * s + 0.5 { 0 } else {
                            if j != bar.0 { // цвет и длина у планки свои, по её середине
                                let at = (i as f32 + ((j + 0.5) * BAR - along) / STEP).round().clamp(0.0, (self.road.len() - 1) as f32) as usize;
                                let hot = ((self.road[at].k.abs() - 0.08) / 0.13).clamp(0.0, 1.0);
                                let col = [245.0 - 6.0 * hot, 245.0 - 195.0 * hot, 240.0 - 200.0 * hot];
                                bar = (j, half * (0.86 + 0.14 * (j * 0.35).sin() * (0.35 + 0.65 * self.pulse) + 0.12 * self.pulse), col, stack(&[(INK, 0.69), (col, 1.0)], self.opacity));
                            }
                            let far = bar.1;
                            if q <= 0.068 * s - 0.5 && v <= far - 0.5 { bar.3 }
                            else if q >= 0.068 * s + 0.5 && q <= 0.118 * s - 0.5 && v <= far + 0.05 * s - 0.5 { rim }
                            else {
                                let part = |a: f32, l: f32| (a * s + 0.5 - q).clamp(0.0, 1.0) * (l + 0.5 - v).clamp(0.0, 1.0);
                                stack(&[(INK, 0.69 * part(0.118, far + 0.05 * s)), (bar.2, part(0.068, far))], self.opacity)
                            }
                        }
                    } else if arrow && d.abs() < 0.36 * s {
                        let u = (along + e / s / bow).rem_euclid(ARROW) - ARROW * 0.5;
                        let (x, v) = (u * s, d.abs());
                        let t = (x - 0.10 * s + v).abs() * std::f32::consts::FRAC_1_SQRT_2;
                        let end = (0.25 * s + 0.5 - v).clamp(0.0, 1.0);
                        stack(&[(INK, 0.53 * (0.09 * s + 0.5 - t).clamp(0.0, 1.0) * end), (WHITE, ((0.042 * s).max(1.0) + 0.5 - t).clamp(0.0, 1.0) * end)], self.opacity)
                    } else { (if d < 0.0 { left } else { right })[((d.abs() * 4.0) as usize).min(n - 1)] };
                    *t = if *f == 256 { c } else { ((c & 0xff00ff) * f >> 8 & 0xff00ff) | ((c >> 8 & 0xff00ff) * f & 0xff00ff00) };
                    d += nx; e += tx;
                }
            }
        }
        // на чёрной дороге резина светлее неё, на прозрачной темнее
        let rubber = if self.style == LINES || self.style == BARS { [14, 14, 18] } else { [72, 74, 82] };
        for (m, age) in &self.marks {
            let (dx, dy) = (m.b[0] - m.a[0], m.b[1] - m.a[1]);
            let l2 = dx * dx + dy * dy;
            if l2 < 1e-4 { continue; }
            let q = b.clip(IRect { x0: (m.a[0].min(m.b[0]) - m.w - 1.0) as i32, y0: (m.a[1].min(m.b[1]) - m.w - 1.0) as i32, x1: (m.a[0].max(m.b[0]) + m.w + 2.0) as i32, y1: (m.a[1].max(m.b[1]) + m.w + 2.0) as i32 });
            let k = m.strength.min(1.0) * (1.0 - age / self.mark_life).clamp(0.0, 1.0) * 120.0;
            let l = l2.sqrt();
            for y in q.y0..q.y1 { for x in q.x0..q.x1 {
                let (px, py) = (x as f32 + 0.5 - m.a[0], y as f32 + 0.5 - m.a[1]);
                let u = (px * dx + py * dy) / l2;
                if !(0.0..1.0).contains(&u) { continue; } // без закруглений, чтобы стыки не темнели
                let c = (m.w + 0.5 - ((px * dy - py * dx) / l).abs()).clamp(0.0, 1.0) * k * fade[x as usize] as f32 / 256.0;
                if c >= 1.0 { over(b.px(x, y), premul(rubber, c as u32)); }
            }}
        }
    }
}
