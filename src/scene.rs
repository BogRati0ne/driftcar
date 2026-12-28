//! Сборка кадра в прозрачный слой. Перерисовываются только изменившиеся участки.
use crate::audio::Features;
use crate::car3d::{CarRenderer, Sprite, COLORS};
use crate::skins::{camera, is_toon, skin as skin_of, Look};
use crate::cartop::TopCar;
use crate::fx::Fx;
use crate::glow::{Glow, Lit};
use crate::race::Race;
use crate::sim::{Mode, Sim, Skid};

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
            skins: vec![0], skid_life: 13.0, glow: Glow::new(), lamp: 0.0, phase: 0.0, bass: 0.0, lamps: false, neon: vec![],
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
        buf.fill(0); self.skid.fill(0); self.live.fill(false); self.prev.fill(false);
        dirty.clear(); dirty.push(IRect { x0: 0, y0: 0, x1: self.w as i32, y1: self.h as i32 });
    }

    pub fn frame(&mut self, cars: &mut [Sim], f: &Features, dt: f32, buf: &mut [u32], dirty: &mut Vec<IRect>) { self.frame_on(None, cars, f, dt, buf, dirty) }

    /// Кадр с дорогой под машинами, если идёт гонка.
    pub fn frame_on(&mut self, road: Option<&Race>, cars: &mut [Sim], f: &Features, dt: f32, buf: &mut [u32], dirty: &mut Vec<IRect>) {
        dirty.clear();
        self.time += dt;
        let (w, h, gw, gh) = (self.w, self.h, self.gw, self.gh);
        self.cur.fill(false);
        let mark = |m: &mut Vec<bool>, x0: f32, y0: f32, x1: f32, y1: f32| {
            if x1 <= 0.0 || y1 <= 0.0 || x0 >= w as f32 || y0 >= h as f32 { return; }
            for y in y0.max(0.0) as usize / G..=(y1 as usize / G).min(gh - 1) { for x in x0.max(0.0) as usize / G..=(x1 as usize / G).min(gw - 1) { m[y * gw + x] = true; } }
        };
        let mut once = vec![]; // места, которые изменились только в этом кадре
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
        for &k in &skins { if !is_toon(k) && !self.tops.iter().any(|t| t.0 == k) { self.tops.push((k, TopCar::new(&skin_of(k).look))); } }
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
        let lits: Vec<Lit> = cars.iter().zip(&skins).enumerate().map(|(i, (c, &k))| {
            let neon = self.neon.get(i % self.skins.len()).copied().unwrap_or(0);
            Lit {
                size: if self.top_view { skin_of(k).size } else { 1.0 }, neon, lamp: self.lamp, power: 0.80 + 0.32 * self.bass,
                colors: if neon > 0 { Glow::colors(neon, self.phase, f.beats) } else { vec![] },
                mark: if c.human { 1.0 + c.time } else { 0.0 },
            }
        }).collect();

        let mut cur = std::mem::take(&mut self.cur);
        if let Some(r) = road { r.bounds(w as f32, h as f32, |a, b, x, y| mark(&mut cur, a, b, x, y)); }
        for (c, l) in cars.iter().zip(&lits) { self.glow.bounds(c, l, |a, b, x, y| mark(&mut cur, a, b, x, y)); }
        for s in &self.slots[..cars.len()] { mark(&mut cur, s.at.x0 as f32, s.at.y0 as f32, s.at.x1 as f32, s.at.y1 as f32); }
        for c in cars.iter() { Fx::fire_bounds(c, |a, b, x, y| mark(&mut cur, a, b, x, y)); }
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
        let (todo_r, order, rects, flashes) = (&todo, &order, &rects, &flashes);
        let compose = move |mut b: Band| {
            for gy in b.y0 as usize / G..(b.y1 as usize).div_ceil(G) { for gx in 0..gw {
                if !todo_r[gy * gw + gx] { continue; }
                let q = b.clip(IRect { x0: (gx * G) as i32, y0: (gy * G) as i32, x1: (gx * G + G) as i32, y1: (gy * G + G) as i32 });
                for y in q.y0..q.y1 {
                    let o = y as usize * w;
                    for (s, d) in skid[o + q.x0 as usize..o + q.x1 as usize].iter().zip(b.row(y, q.x0, q.x1)) { *d = if *s == 0 { 0 } else { skid_px(*s) }; }
                }
            }}
            if let Some(r) = road { r.draw(&mut b, w); }
            for c in cars { fx.draw_glow(&mut b, c); }
            for &i in order { blit(&mut b, &slots[i], true); }
            for (c, l) in cars.iter().zip(lits) { glow.ground(&mut b, c, l); }
            for &i in order { blit(&mut b, &slots[i], false); }
            for (c, l) in cars.iter().zip(lits) { glow.top(&mut b, c, l); }
            let cover = |n: usize, x: i32, y: i32| { let r = rects[n]; if x < r.x0 || y < r.y0 || x >= r.x1 || y >= r.y1 { 0 } else { slots[n].sprite.argb[((y - r.y0) * (r.x1 - r.x0) + x - r.x0) as usize] >> 24 } };
            fx.draw_smoke(&mut b, smoke, rects, cover, flashes);
            for c in cars { fx.draw_fire(&mut b, c); }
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
