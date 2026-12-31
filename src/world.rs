//! Несколько машин сразу: каждая сама по себе или командой.
//!
//! Командный дрифт строится как в жизни: ведущий едет по линии, остальные повторяют её —
//! то же место, тот же угол, те же перекладки, минимальная дистанция. Ведущий здесь невидимый:
//! он едет на долю секунды впереди и оставляет запись пути, а каждая машина удерживает
//! на этой записи своё место обычной физикой (руль, газ, инерция), а не приклеена к ней.
use crate::audio::{Features, CALM};
use crate::route::{Route, DRIFTER, FREE, MIX, XMAS};
use crate::tree::{Swing, Wind};
use crate::sim::{Hands, Mode, Rect, Rng, Sim, Track, Tune};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Solo,     // каждая сама, но не врезаются
    Train,    // паровозик: одна линия, бампер к бамперу
    Sync,     // строй: одинаковые дуги рядом, все перекладываются одновременно
    Carousel, // карусель: равномерно по одному большому кругу
}
pub const PLANS: [(&str, Option<Style>); 5] = [
    ("Меняются под музыку", None),
    ("Каждая сама по себе", Some(Style::Solo)),
    ("Паровозик", Some(Style::Train)),
    ("Синхронно строем", Some(Style::Sync)),
    ("Карусель", Some(Style::Carousel)),
];

#[derive(Clone, Copy)]
struct Mark { d: f32, x: f32, y: f32, phi: f32, v: f32, omega: f32, beta: f32, bend: f32, yaw: f32, turn: f32 }

/// Езда по готовому маршруту.
struct Lane { route: Route, key: (usize, usize, usize, Style, [i32; 5]), t: f32, rate: f32, gap: f32, side: Vec<f32> }

/// Характер выхлопа у каждой машины свой: как часто стреляет, насколько громко, любит ли очереди.
#[derive(Clone, Copy)]
struct Temper { eager: f32, power: f32, burst: f32, wait: f32 }

pub struct World {
    pub driver: Option<(usize, Hands)>, // какой машиной управляет человек
    drove: Option<usize>, guest: Option<[f32; 4]>,
    tempers: Vec<Temper>, shot: (u32, u32), calm: f32, pub salvos: u32,
    pub route: usize, // номер в ROUTES
    lane: Option<Lane>, pub hub: Option<[f32; 4]>, // сцена «Дрифтера»: середина, радиус, полудлина машин
    swing: Option<(Swing, [i32; 6], f32)>, pub fir: Option<[f32; 4]>, pub winds: Vec<Option<Wind>>, // маршрут Christmas: качание вокруг ёлки, где она стоит, сколько намотала каждая машина
    mix: usize, mix_t: f32, place: usize,
    pub cars: Vec<Sim>,
    ghost: Sim,
    path: VecDeque<Mark>, dist: f32,
    pub style: Style, fresh: bool,
    slots: Vec<usize>, // slots[номер машины] = место в строю
    backs: Vec<f32>, creep: Vec<f32>, // на сколько каждое место позади ведущего вдоль линии
    gap: f32, hold: f32, beats: u32, drops: u32, was_follow: bool,
    pub plan: usize, pub spacing: f32,
    rng: Rng, seed: u64,
    base: Tune, rush: f32, // ползунки как есть и напор музыки
}

fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }

/// Места в синхронном строю. Соседи не ближе 2,6 полудлины: так машины не задевают друг друга под любым углом.
fn formation(n: usize, k: usize) -> [f32; 2] {
    let ring = |r: f32, n: usize, k: usize| { let a = std::f32::consts::TAU * (k as f32 + 0.25) / n as f32; [r * a.cos(), r * a.sin()] };
    match n {
        0 | 1 => [0.0; 2],
        2 => ring(1.3, 2, k),
        3 => ring(1.5, 3, k),
        4 => ring(1.84, 4, k),
        5 => ring(2.21, 5, k),
        _ => [(k % 3) as f32 * 2.6 - 2.6, (k / 3) as f32 * 2.6 - 1.3],
    }
}

impl World {
    pub fn new(rects: Vec<Rect>, scale: f32, top_view: bool, seed: u64) -> Self {
        let mut ghost = Sim::new(rects.clone(), scale, top_view, seed ^ 0x5bd1e995);
        ghost.ghost = true;
        World {
            driver: None, drove: None, guest: None, tempers: vec![], shot: (0, 0), calm: 4.0, salvos: 0, route: FREE, lane: None, hub: None, swing: None, fir: None, winds: vec![], mix: 1, mix_t: 0.0, place: 0,
            cars: vec![Sim::new(rects, scale, top_view, seed)], ghost, path: VecDeque::new(), dist: 0.0, style: Style::Solo, fresh: true,
            slots: vec![0], backs: vec![], creep: vec![], gap: 2.4, hold: 0.0, beats: 0, drops: 0, was_follow: false, plan: 0, spacing: 1.0, rng: Rng(seed.wrapping_mul(31) | 1), seed, base: Tune::default(), rush: CALM,
        }
    }

    /// Свободное место подальше от первых n машин.
    fn free_spot(&mut self, n: usize) -> (f32, f32) {
        let (rects, scale, ky) = (self.cars[0].rects.clone(), self.cars[0].scale, self.cars[0].ky);
        let mut best = (-1.0, 0.0, 0.0);
        for _ in 0..30 {
            let r = rects[(self.rng.f() * rects.len() as f32) as usize % rects.len()];
            let m = (scale * 1.4).min((r.x1 - r.x0) * 0.4).min((r.y1 - r.y0) * 0.4);
            let (x, y) = (self.rng.r(r.x0 + m, r.x1 - m), self.rng.r(r.y0 + m, r.y1 - m) / ky);
            let d = self.cars[..n].iter().map(|o| (o.x - x).hypot(o.y - y)).fold(f32::MAX, f32::min);
            if d > best.0 { best = (d, x, y); }
        }
        (best.1, best.2)
    }

