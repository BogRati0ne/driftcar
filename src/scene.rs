//! Сборка кадра в прозрачный слой. Перерисовываются только изменившиеся участки.
use crate::audio::Features;
use crate::car3d::{CarRenderer, Sprite, COLORS};
use crate::skins::{camera, is_toon, skin as skin_of, Look};
use crate::cartop::TopCar;
use crate::fx::Fx;
use crate::glow::{Glow, Lit};
use crate::sim::{Mode, Sim, Skid};
use crate::tree::{shine, Spot, COLORS as STRING};

const G: usize = 64; // тайл перерисовки

const TILE: usize = 128; // тайл слоя следов

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IRect { pub x0: i32, pub y0: i32, pub x1: i32, pub y1: i32 }
impl IRect {
    pub const EMPTY: IRect = IRect { x0: i32::MAX, y0: i32::MAX, x1: i32::MIN, y1: i32::MIN };
    pub fn is_empty(&self) -> bool { self.x0 >= self.x1 || self.y0 >= self.y1 }
    pub fn add(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.x0 = self.x0.min(x0.floor() as i32); self.y0 = self.y0.min(y0.floor() as i32);
        self.x1 = self.x1.max(x1.ceil() as i32); self.y1 = self.y1.max(y1.ceil() as i32);
    }
    fn union(&self, o: &IRect) -> IRect {
        if self.is_empty() { return *o; } if o.is_empty() { return *self; }
        IRect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    pub fn clip(&self, w: usize, h: usize) -> IRect { IRect { x0: self.x0.max(0), y0: self.y0.max(0), x1: self.x1.min(w as i32), y1: self.y1.min(h as i32) } }
}

/// Горизонтальная полоса кадра: полосы рисуются параллельно.
pub struct Band<'a> { buf: &'a mut [u32], w: usize, y0: i32, y1: i32 }
impl Band<'_> {
    pub fn clip(&self, q: IRect) -> IRect {
        let r = IRect { x0: q.x0.max(0), y0: q.y0.max(self.y0), x1: q.x1.min(self.w as i32), y1: q.y1.min(self.y1) };
        if r.is_empty() { IRect { x0: 0, y0: 0, x1: 0, y1: 0 } } else { r }
    }
    pub fn width(&self) -> usize { self.w }
    #[inline] pub fn px(&mut self, x: i32, y: i32) -> &mut u32 { &mut self.buf[(y - self.y0) as usize * self.w + x as usize] }
    #[inline] pub fn row(&mut self, y: i32, a: i32, b: i32) -> &mut [u32] { let o = (y - self.y0) as usize * self.w; &mut self.buf[o + a as usize..o + b as usize] }
}

struct Slot { car: CarRenderer, sprite: Sprite, at: IRect }

pub struct Scene {
    pub w: usize, pub h: usize,
    skid: Vec<u8>, tw: usize,
    live: Vec<bool>, faded: Vec<f32>, cursor: usize, time: f32,
    gw: usize, gh: usize, cur: Vec<bool>, prev: Vec<bool>,
    slots: Vec<Slot>, tops: Vec<(usize, TopCar)>, fx: Fx, threads: usize,
    pub top_view: bool,
    pub skins: Vec<usize>, // машины берут скины по кругу
    pub skid_life: f32, // секунд, 0 = следов нет
    glow: Glow, lamp: f32, phase: f32, bass: f32,
    pub lamps: bool,        // фары включены
    pub road: Option<crate::game::Ribbon>, pub labels: Vec<crate::game::Label>, pub under: Vec<crate::game::Label>, under_was: Vec<crate::game::Label>, pub garland: Option<crate::tree::Garland>, hit: (u32, f32), // мини-игра: дорога под машиной и табло поверх всего
    pub neon: Vec<usize>,   // цвет неона для каждого скина из skins
}

#[inline] pub fn over(dst: &mut u32, src: u32) {
    let ia = 255 - (src >> 24);
    if ia == 0 { *dst = src; return; }
    let d = *dst;
    let rb = ((d & 0xff00ff) * ia + 0x800080) >> 8 & 0xff00ff;
    let ag = ((d >> 8 & 0xff00ff) * ia + 0x800080) & 0xff00ff00;
    *dst = src.wrapping_add(rb | ag);
}
#[inline] pub fn premul(rgb: [u32; 3], a: u32) -> u32 { a << 24 | (rgb[0] * a / 255) << 16 | (rgb[1] * a / 255) << 8 | rgb[2] * a / 255 }
#[inline] fn skid_px(v: u8) -> u32 { let a = v as u32 * 135 / 255; premul([18, 18, 24], a) }

