//! Плитки маршрутов: дорога и машинки из гаража, которые по ней едут.
use super::{draw::*, settings, theme::Theme};
use driftcar::route::{preview, DRIFTER, FREE, MIX, XMAS};
use driftcar::skins::Art;

/// Линии плитки: (маршрут, центр по x).
fn parts(i: usize, w: f32, h: f32) -> Vec<(Vec<[f32; 2]>, f32)> {
    match i {
        FREE => { // свободная езда: дуги разного размера
            let mut v = vec![];
            for (x, y, r, a, b) in [(-0.30, 0.05, 0.42, 0.4, 6.2), (0.12, -0.12, 0.30, 3.3, 8.4), (0.34, 0.14, 0.34, 2.2, 7.6)] {
                v.push(((0..60).map(|k| { let t: f32 = a + (b - a) * k as f32 / 59.0; [x * w + r * h * t.cos(), y * h + r * h * t.sin()] }).collect(), 0.0));
            }
            v
        }
        MIX => [(3usize, -0.33f32), (5, 0.0), (4, 0.33)].iter().map(|(k, x)| (preview(*k, w * 0.27, h * 0.62), x * w)).collect(),
        DRIFTER => vec![(preview(i, w, h), 0.0), (preview(i, w * 0.42, h * 0.42), 0.0)], // кольцо и круг в середине
        XMAS => { // виток за витком к ёлке, в середине она сама
            let e = h * 0.19;
            let fir = [(0.0, -1.15), (0.55, -0.35), (0.28, -0.35), (0.80, 0.35), (0.42, 0.35), (1.0, 1.05), (0.0, 1.05), (-1.0, 1.05), (-0.42, 0.35), (-0.80, 0.35), (-0.28, -0.35), (-0.55, -0.35)];
            vec![(preview(i, w, h), 0.0), (fir.iter().map(|(x, y)| [x * e * 0.8, y * e]).collect(), 0.0)]
        }
        _ => vec![(preview(i, w, h), 0.0)],
    }
}

/// Маленькие машинки: первые три из выбранных скинов.
#[derive(Default)]
pub struct Mini { rev: u32, cars: Vec<Art> }
impl Mini {
    fn fresh(&mut self) {
        let rev = settings::SET.skins_rev.load(std::sync::atomic::Ordering::Relaxed);
        if self.rev == rev { return; }
        self.rev = rev;
        self.cars = settings::skins().into_iter().take(3).map(Art::new).collect();
    }
    /// go: показывать ли машинки (0..1), t: время езды.
    pub fn draw(&mut self, cv: &mut Canvas, th: &Theme, i: usize, q: &R, picked: f32, go: f32, t: f32) {
        let (cx, cy) = (q.cx(), q.y + (q.h - 26.0) / 2.0 + 4.0);
        let road = th.dim.a(0.55).mix(th.ink, picked);
        let lines = parts(i, q.w * 0.70, q.h * 0.52);
        let old = cv.enter(&q.grow(-1.0));
        for (p, dx) in &lines {
            let pts: Vec<[f32; 2]> = p.iter().map(|q| [cx + dx + q[0], cy + q[1]]).collect();
            cv.line(&pts, 1.8, road, i != FREE);
        }
        if go > 0.01 {
            self.fresh();
            let many = i == FREE || i == MIX;
            for n in 0..if self.cars.is_empty() { 0 } else { 3 } {
                let (p, dx) = &lines[if many { n } else { 0 }];
                let u = if many { t * [0.21, 0.27, 0.24][n] + n as f32 * 0.3 } else { t * 0.13 - n as f32 * 0.105 }.rem_euclid(1.0);
                let m = p.len() as f32;
                let at = |u: f32| { let k = if i == FREE { (u * (m - 1.0)).clamp(0.0, m - 1.0) } else { u.rem_euclid(1.0) * m }; let (a, b) = (k as usize % p.len(), if i == FREE { (k as usize + 1).min(p.len() - 1) } else { (k as usize + 1) % p.len() }); let f = k.fract(); [p[a][0] + (p[b][0] - p[a][0]) * f, p[a][1] + (p[b][1] - p[a][1]) * f] };
                let (c, a, b) = (at(u), at(u - 0.02), at(u + 0.045)); // нос смотрит чуть внутрь поворота
                let far = if i == FREE { ((u.min(1.0 - u)) * 9.0).min(1.0) } else { 1.0 }; // на открытой линии появляются и тают
                let k = self.cars.len();
                let art = &mut self.cars[n % k];
                let size = if i == MIX { 6.5 } else { 8.5 };
                art.draw(size * cv.k, (b[1] - a[1]).atan2(b[0] - a[0]));
                let s = &art.sprite;
                if th.dark { cv.pool(cx + dx + c[0], cy + c[1], size * 2.0, size * 2.0, hex(0xFFFFFF).a(0.34 * go * far)); } // тёмным машинам нужен свет
                cv.shade(cx + dx + c[0], cy + c[1], s.size as i32, &s.shadow, 0.35 * go * far);
                cv.image(cx + dx + c[0], cy + c[1], s.size as i32, &s.argb, go * far);
            }
        }
        cv.leave(old);
    }
}