    pub fn set_count(&mut self, n: usize) {
        let n = n.clamp(1, 8);
        while self.cars.len() < n {
            let k = self.cars.len();
            let a = &self.cars[0];
            let mut c = Sim::new(a.rects.clone(), a.scale, a.ky == 1.0, self.seed.wrapping_add(k as u64 * 7919));
            (c.x, c.y) = self.free_spot(k);
            c.phi = self.rng.r(-3.1, 3.1);
            self.cars.push(c);
            self.fresh = true;
        }
        if self.cars.len() > n { self.cars.truncate(n); self.fresh = true; }
    }

    pub fn set_tune(&mut self, t: Tune) { self.base = t; self.apply(); }
    /// Настройки машин с учётом музыки: быстрее темп и жёстче звук, быстрее езда.
    /// Когда много машин едут порознь, прибавка меньше: на экране тесно.
    fn apply(&mut self) {
        let t = Tune { speed: (self.base.speed * (1.0 + 0.85 * (self.rush.min(0.8) - CALM) * if self.style == Style::Solo { 1.0 - 0.2 * (self.cars.len() as f32 - 3.0).clamp(0.0, 4.0) } else { 1.0 })).min(self.base.speed.max(1.9)), ..self.base };
        let n = self.cars.len() as f32;
        // дым делим: от шести машин его больше, чем от одной, но экран не должен утонуть
        let share = n.powf(-0.40);
        for c in &mut self.cars { c.tune = Tune { smoke: t.smoke * share, ..t }; c.smoke_cap = 260.0 * share; }
        self.ghost.tune = t;
    }
    pub fn set_view(&mut self, scale: f32, top: bool) {
        if self.ghost.scale == scale && (self.ghost.ky == 1.0) == top { return; } // сменили только цвет
        for c in self.cars.iter_mut().chain([&mut self.ghost]) { c.set_view(scale, top); }
        self.fresh = true;
    }
    /// Сменились экраны. shift — на сколько сдвинулось начало координат, чтобы машины остались на месте.
    pub fn set_screen(&mut self, rects: Vec<Rect>, shift: [f32; 2]) {
        let mut lost = vec![];
        for (i, c) in self.cars.iter_mut().chain([&mut self.ghost]).enumerate() {
            if c.set_screen(rects.clone(), shift) { lost.push(i); }
        }
        // кто остался на выключенном экране, переезжает на свободное место
        for i in lost { if i < self.cars.len() { let p = self.free_spot(i); (self.cars[i].x, self.cars[i].y) = p; } }
        self.fresh = true;
    }
    pub fn ghost_mode(&self) -> Mode { self.ghost.mode }
    pub fn pop_now(&mut self) { for c in &mut self.cars { c.pop_now(); } }
    /// Сообщить курсор до проверки idle: движение мыши должно будить припаркованных.
    pub fn peek_cursor(&mut self, c: Option<[f32; 2]>) { if self.cars.len() == 1 { self.cars[0].set_cursor(c); } else { self.ghost.set_cursor(c); } }
    pub fn idle(&self) -> bool { self.cars.iter().all(|c| c.idle()) && (self.cars.len() == 1 || !self.ghost.woken()) }

    /// Поместится ли синхронный строй хотя бы на небольшой дуге.
    fn sync_fits(&self) -> bool {
        let s = self.ghost.scale;
        let pad = self.pad(Style::Sync);
        self.ghost.rects.iter().any(|r| (r.x1 - r.x0).min((r.y1 - r.y0) / self.ghost.ky) / 2.0 > s * 3.2 + pad)
    }
    fn pad(&self, st: Style) -> f32 {
        if st != Style::Sync { return 0.0; }
        let n = self.cars.len();
        (0..n).map(|k| { let o = formation(n, k); o[0].hypot(o[1]) }).fold(0.0, f32::max) * self.spacing.max(0.85) * self.ghost.scale
    }

    fn pick_style(&mut self, dt: f32, f: &Features, follow: bool) -> Style {
        let beat = f.beats != self.beats; self.beats = f.beats;
        let drop = f.drops != self.drops; self.drops = f.drops;
        if self.cars.len() < 2 { return Style::Solo; }
        let st = match PLANS[self.plan.min(PLANS.len() - 1)].1 {
            Some(s) => s,
            None => {
                if !f.silent || follow { self.hold -= dt; }
                if self.hold < -3.0 || (self.hold < 0.0 && beat) || (drop && self.hold < 12.0) {
                    let bag = [Style::Train, Style::Train, Style::Sync, Style::Sync, Style::Carousel, if self.cars.len() < 5 { Style::Solo } else { Style::Carousel }];
                    let mut s = self.style;
                    for _ in 0..12 { if s != self.style && (s != Style::Sync || self.sync_fits()) { break; } s = bag[(self.rng.f() * 6.0) as usize % 6]; }
                    self.hold = self.rng.r(16.0, 26.0);
                    s
                } else { self.style }
            }
        };
        // за курсором ездят цепочкой: ведущий ловит мышь, остальные за ним
        if follow { return Style::Train; }
        if st == Style::Sync && !self.sync_fits() { Style::Train } else { st }
    }