impl Scene {
    pub fn new(w: usize, h: usize) -> Self {
        let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
        Scene {
            w, h, skid: vec![0; w * h], tw, live: vec![false; tw * th], faded: vec![0.0; tw * th], cursor: 0, time: 0.0,
            gw: w.div_ceil(G), gh: h.div_ceil(G), cur: vec![false; w.div_ceil(G) * h.div_ceil(G)], prev: vec![false; w.div_ceil(G) * h.div_ceil(G)],
            slots: vec![], tops: vec![], fx: Fx::new(), top_view: true, threads: std::env::var("DRIFTCAR_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4))),
            skins: vec![0], skid_life: 13.0, glow: Glow::new(), lamp: 0.0, phase: 0.0, bass: 0.0, lamps: false, neon: vec![], road: None, labels: vec![], under: vec![], under_was: vec![], garland: None, hit: (0, 0.0),
        }
    }

    /// Фары доплавно включились или выключились.
    pub fn settled(&self) -> bool { self.lamp == self.lamps as u8 as f32 }
    pub fn has_marks(&self) -> bool { self.live.iter().any(|&l| l) }

    fn stamp(&mut self, s: &Skid) {
        let r = s.w;
        let (ax, ay, bx, by) = (s.a[0], s.a[1], s.b[0], s.b[1]);
        let q = IRect { x0: (ax.min(bx) - r - 1.0) as i32, y0: (ay.min(by) - r - 1.0) as i32, x1: (ax.max(bx) + r + 2.0) as i32, y1: (ay.max(by) + r + 2.0) as i32 }.clip(self.w, self.h);
        if q.is_empty() { return; }
        let (dx, dy) = (bx - ax, by - ay);
        let l2 = (dx * dx + dy * dy).max(1e-6);
        for y in q.y0..q.y1 { for x in q.x0..q.x1 {
            let (px, py) = (x as f32 + 0.5 - ax, y as f32 + 0.5 - ay);
            let u = ((px * dx + py * dy) / l2).clamp(0.0, 1.0);
            let d = (px - dx * u).hypot(py - dy * u);
            let c = (r + 0.5 - d).clamp(0.0, 1.0) * s.strength.min(1.0) * 255.0;
            let p = &mut self.skid[y as usize * self.w + x as usize];
            *p = (*p).max(c as u8);
        }}
        for ty in q.y0 as usize / TILE..=(q.y1 - 1) as usize / TILE { for tx in q.x0 as usize / TILE..=(q.x1 - 1) as usize / TILE {
            let t = ty * self.tw + tx;
            if !self.live[t] { self.live[t] = true; self.faded[t] = self.time; }
        }}
    }

    /// Стереть всё нарисованное; вернуть, что обновить.
    pub fn clear(&mut self, buf: &mut [u32], dirty: &mut Vec<IRect>) {
        buf.fill(0); self.skid.fill(0); self.live.fill(false); self.prev.fill(false); self.under_was.clear();
        dirty.clear(); dirty.push(IRect { x0: 0, y0: 0, x1: self.w as i32, y1: self.h as i32 });
    }

    pub fn frame(&mut self, cars: &mut [Sim], f: &Features, dt: f32, buf: &mut [u32], dirty: &mut Vec<IRect>) {
        dirty.clear();
        self.time += dt;
        let (w, h, gw, gh) = (self.w, self.h, self.gw, self.gh);
        self.cur.fill(false);
        let mark = |m: &mut Vec<bool>, x0: f32, y0: f32, x1: f32, y1: f32| {
            if x1 <= 0.0 || y1 <= 0.0 || x0 >= w as f32 || y0 >= h as f32 { return; }
            for y in y0.max(0.0) as usize / G..=(y1 as usize / G).min(gh - 1) { for x in x0.max(0.0) as usize / G..=(x1 as usize / G).min(gw - 1) { m[y * gw + x] = true; } }
        };
        let mut once = vec![]; // места, которые изменились только в этом кадре
        // сцена под машинами почти не меняется: обновляем только то, что сдвинулось или сменило картинку
        for i in 0..self.under.len().max(self.under_was.len()) {
            let (a, b) = (self.under.get(i), self.under_was.get(i));
            if let (Some(a), Some(b)) = (a, b) { if a.same(b) { continue; } }
            for l in [a, b].into_iter().flatten() { once.push([l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h()) as f32]); }
        }
        self.under_was.clone_from(&self.under);
        for c in cars.iter_mut() {
            let skids = std::mem::take(&mut c.skids);
            if self.skid_life <= 0.5 { continue; }
            for s in &skids {
                self.stamp(s);
                let r = s.w + 3.0;
                once.push([s.a[0].min(s.b[0]) - r, s.a[1].min(s.b[1]) - r, s.a[0].max(s.b[0]) + r, s.a[1].max(s.b[1]) + r]);
            }
        }

        // выцветание следов: по нескольку тайлов за кадр
        let n = self.live.len();
        let mut budget = (self.live.iter().filter(|&&l| l).count() / 20 + 1).min(5);
        for _ in 0..n {
            if budget == 0 { break; }
            self.cursor = (self.cursor + 1) % n;
            let t = self.cursor;
            if !self.live[t] { continue; }
            let k = ((self.time - self.faded[t]) / self.skid_life.max(0.1) * 255.0) as u8;
            if k < 4 { continue; }
            budget -= 1;
            self.faded[t] = self.time;
            let (x0, y0) = (t % self.tw * TILE, t / self.tw * TILE);
            let (x1, y1) = ((x0 + TILE).min(w), (y0 + TILE).min(h));
            let mut any = 0u8;
            for y in y0..y1 { for s in &mut self.skid[y * w + x0..y * w + x1] { *s = s.saturating_sub(k); any |= *s; } }
            self.live[t] = any != 0;
            once.push([x0 as f32, y0 as f32, x1 as f32 - 1.0, y1 as f32 - 1.0]);
        }

        // --- машины: каждая рисуется в свой спрайт, если их много — в несколько потоков ---
        let skins: Vec<usize> = (0..cars.len()).map(|i| self.skins[i % self.skins.len()]).collect();
        for &k in &skins { if !is_toon(k) && !self.tops.iter().any(|t| t.0 == k) { self.tops.push((k, TopCar::new(&skin_of(k).look, skin_of(k).wheels, skin_of(k).lights))); } }
        while self.slots.len() < cars.len() { self.slots.push(Slot { car: CarRenderer::new(), sprite: Sprite { size: 0, argb: vec![], shadow: vec![] }, at: IRect::EMPTY }); }
        let (tops, cam) = (&self.tops, camera(self.top_view));
        let draw = |sim: &Sim, slot: &mut Slot, skin: usize| {
            let k = sim.scale * if cam.1 > 0.0 { 1.0 } else { skin_of(skin).size };
            match skin_of(skin).look {
                Look::Toon(c) => { slot.car.cam = cam; slot.car.render(&sim.pose(f, COLORS[c].1), k, &mut slot.sprite) }
                _ => tops.iter().find(|t| t.0 == skin).unwrap().1.render(&sim.pose(f, [0.0; 3]), k, &mut slot.sprite),
            }
            let (c, n) = (sim.sprite_center(), slot.sprite.size as i32);
            let (x, y) = (c[0].round() as i32 - n / 2, c[1].round() as i32 - n / 2);
            slot.at = IRect { x0: x, y0: y, x1: x + n, y1: y + n };
        };
        let slots = &mut self.slots[..cars.len()];
        let per = cars.len().div_ceil(if cars.len() > 1 { self.threads } else { 1 });
        std::thread::scope(|sc| {
            let mut parts = slots.chunks_mut(per).zip(cars.chunks(per)).zip(skins.chunks(per));
            let first = parts.next();
            let draw = &draw;
            for ((sl, ca), co) in parts { sc.spawn(move || for ((s, c), p) in sl.iter_mut().zip(ca).zip(co) { draw(c, s, *p); }); }
            if let Some(((sl, ca), co)) = first { for ((s, c), p) in sl.iter_mut().zip(ca).zip(co) { draw(c, s, *p); } }
        });

        // --- фары и неон ---
        self.lamp = if self.lamps { (self.lamp + dt / 0.25).min(1.0) } else { (self.lamp - dt / 0.25).max(0.0) };
        if cars.iter().any(|c| c.mode != Mode::Park) { self.phase += dt; }
        self.bass += (f.bass - self.bass) * (1.0 - (-dt / 0.05).exp());
        if f.beats != self.hit.0 { self.hit = (f.beats, 1.0); }
        self.hit.1 *= (-dt / 0.16).exp();
        // машина в гирлянде: лампочки переливаются, а вокруг лежит их разноцветный свет
        let strung: Vec<Vec<Spot>> = cars.iter().zip(&skins).map(|(c, &k)| {
            let Some((_, t)) = self.tops.iter().find(|t| t.0 == k && !t.1.bulbs.is_empty()) else { return vec![] };
            let (s, (sn, cs)) = (c.scale * if self.top_view { skin_of(k).size } else { 1.0 }, c.heading().sin_cos());
            let p = c.sprite_center();
            t.bulbs.iter().enumerate().map(|(i, b)| {
                let a = shine(i, self.phase, f.beats, self.hit.1);
                Spot { x: p[0] + (b.x * cs - b.y * sn) * s, y: p[1] + (b.x * sn + b.y * cs) * s, r: s * (0.085 + 0.055 * a), col: b.col, a: a * a * 1.0 }
            }).collect()
        }).collect();
        let lits: Vec<Lit> = cars.iter().zip(&skins).enumerate().map(|(i, (c, &k))| {
            let neon = self.neon.get(i % self.skins.len()).copied().unwrap_or(0);
            if neon == 0 && !strung[i].is_empty() {
                let colors = (0..256).map(|j| { let q = (j as f32 / 256.0 * 10.0 + self.phase * 0.35).rem_euclid(5.0); let (a, b, u) = (STRING[q as usize % 5], STRING[(q as usize + 1) % 5], q.fract()); std::array::from_fn(|e| a[e] + (b[e] - a[e]) * u) }).collect();
                return Lit { size: if self.top_view { skin_of(k).size } else { 1.0 }, neon: 1, lamp: self.lamp, power: 0.62 + 0.30 * self.bass, colors, mark: if c.hands.is_some() && !c.letgo && self.road.is_none() { 1.0 + c.time } else { 0.0 } };
            }
            Lit {
                size: if self.top_view { skin_of(k).size } else { 1.0 }, neon, lamp: self.lamp, power: 0.80 + 0.32 * self.bass,
                colors: if neon > 0 { Glow::colors(neon, self.phase, f.beats) } else { vec![] },
                mark: if c.hands.is_some() && !c.letgo && self.road.is_none() { 1.0 + c.time } else { 0.0 },
            }
        }).collect();

        let mut cur = std::mem::take(&mut self.cur);
        for (c, l) in cars.iter().zip(&lits) { self.glow.bounds(c, l, |a, b, x, y| mark(&mut cur, a, b, x, y)); }
        for s in &self.slots[..cars.len()] { mark(&mut cur, s.at.x0 as f32, s.at.y0 as f32, s.at.x1 as f32, s.at.y1 as f32); }
        for c in cars.iter() { Fx::fire_bounds(c, |a, b, x, y| mark(&mut cur, a, b, x, y)); }
        for c in cars.iter() { if let Some((a, b)) = tow(c) { // вдоль резинки
            let (n, m) = (((b[0] - a[0]).hypot(b[1] - a[1]) / 24.0).ceil().max(1.0), c.scale * 0.55);
            for i in 0..=n as usize { let u = i as f32 / n; let (x, y) = (a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u); mark(&mut cur, x - m, y - m, x + m, y + m); }
        } }
        if let Some(g) = &self.garland { g.bounds(|a, b, x, y| mark(&mut cur, a, b, x, y)); }
        if let Some(r) = &self.road { r.bounds(|a, b, x, y| mark(&mut cur, a, b, x, y)); }
        for l in &self.labels { mark(&mut cur, l.x as f32, l.y as f32, (l.x + l.w) as f32, (l.y + l.h()) as f32); }
        let smoke = self.fx.prepare(cars, w, h, |a, b, x, y| mark(&mut cur, a, b, x, y));
        // перерисовать: что занято сейчас, что было занято раньше, и свежие следы
        let mut todo: Vec<bool> = cur.iter().zip(&self.prev).map(|(a, b)| *a || *b).collect();
        for r in &once { mark(&mut todo, r[0], r[1], r[2], r[3]); }
        std::mem::swap(&mut self.prev, &mut cur);
        self.cur = cur;
        if !todo.iter().any(|t| *t) { return; }

        // --- сборка полосами ---
        let flashes: Vec<[f32; 3]> = cars.iter().filter_map(Fx::flash).collect();
        // дальние машины рисуются раньше ближних
        let mut order: Vec<usize> = (0..cars.len()).collect();
        order.sort_by(|a, b| cars[*a].y.total_cmp(&cars[*b].y));
        let rects: Vec<IRect> = self.slots[..cars.len()].iter().map(|s| s.at).collect();
        let (slots, fx, skid, cars, glow, lits) = (&self.slots, &self.fx, &self.skid, &*cars, &self.glow, &lits);
        let (todo_r, order, rects, flashes, road, labels, under, garland, strung) = (&todo, &order, &rects, &flashes, &self.road, &self.labels, &self.under, &self.garland, &strung);
        let compose = move |mut b: Band| {
            for gy in b.y0 as usize / G..(b.y1 as usize).div_ceil(G) { for gx in 0..gw {
                if !todo_r[gy * gw + gx] { continue; }
                let q = b.clip(IRect { x0: (gx * G) as i32, y0: (gy * G) as i32, x1: (gx * G + G) as i32, y1: (gy * G + G) as i32 });
                for y in q.y0..q.y1 {
                    let o = y as usize * w;
                    for (s, d) in skid[o + q.x0 as usize..o + q.x1 as usize].iter().zip(b.row(y, q.x0, q.x1)) { *d = if *s == 0 { 0 } else { skid_px(*s) }; }
                }
            }}
            // под машинами рисуем строго в обновляемых клетках: в остальных картинка уже лежит
            if !under.is_empty() { for gy in b.y0 as usize / G..(b.y1 as usize).div_ceil(G) {
                let mut x = 0;
                while x < gw {
                    if !todo_r[gy * gw + x] { x += 1; continue; }
                    let from = x;
                    while x < gw && todo_r[gy * gw + x] { x += 1; }
                    let q = IRect { x0: (from * G) as i32, y0: (gy * G) as i32, x1: (x * G) as i32, y1: (gy * G + G) as i32 };
                    for l in under { l.draw_in(&mut b, q); }
                }
            } }
            if let Some(r) = road { r.draw(&mut b); }
            for c in cars { fx.draw_glow(&mut b, c); }
            for &i in order { blit(&mut b, &slots[i], true); }
            for (c, l) in cars.iter().zip(lits) { glow.ground(&mut b, c, l); }
            for &i in order { blit(&mut b, &slots[i], false); }
            for (c, l) in cars.iter().zip(lits) { glow.top(&mut b, c, l); }
            for l in strung { for s in l { s.draw(&mut b); } }
            if let Some(g) = garland { g.wires(&mut b, false); }
            for c in cars { draw_tow(&mut b, c); }
            let cover = |n: usize, x: i32, y: i32| { let r = rects[n]; if x < r.x0 || y < r.y0 || x >= r.x1 || y >= r.y1 { 0 } else { slots[n].sprite.argb[((y - r.y0) * (r.x1 - r.x0) + x - r.x0) as usize] >> 24 } };
            fx.draw_smoke(&mut b, smoke, rects, cover, flashes);
            for c in cars { fx.draw_fire(&mut b, c); }
            if let Some(g) = garland { if let Some(l) = &g.tree { l.draw(&mut b); } g.wires(&mut b, true); g.lights(&mut b); }
            for l in labels { l.draw(&mut b); }
        };
        let busy = todo.iter().filter(|t| **t).count();
        let threads = if busy > 70 { self.threads } else { 1 };
        let bh = gh.div_ceil(threads) * G;
        std::thread::scope(|sc| {
            let mut parts = buf.chunks_mut(bh * w).enumerate().map(|(i, c)| { let y0 = (i * bh) as i32; let y1 = y0 + (c.len() / w) as i32; Band { buf: c, w, y0, y1 } });
            let first = parts.next();
            let compose = &compose;
            for p in parts { sc.spawn(move || compose(p)); }
            if let Some(p) = first { compose(p); }
        });

        // --- что показать: по прямоугольнику на каждую связную область ---
        let mut seen = vec![false; todo.len()];
        for s in 0..todo.len() {
            if !todo[s] || seen[s] { continue; }
            let (mut st, mut b) = (vec![s], [usize::MAX, usize::MAX, 0, 0]);
            seen[s] = true;
            while let Some(t) = st.pop() {
                let (x, y) = (t % gw, t / gw);
                b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < gw && ny < gh && todo[ny * gw + nx] && !seen[ny * gw + nx] { seen[ny * gw + nx] = true; st.push(ny * gw + nx); }
                }
            }
            dirty.push(IRect { x0: (b[0] * G) as i32, y0: (b[1] * G) as i32, x1: (b[2] * G).min(w) as i32, y1: (b[3] * G).min(h) as i32 });
        }
        // пересекающиеся области и мелочь сливаем, чтобы не дёргать систему много раз за кадр
        let area = |r: &IRect| (r.x1 - r.x0) as i64 * (r.y1 - r.y0) as i64;
        loop {
            let mut best: Option<(i64, usize, usize)> = None;
            for i in 0..dirty.len() { for j in i + 1..dirty.len() {
                let extra = area(&dirty[i].union(&dirty[j])) - area(&dirty[i]) - area(&dirty[j]);
                if best.map_or(true, |b| extra < b.0) { best = Some((extra, i, j)); }
            }}
            match best { Some((e, i, j)) if e <= 60_000 || dirty.len() > 4 => { let r = dirty.swap_remove(j); dirty[i] = dirty[i].union(&r); } _ => break }
        }
    }
}