    fn at(&self, d: f32) -> Mark {
        let first = self.path[0];
        if d <= first.d { // машина ещё не дождалась своей очереди: место на продолжении линии назад
            let b = d - first.d;
            return Mark { x: first.x + first.phi.cos() * b, y: first.y + first.phi.sin() * b, d, omega: 0.0, beta: 0.0, bend: 0.0, yaw: 0.0, turn: 0.0, ..first };
        }
        let i = self.path.partition_point(|m| m.d < d);
        if i >= self.path.len() { return *self.path.back().unwrap(); }
        let (a, b) = (self.path[i - 1], self.path[i]);
        let u = ((d - a.d) / (b.d - a.d).max(1e-3)).clamp(0.0, 1.0);
        let l = |p: f32, q: f32| p + (q - p) * u;
        Mark { d, x: l(a.x, b.x), y: l(a.y, b.y), phi: a.phi + wrap(b.phi - a.phi) * u, v: l(a.v, b.v), omega: l(a.omega, b.omega), beta: l(a.beta, b.beta), bend: l(a.bend, b.bend), yaw: l(a.yaw, b.yaw), turn: l(a.turn, b.turn) }
    }

    /// Во что машине обойдётся дорога до места: считаем оттуда, где она окажется по инерции.
    fn cost(&self, i: usize, p: [f32; 2]) -> f32 {
        let c = &self.cars[i];
        let l = c.v * 0.45;
        (c.x + c.phi.cos() * l - p[0]).powi(2) + (c.y + c.phi.sin() * l - p[1]).powi(2)
    }

    /// Раздать места так, чтобы машины меньше пересекали друг другу дорогу.
    fn assign(&mut self, places: &[[f32; 2]]) {
        let n = self.cars.len();
        self.slots = (0..n).collect();
        for _ in 0..20 { if !self.swap(places, 0.0, |_| true) { break; } }
    }

    /// Обменяться местами, если так обеим ближе в сумме. Возвращает, поменялся ли кто-нибудь.
    fn swap(&mut self, places: &[[f32; 2]], gain: f32, free: impl Fn(&Sim) -> bool) -> bool {
        let n = self.cars.len();
        let mut any = false;
        for i in 0..n { for j in i + 1..n {
            if !free(&self.cars[i]) || !free(&self.cars[j]) { continue; }
            let (a, b) = (self.slots[i], self.slots[j]);
            let (now, then) = (self.cost(i, places[a]) + self.cost(j, places[b]), self.cost(i, places[b]) + self.cost(j, places[a]));
            if then + gain < now - 1.0 { self.slots.swap(i, j); any = true; }
        }}
        any
    }

    /// Кадр. Машина, которой управляет человек, едет отдельно, остальные катаются без неё и её объезжают.
    pub fn step(&mut self, dt: f32, f: &Features, cursor: Option<[f32; 2]>) {
        self.rush += (f.rush - self.rush) * (1.0 - (-dt / 0.9).exp());
        self.apply();
        let hands = self.driver.map(|(k, h)| (k.min(self.cars.len() - 1), h));
        let now = hands.map(|h| h.0);
        if now != self.drove {
            if let Some(c) = self.drove.and_then(|k| self.cars.get_mut(k)) { c.release(); }
            self.drove = now;
            self.fresh = true; self.lane = None; self.swing = None;
        }
        let Some((k, h)) = hands else { self.guest = None; self.rest(dt, f, cursor); self.separate(dt); return };
        let mut c = self.cars.remove(k);
        c.hands = Some(h); c.letgo = false;
        c.dodge = (0.0, 1.0); c.zones.clear(); c.rail = None;
        c.step(dt, f);
        self.guest = Some([c.x, c.y, c.phi.cos() * c.v, c.phi.sin() * c.v]);
        if !self.cars.is_empty() { self.rest(dt, f, cursor); } else { self.winds.clear(); if self.route != XMAS { self.fir = None; } }
        self.cars.insert(k, c);
        if self.winds.len() >= k { self.winds.insert(k, None); } // машина человека гирлянду не тянет
        self.separate(dt);
    }