/// Машину тянут мышкой: от носа к руке натянута резинка. Концы в точках экрана.
fn tow(c: &Sim) -> Option<([f32; 2], [f32; 2])> {
    let m = c.hands?.drag?;
    let (sn, cs) = c.heading().sin_cos();
    Some(([c.x + cs * 0.75 * c.scale, (c.y + sn * 0.75 * c.scale) * c.ky], [c.x + m[0] * c.scale, (c.y + m[1] * c.scale) * c.ky]))
}
fn draw_tow(out: &mut Band, c: &Sim) {
    let Some((a, b)) = tow(c) else { return };
    let s = c.scale;
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = (dx * dx + dy * dy).max(1e-6);
    let m = s * 0.55;
    let mut q = IRect::EMPTY; q.add(a[0].min(b[0]) - m, a[1].min(b[1]) - m, a[0].max(b[0]) + m, a[1].max(b[1]) + m);
    let q = out.clip(q);
    for y in q.y0..q.y1 {
        let py = y as f32 + 0.5;
        // только кусок строки рядом с резинкой: сама она наискосок через весь экран
        let (u0, u1) = if dy.abs() < 1.0 { (0.0, 1.0) } else { let (e, f) = ((py - m - a[1]) / dy, (py + m - a[1]) / dy); (e.min(f).clamp(0.0, 1.0), e.max(f).clamp(0.0, 1.0)) };
        let (e, f) = (a[0] + dx * u0, a[0] + dx * u1);
        for x in (e.min(f) - m).max(q.x0 as f32) as i32..((e.max(f) + m) as i32 + 1).min(q.x1) {
            let (px, qy) = (x as f32 + 0.5 - a[0], py - a[1]);
            let u = ((px * dx + qy * dy) / l2).clamp(0.0, 1.0);
            let line = (px - dx * u).hypot(qy - dy * u);
            let hand = (px - dx).hypot(qy - dy);
            let on = |d: f32| (0.5 - d).clamp(0.0, 1.0);
            let dark = on(line - s * 0.10);
            let gold = on(line - s * 0.05).max(on(px.hypot(qy) - s * 0.13)).max(on((hand - s * 0.42).abs() - s * 0.07));
            if dark > 0.0 { over(out.px(x, y), premul([18, 24, 26], (dark * 255.0) as u32)); }
            if gold > 0.0 { over(out.px(x, y), premul([255, 216, 74], (gold * 255.0) as u32)); }
        }
    }
}

fn blit(b: &mut Band, s: &Slot, shadow: bool) {
    let q = b.clip(s.at);
    let n = s.sprite.size;
    for y in q.y0..q.y1 {
        let o = (y - s.at.y0) as usize * n + (q.x0 - s.at.x0) as usize;
        for (k, d) in b.row(y, q.x0, q.x1).iter_mut().enumerate() {
            let px = if shadow { (s.sprite.shadow[o + k] as u32 * 105 / 255) << 24 } else { s.sprite.argb[o + k] };
            if px != 0 { over(d, px); }
        }
    }
}