    /// Выстрелы. У каждой машины свой ритм, но изредка вся компания бахает разом или волной.
    fn shots(&mut self, dt: f32, f: &Features, follow: bool) {
        let n = self.cars.len();
        while self.tempers.len() < n {
            let r = &mut self.rng;
            let t = Temper { eager: r.r(0.55, 1.45), power: r.r(0.82, 1.22), burst: r.r(0.15, 0.75), wait: r.r(0.3, 2.5) };
            self.tempers.push(t);
        }
        let i = if follow { 0.45 + 0.55 * f.intensity } else { f.intensity };
        let (beat, drop) = (f.beats != self.shot.0, f.drops != self.shot.1);
        self.shot = (f.beats, f.drops);
        self.calm -= dt;
        for t in &mut self.tempers { t.wait -= dt; }
        let rate = self.cars[0].tune.fire_rate;
        if rate <= 0.0 || !(beat || drop) || f.silent && !follow { return; }
        if drop || (i > 0.66 && self.calm <= 0.0 && self.rng.f() < 0.35) { // все вместе
            self.salvos += 1;
            self.calm = self.rng.r(9.0, 18.0) / rate.max(0.4) / (1.0 + f.rush);
            let wave = !drop && self.style == Style::Train && self.rng.f() < 0.5;
            let shots = if drop { 4 } else { 2 + (self.rng.f() * 2.0) as usize };
            for k in 0..n {
                let place = self.slots.get(k).copied().unwrap_or(k) as f32;
                for m in 0..shots {
                    let p = self.rng.r(1.0, 1.35) * if drop { 1.12 } else { 1.0 };
                    let t = if wave { place * 0.10 + m as f32 * 0.55 } else { m as f32 * 0.14 };
                    if self.cars[k].mode != Mode::Park { self.cars[k].pop_in(t, p); }
                }
                self.tempers[k].wait = self.rng.r(1.0, 2.6);
            }
            return;
        }
        if i < 0.58 || self.calm > 8.0 && self.rng.f() < 0.5 { return; }
        // по одной: кто первый решился, тот и стреляет, следующая заметно позже
        let from = (self.rng.f() * n as f32) as usize;
        let mut at = 0.0;
        for k in (0..n).map(|k| (k + from) % n) {
            let t = self.tempers[k];
            if t.wait > 0.0 || self.cars[k].mode == Mode::Park || self.rng.f() > (0.25 + 0.75 * ((i - 0.58) / 0.30).clamp(0.0, 1.0)) * t.eager * rate.min(1.6) { continue; }
            let p = (0.62 + 0.55 * i) * t.power * self.rng.r(0.85, 1.12);
            self.cars[k].pop_in(at, p);
            let mut d = at;
            for _ in 0..3 { if self.rng.f() > t.burst * (0.5 + 0.5 * i) * rate.min(1.5) { break; } d += self.rng.r(0.09, 0.15); let q = p * self.rng.r(0.6, 0.95); self.cars[k].pop_in(d, q); }
            self.tempers[k].wait = self.rng.r(0.9, 3.2) / (t.eager * rate.max(0.3)) / (1.0 + 0.8 * f.rush);
            at = d + self.rng.r(0.16, 0.42);
        }
    }

    fn rest(&mut self, dt: f32, f: &Features, cursor: Option<[f32; 2]>) {
        let n = self.cars.len();
        let follow = cursor.is_some();
        let st = self.pick_style(dt, f, follow);
        if n > 1 { self.shots(dt, f, follow); } else { self.shot = (f.beats, f.drops); }
        if self.route == XMAS && !follow {
            self.around(dt, f);
            self.was_follow = false;
            return;
        }
        self.fir = None; self.winds.clear();
        if self.swing.take().is_some() { self.fresh = true; self.lane = None; for c in &mut self.cars { c.regroup(); } }
        if self.route != FREE && !follow {
            self.ride(dt, f, st);
            self.was_follow = false;
            return;
        }
        self.hub = None;
        if self.lane.take().is_some() {
            self.fresh = true;
            for c in &mut self.cars { c.regroup(); }
        }
        if n == 1 {
            let c = &mut self.cars[0];
            c.track = None; c.mute = false; c.dodge = (0.0, 1.0); c.zones.clear(); c.tight = 1.0;
            c.set_cursor(cursor);
            c.step(dt, f);
            self.style = Style::Solo; self.fresh = true; self.was_follow = follow;
            return;
        }
        let changed = st != self.style || self.fresh || follow != self.was_follow;
        let from_solo = self.style == Style::Solo || self.fresh;
        self.style = st; self.was_follow = follow;

        if st == Style::Solo {
            if changed {
                // разъезжаемся в разные стороны
                let n = self.cars.len() as f32;
                let (mx, my) = self.cars.iter().fold((0.0, 0.0), |a, c| (a.0 + c.x / n, a.1 + c.y / n));
                for c in &mut self.cars { c.mute = false; c.regroup(); c.leave([mx, my]); }
            }
            self.fresh = false;
            self.solo(dt, f);
        } else {
            self.group(dt, f, cursor, changed, from_solo);
            self.fresh = false;
        }
    }

    /// Christmas: все машины симметрично вокруг ёлки, каждая на своей гирлянде.
    fn around(&mut self, dt: f32, f: &Features) {
        let n = self.cars.len();
        let (s, ky) = (self.cars[0].scale, self.cars[0].ky);
        self.hub = None;
        if self.lane.take().is_some() { for c in &mut self.cars { c.regroup(); } }
        let r = self.cars[0].rects[self.place % self.cars[0].rects.len()];
        let key = [r.x0 as i32, r.y0 as i32, r.x1 as i32, r.y1 as i32, (s * 10.0) as i32, n as i32];
        let at = [(r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0 / ky];
        let changed = self.swing.as_ref().is_none_or(|w| w.1 != key);
        if changed {
            let far = (r.x1 - r.x0).min((r.y1 - r.y0) / ky) / 2.0 - s * 1.35;
            let mut w = Swing::new(at, far, s);
            w.start(&self.cars[0]);
            let rate = self.swing.as_ref().map_or(0.0, |w| w.2);
            self.swing = Some((w, key, rate));
            for c in &mut self.cars { c.rail = None; }
        }
        self.fir = Some([at[0], at[1] * ky, 0.0, s]);
        if self.guest.is_none() { self.guest = Some([at[0], at[1], 0.0, 0.0]); } // сквозь ёлку не ездят
        self.style = if n < 2 { Style::Solo } else { Style::Carousel };
        let tn = self.cars[0].tune;
        let want = if f.silent { 0.0 } else { tn.speed * tn.weight.powf(-0.25) * (0.50 + 0.50 * f.intensity) };
        let all = self.cars.iter().all(|c| c.railed());
        let (w, _, rate) = self.swing.as_mut().unwrap();
        *rate += (want - *rate) * (1.0 - (-dt / 0.7).exp());
        if f.silent && *rate < 0.02 { *rate = 0.0; }
        let rate = *rate;
        if !w.go && (all || w.wait > 15.0) { w.go = true; }
        let was = w.flip();
        w.step(dt * rate);
        let turned = w.go && was < 0.55 && w.flip() >= 0.55;
        let lean = tn.drift * ((rate - 0.15) / 0.35).clamp(0.0, 1.0);
        let refs: Vec<Track> = (0..n).map(|k| w.place(k, n, rate, lean)).collect();
        let (psi, turn, go) = (w.psi(), w.turn, w.go);
        let pl: Vec<_> = refs.iter().map(|r| [r.x, r.y]).collect();
        if changed { self.assign(&pl); } else if !go { self.swap(&pl, (s * 2.0).powi(2), |c| c.locked < 0.3 && !c.railed()); }
        self.winds.clear();
        for i in 0..n {
            let (k, dodge) = (self.slots[i], self.dodge(i, true));
            let late = self.rng.r(0.0, 0.35);
            let shot = turned && self.rng.f() < 0.55 * tn.fire_rate;
            let c = &mut self.cars[i];
            c.mute = n > 1;
            c.set_cursor(None);
            c.track = if f.silent { None } else { Some(refs[k]) };
            // стала на линию: дальше точно по ней. В тишине доезжает и замирает там же, где остановилось время
            if c.railed() || (!f.silent && c.on_rail(&refs[k])) { c.rail = Some(refs[k]); }
            c.dodge = dodge;
            c.tune.smoke *= 0.55; // дым не должен прятать гирлянду
            if shot { c.pop_in(late, 0.9); }
            c.step(dt, f);
            self.winds.push(c.railed().then_some(Wind { psi, from: turn + std::f32::consts::TAU * k as f32 / n as f32 }));
        }
    }

    /// Маршрут: у каждой машины своё место на линии, рассчитанное по времени круга.
    fn ride(&mut self, dt: f32, f: &Features, st: Style) {
        let n = self.cars.len();
        let (s, ky) = (self.cars[0].scale, self.cars[0].ky);
        // «Меняются»: другой маршрут каждые полминуты; если экранов несколько, заодно и экран
        if !f.silent { self.mix_t -= dt; }
        if self.mix_t <= 0.0 {
            self.mix_t = self.rng.r(24.0, 34.0);
            let next = 1 + (self.rng.f() * (MIX - 1) as f32) as usize % (MIX - 1);
            self.mix = if next == self.mix { next % (MIX - 1) + 1 } else { next };
            self.place += 1;
        }
        let which = if self.route == MIX { self.mix } else { self.route.min(DRIFTER) };
        let rects = &self.cars[0].rects;
        let place = self.place % rects.len();
        let r = rects[place];
        // вокруг сцены едут ровным кольцом, как бы ни катались обычно
        let st = if n < 2 { Style::Solo } else if which == DRIFTER { Style::Carousel } else { st };
        let fits = |pad: f32| (r.x1 - r.x0).min((r.y1 - r.y0) / ky) / 2.0 > s * 3.4 + pad;
        let st = if st == Style::Sync && !fits(self.pad(Style::Sync)) { Style::Train } else { st };
        let key = (which, place, n, st, [r.x0 as i32, r.y0 as i32, r.x1 as i32, r.y1 as i32, (s * 10.0 + self.spacing * 1e4) as i32]);
        let changed = self.lane.as_ref().map_or(true, |l| l.key != key);
        if changed {
            let pad = s * 1.35 + if st == Style::Sync { self.pad(Style::Sync) } else { 0.0 };
            let (w, h) = ((r.x1 - r.x0 - pad * 2.0).max(s * 4.0), ((r.y1 - r.y0) / ky - pad * 2.0).max(s * 4.0));
            self.hub = if which == DRIFTER { let q = w.min(h) / 2.0 - s * 1.9; (q > s * 1.6).then_some([(r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0 / ky, q, s]) } else { None };
            let route = Route::new(which, [(r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0 / ky], w, h, s);
            let gap = match st { Style::Sync => 0.0, Style::Train => route.close_gap(n, s, self.spacing), _ => route.even_gap(n, s) };
            // начать с того места маршрута, которое ближе к первой машине
            let c = &self.cars[0];
            let t = (0..200).map(|i| i as f32 / 200.0 * route.period).min_by(|a, b| {
                let d = |t: f32| { let p = route.at(t); (p.x - c.x).hypot(p.y - c.y) + s * 2.0 * (1.0 - (p.phi - c.phi).cos()) };
                d(*a).total_cmp(&d(*b))
            }).unwrap_or(0.0);
            let rate = self.lane.as_ref().map_or(0.0, |l| l.rate);
            self.lane = Some(Lane { route, key, t, rate, gap, side: vec![0.0; n] });
        }
        // через сцену не ездят, даже когда спешат к своему месту
        if let (Some([x, y, q, _]), None) = (self.hub, self.guest) { if q > s * 2.8 { self.guest = Some([x, y, 0.0, 0.0]); } }
        self.style = st;
        let tn = self.cars[0].tune;
        let want = if f.silent { 0.0 } else { tn.speed * tn.weight.powf(-0.25) * (0.52 + 0.56 * f.intensity) * (1.0 + 0.05 * f.bass) };
        let q = self.spacing.max(0.85) * s;
        let refs: Vec<Track> = {
            let l = self.lane.as_mut().unwrap();
            l.rate += (want - l.rate) * (1.0 - (-dt / 0.7).exp());
            l.t += l.rate * dt;
            let l = &*l;
            // медленно едем — почти без заноса
            let slip = tn.drift * ((l.rate - 0.35) / 0.35).clamp(0.0, 1.0);
            (0..n).map(|k| {
                let t = l.t - l.gap * k as f32;
                let p = l.route.at(t);
                let o = if st == Style::Sync { let o = formation(n, k); [o[0] * q, o[1] * q] } else { [0.0; 2] };
                // как линия и угол меняются дальше: машина успевает подготовиться и не дёргается
                let (h, r) = (0.06, l.rate);
                let (b, c) = (l.route.at(t - h), l.route.at(t + h));
                let side = |p: f32| (p * slip).clamp(-1.36, 1.36);
                let (db, d2) = ((side(c.beta) - side(b.beta)) / (2.0 * h) * r, (side(c.beta) + side(b.beta) - 2.0 * side(p.beta)) / (h * h) * r * r);
                let bend = (c.omega - b.omega) / (2.0 * h) * r * r;
                Track { x: p.x + o[0], y: p.y + o[1], phi: p.phi, v: p.v * r, omega: p.omega * r, beta: side(p.beta), bend, yaw: p.omega * r + db, turn: bend + d2, acc: (c.v - b.v) / (2.0 * h) * r * r }
            }).collect()
        };
        let pl: Vec<_> = refs.iter().map(|r| [r.x, r.y]).collect();
        // пока едут к своим местам, могут и передумать, если дороги пересеклись
        if changed { self.assign(&pl); } else { self.swap(&pl, (s * 2.0).powi(2), |c| c.locked < 0.3); }
        for i in 0..n {
            let k = self.slots[i];
            let dodge = self.dodge(i, true);
            // перекладка: сброс газа, хлопок
            let flip = { let l = self.lane.as_mut().unwrap(); let b = refs[k].beta; let was = l.side[i]; if b.abs() > 0.25 { l.side[i] = b.signum(); } was != 0.0 && l.side[i] != was };
            let shot = flip && self.rng.f() < if n > 1 { 0.3 } else { 0.6 } * tn.fire_rate;
            let late = if n > 1 { self.rng.r(0.0, 0.4) } else { 0.04 };
            let c = &mut self.cars[i];
            c.mute = n > 1;
            c.set_cursor(None);
            c.track = if f.silent { None } else { Some(refs[k]) };
            c.dodge = dodge;
            if shot { c.pop_in(late, 0.9); }
            c.step(dt, f);
        }
    }

    fn solo(&mut self, dt: f32, f: &Features) {
        let n = self.cars.len();
        // круги соседей заняты: свою дугу каждый старается выбрать в стороне
        let zone: Vec<([f32; 2], f32)> = self.cars.iter().map(|c| c.zone()).collect();
        for i in 0..n {
            let z = (0..n).filter(|j| *j != i).map(|j| zone[j]).collect();
            self.cars[i].zones = z;
            self.cars[i].tight = (1.18 - 0.07 * n as f32).min(1.0); // чем теснее, тем меньше круги
            self.cars[i].dodge = self.dodge(i, false);
        }
        for c in &mut self.cars { c.mute = true; c.set_cursor(None); c.step(dt, f); }
    }

    /// Кто может столкнуться в ближайшую секунду: задний притормаживает и уходит в сторону.
    fn dodge(&self, i: usize, grouped: bool) -> (f32, f32) {
        let a = &self.cars[i];
        let s = a.scale;
        let (mut steer, mut brake) = (0.0f32, 1.0f32);
        let av = [a.phi.cos() * a.v, a.phi.sin() * a.v];
        for (j, b) in self.cars.iter().enumerate() {
            // те, кто уже встал в строй, держат дистанцию сами
            if j == i { continue; }
            // и чем ближе обе к своим местам, тем меньше шарахаются друг от друга: места уже разведены
            let mut calm = 1.0;
            if grouped {
                // в цепочке это касается только соседей: пересекая линию хвоста, головные всё равно должны разъехаться,
                // а на маршруте разъезд просчитан заранее
                let (p, q) = (self.slots[i], self.slots[j]);
                if self.lane.is_some() || self.style != Style::Train || p.abs_diff(q) == 1 {
                    if a.locked > 0.6 && b.locked > 0.6 { continue; }
                    calm = 1.0 - 0.85 * a.near * b.near;
                }
            }
            let r = [b.x - a.x, b.y - a.y];
            let rv = [b.phi.cos() * b.v - av[0], b.phi.sin() * b.v - av[1]];
            let t = (-(r[0] * rv[0] + r[1] * rv[1]) / (rv[0] * rv[0] + rv[1] * rv[1]).max(1.0)).clamp(0.0, 1.5);
            let near = (r[0] + rv[0] * t).hypot(r[1] + rv[1] * t) / s;
            let sev = (1.0 - near / 2.8).max(0.0) * (1.0 - 0.33 * t) * calm;
            if sev <= 0.0 || r[0].hypot(r[1]) > s * 9.0 { continue; }
            let ahead = r[0] * a.phi.cos() + r[1] * a.phi.sin();
            // в строю дорогу уступает та, что ещё едет к своему месту
            let yields = if grouped && (a.locked - b.locked).abs() > 0.3 { a.locked < b.locked } else if grouped { self.slots[i] > self.slots[j] } else { ahead > 0.0 || (ahead > -s * 0.7 && i > j) };
            if yields { brake = brake.min(1.0 - if grouped { 0.3 } else { 1.7 } * sev); }
            let sev = if yields { sev } else { sev * 0.2 };
            // уходим от того места, где разминулись бы ближе всего; сторона меняется плавно
            let miss = [r[0] + rv[0] * t, r[1] + rv[1] * t];
            let miss = (a.phi.cos() * miss[1] - a.phi.sin() * miss[0]) / s;
            let away = (miss * 1.6 + if i > j { 0.25 } else { -0.25 }).clamp(-1.0, 1.0);
            steer -= away * sev * if grouped { 1.8 } else { 5.5 };
        }
        if let Some([x, y, vx, vy]) = self.guest { // человек едет куда хочет, уступают ему
            let (r, rv) = ([x - a.x, y - a.y], [vx - av[0], vy - av[1]]);
            let t = (-(r[0] * rv[0] + r[1] * rv[1]) / (rv[0] * rv[0] + rv[1] * rv[1]).max(1.0)).clamp(0.0, 1.8);
            let sev = (1.0 - (r[0] + rv[0] * t).hypot(r[1] + rv[1] * t) / s / 3.3).max(0.0) * (1.0 - 0.33 * t);
            if sev > 0.0 && r[0].hypot(r[1]) < s * 8.0 {
                let side = a.phi.cos() * r[1] - a.phi.sin() * r[0];
                if r[0] * a.phi.cos() + r[1] * a.phi.sin() > 0.0 { brake = brake.min(1.0 - 0.4 * sev); }
                steer -= if side < 0.0 { -1.0 } else { 1.0 } * sev * 5.0;
            }
        }
        (steer.clamp(-3.0, 3.0), brake.max(0.1))
    }

    fn group(&mut self, dt: f32, f: &Features, cursor: Option<[f32; 2]>, changed: bool, from_solo: bool) {
        let n = self.cars.len();
        let s = self.ghost.scale;
        let st = self.style;
        if from_solo { // ведущий продолжает движение первой машины
            let c = &self.cars[0];
            let g = &mut self.ghost;
            g.copy_motion(c);
            g.regroup();
            self.path.clear(); self.dist = 0.0;
        }
        self.ghost.pad = self.pad(st);
        let circ = std::f32::consts::TAU;
        self.ghost.min_r = match st { Style::Train => (n as f32 * 2.5 * self.spacing.max(0.9) + 3.0) / circ, Style::Carousel => (n as f32 * 2.75 / circ).max(2.6), _ => 0.0 };
        self.ghost.carousel = st == Style::Carousel;
        self.ghost.trail.clear(); self.ghost.tail.clear();
        if st != Style::Sync && self.path.len() > 2 && self.backs.len() == n {
            let far = self.backs[n - 1] / s + 1.0;
            self.ghost.trail = (0..(far * 2.0) as usize).map(|i| { let m = self.at(self.dist - i as f32 * 0.5 * s); [m.x, m.y] }).collect();
            self.ghost.tail = self.backs.iter().map(|b| b / s + 0.3).collect();
        }
        // колонна едет с одной скоростью, а повороты у всех свои: ведущий не разгоняется, пока хвост ещё в крутой дуге
        self.ghost.cap = f32::MAX;
        if st != Style::Sync && self.path.len() > 2 && self.backs.len() == n {
            let v = self.ghost.v;
            for b in &self.backs { for ahead in [-0.2f32, 0.0, 0.2, 0.4] {
                let m = self.at(self.dist - v * 0.22 - b + v * ahead);
                if m.v > s * 0.8 { self.ghost.cap = self.ghost.cap.min((10.0 * s * m.v / m.omega.abs().max(0.05)).sqrt()); }
            }}
        }
        // строй ещё собирается: ведущий не торопится и даёт себя догнать
        let ready = self.cars.iter().map(|c| c.locked).sum::<f32>() / n as f32;
        self.ghost.cap = self.ghost.cap.min(s * 9.0 * (0.3 + 0.7 * ready));
        self.ghost.set_cursor(cursor);
        let (ox, oy) = (self.ghost.x, self.ghost.y);
        self.ghost.step(dt, f);
        let g = &self.ghost;
        self.dist += (g.x - ox).hypot(g.y - oy);
        let m = Mark { d: self.dist, x: g.x, y: g.y, phi: g.phi, v: g.v, omega: g.omega(), beta: g.beta, bend: g.motion().0, yaw: g.motion().1, turn: g.motion().2 };
        let long = self.path.len() > 1;
        match self.path.back_mut() {
            Some(b) if self.dist - b.d < s * 0.03 && long => { let d = b.d; *b = Mark { d, ..m }; }
            _ => self.path.push_back(m),
        }
        while self.path.len() > 2 && self.path[1].d < self.dist - s * 90.0 { self.path.pop_front(); }

        // дистанция вдоль линии: в заносе машины стоят боком и могут прижаться теснее
        let want = match st {
            Style::Carousel if g.mode == Mode::Drift || g.mode == Mode::Eight => (circ * g.turn_radius() / s / n as f32).clamp(2.4, 14.0),
            Style::Carousel => 3.2,
            _ => (2.6 - 0.42 * (g.beta.abs() / 0.9).min(1.0)) * self.spacing * (1.0 + 0.4 * (self.rush - CALM).clamp(0.0, 0.6)), // быстрее едем, больше дистанция
        };
        if changed { self.gap = want; }
        self.gap += (want - self.gap).clamp(-1.3 * dt, 1.1 * dt);

        let (gv, parked) = (g.v, g.mode == Mode::Park);
        let head = self.dist - gv * 0.22; // ведущий чуть впереди: машины видят, что будет дальше
        // на изгибе вдоль линии далеко, а по прямой близко: отодвигаем, пока не станет безопасно
        let gap = self.gap * s;
        let mut want = vec![0.0f32; n];
        if st != Style::Sync {
            let mut pts = vec![self.at(head)];
            for k in 1..n {
                let mut b = want[k - 1] + gap;
                let lim = b + gap * 1.8;
                let safe = |m: &Mark| pts.iter().rev().take(3).all(|p| (p.x - m.x).hypot(p.y - m.y) >= gap.min(s * 2.6 * self.spacing) * 0.97);
                while b < lim && !safe(&self.at(head - b)) { b += s * 0.12; }
                want[k] = b;
                pts.push(self.at(head - b));
            }
        }
        // новый строй: места сразу там, где им быть, иначе все поедут в одну точку
        if changed || self.backs.len() != n { self.backs = want.clone(); self.creep = vec![0.0; n]; }
        // места ползут вдоль линии не рывком: скорость сползания тоже набирается постепенно
        self.creep.resize(n, 0.0);
        for k in 0..n {
            let v = ((want[k] - self.backs[k]) * 1.6).clamp(-1.3 * s, 2.2 * s);
            self.creep[k] += (v - self.creep[k]) * (1.0 - (-dt / 0.30).exp());
            self.backs[k] += self.creep[k] * dt;
        }
        let acc = self.ghost.pull();
        let refs: Vec<Track> = (0..n).map(|k| {
            let back = self.backs[k];
            let p = self.at(head - back);
            // угол берём чуть раньше по линии: перекладка идёт по цепочке почти одновременно
            let b = if back > 0.0 { self.at(head - back * 0.72) } else { self.at(self.dist - gv * 0.05) };
            let o = if st == Style::Sync { let o = formation(n, k); let q = self.spacing.max(0.85) * s; [o[0] * q, o[1] * q] } else { [0.0; 2] };
            // линия та же, а едут по ней сейчас с другой скоростью
            let rate = |m: &Mark| if m.v > s * 0.4 { (gv / m.v).min(1.6) } else { 0.0 };
            let (q, qb) = (rate(&p), rate(&b));
            Track { x: p.x + o[0], y: p.y + o[1], phi: p.phi, v: (gv - self.creep[k]).max(0.0), omega: p.omega * q, beta: b.beta, bend: p.bend * q * q, yaw: p.omega * q + (b.yaw - b.omega) * qb, turn: p.bend * q * q + (b.turn - b.bend) * qb * qb, acc }
        }).collect();
        let pl: Vec<_> = refs.iter().map(|r| [r.x, r.y]).collect();
        // пока едут к своим местам, могут и передумать, если дороги пересеклись
        if changed { self.assign(&pl); } else { self.swap(&pl, (s * 2.0).powi(2), |c| c.locked < 0.3); }

        self.ghost.fired.clear(); // стреляют сами машины, см. shots
        let mut fc = *f;
        if cursor.is_some() { fc.intensity = 0.45 + 0.55 * f.intensity; }
        for i in 0..n {
            let k = self.slots[i];
            let dodge = self.dodge(i, true);
            let c = &mut self.cars[i];
            c.mute = true;
            c.set_cursor(None);
            c.track = if parked { None } else { Some(refs[k]) };
            c.dodge = dodge;
            c.step(dt, &if parked { Features { silent: true, ..fc } } else { fc });
        }
    }

    /// Последний рубеж: если машины всё-таки коснулись, мягко расталкиваем.
    fn separate(&mut self, dt: f32) {
        let n = self.cars.len();
        let solo = self.style == Style::Solo;
        let mut push = vec![[0.0f32; 2]; n];
        for i in 0..n { for j in i + 1..n {
            let (a, b) = { let (l, r) = self.cars.split_at_mut(j); (&mut l[i], &mut r[0]) };
            let s = a.scale;
            if (a.x - b.x).hypot(a.y - b.y) > s * 2.1 { continue; }
            let (ha, hb) = (a.heading(), b.heading());
            let mut worst = (0.0f32, [0.0f32; 2]);
            for p in [-0.52f32, 0.0, 0.52] { for q in [-0.52f32, 0.0, 0.52] {
                let d = [a.x + ha.cos() * p * s - b.x - hb.cos() * q * s, a.y + ha.sin() * p * s - b.y - hb.sin() * q * s];
                let l = d[0].hypot(d[1]).max(1e-3);
                let over = s * 1.04 - l;
                if over > worst.0 { worst = (over, [d[0] / l, d[1] / l]); }
            }}
            // оказались почти одна на другой: расходимся в стороны, а не дрожим на месте
            let mid = [a.x - b.x, a.y - b.y];
            if mid[0].hypot(mid[1]) < s * 0.55 {
                let side = if ha.cos() * mid[1] - ha.sin() * mid[0] >= 0.0 { 0.4 } else { -0.4 };
                let v = [mid[0] - ha.sin() * side * s, mid[1] + ha.cos() * side * s];
                let l = v[0].hypot(v[1]).max(1e-3);
                worst.1 = [v[0] / l, v[1] / l];
            }
            if worst.0 > 0.0 {
                push[i][0] += worst.1[0] * worst.0 * 9.0; push[i][1] += worst.1[1] * worst.0 * 9.0;
                push[j][0] -= worst.1[0] * worst.0 * 9.0; push[j][1] -= worst.1[1] * worst.0 * 9.0;
                if solo && worst.0 > s * 0.12 { let p = [a.x, a.y]; b.bail(p); }
            }
        }}
        // толкаем не рывком: скорость отталкивания набирается и гаснет плавно
        for (c, p) in self.cars.iter_mut().zip(push) {
            for k in 0..2 { c.shove[k] += (p[k] - c.shove[k]) * (1.0 - (-dt / 0.10).exp()); }
            c.x += c.shove[0] * dt; c.y += c.shove[1] * dt;
        }
    }
}
