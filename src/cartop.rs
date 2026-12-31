//! Машина с картинки (PNG, нос вправо), вид строго сверху.
use crate::car3d::{Pose, Sprite};
use crate::tree::{bulbs, Bulb};
use crate::skins::{Look, Wheels, CORVETTE, CORVETTE_PAINT};

/// PNG -> (ширина, высота, RGBA)
fn decode(d: &[u8]) -> (usize, usize, Vec<u8>, usize) {
    let mut r = png::Decoder::new(std::io::Cursor::new(d)).read_info().expect("png");
    let mut b = vec![0; r.output_buffer_size().expect("png")];
    let i = r.next_frame(&mut b).expect("png");
    let ch = i.color_type.samples();
    (i.width as usize, i.height as usize, b, ch)
}

struct Mip { w: usize, h: usize, px: Vec<[f32; 4]> }
impl Mip {
    #[inline] fn at(&self, x: f32, y: f32) -> [f32; 4] { // x, y в пикселях уровня
        let (x, y) = (x - 0.5, y - 0.5);
        let (fx, fy) = (x.floor(), y.floor());
        let (ix, iy) = (fx as i32, fy as i32);
        if ix < -1 || iy < -1 || ix >= self.w as i32 || iy >= self.h as i32 { return [0.0; 4]; }
        let (u, v) = (x - fx, y - fy);
        let g = |x: i32, y: i32| if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 { [0.0; 4] } else { self.px[y as usize * self.w + x as usize] };
        let (a, b, c, d) = (g(ix, iy), g(ix + 1, iy), g(ix, iy + 1), g(ix + 1, iy + 1));
        std::array::from_fn(|k| (a[k] * (1.0 - u) + b[k] * u) * (1.0 - v) + (c[k] * (1.0 - u) + d[k] * u) * v)
    }
}

pub struct TopCar { mips: Vec<Mip>, flat: bool, wheels: Option<Wheels>, pub bulbs: Vec<Bulb> } // bulbs: огоньки гирлянды, в полудлинах машины

fn bump(x: f32, a: f32, b: f32) -> f32 { let t = ((x - a) / (b - a)).clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }

impl TopCar {
    pub fn new(look: &Look, wheels: Option<Wheels>, lights: bool) -> Self {
        let (data, paint) = match look { Look::Png(d) => (*d, None), Look::Corvette(c) => (CORVETTE, Some(*c)), Look::Toon(_) => (CORVETTE, None) };
        let (w, h, d, _) = decode(data);
        let mut px: Vec<[f32; 4]> = d.chunks_exact(4).map(|c| { let a = c[3] as f32 / 255.0; [c[0] as f32 * a, c[1] as f32 * a, c[2] as f32 * a, c[3] as f32] }).collect();
        if let Some(q) = paint {
            // карта покраски: (сколько краски, блик, что красить). Стёкла, фонари и значок не трогаются
            let (_, _, m, n) = decode(CORVETTE_PAINT);
            for (o, p) in px.iter_mut().zip(m.chunks_exact(n)) {
                let (base, hi, m) = (p[0] as f32 / 200.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0);
                for k in 0..3 {
                    let v = q[k] * 255.0 * base;
                    o[k] = o[k] * (1.0 - m) + (v + (255.0 - v) * hi).min(255.0) * o[3] / 255.0 * m;
                }
            }
        }
        // свои колёса машина рисует сама, поэтому нарисованные на картинке стираем, а край крыла обводим
        if let Some(o) = wheels.filter(|o| o.cut > 0.0) {
            let k = w as f32 / 2.0;
            for (i, p) in px.iter_mut().enumerate() {
                let (x, y) = (((i % w) as f32 + 0.5) / k - 1.0, (((i / w) as f32 + 0.5 - h as f32 / 2.0) / k).abs());
                if y < o.cut - 0.012 || !(x - o.front[0]).abs().min((x - o.rear[0]).abs()).lt(&(o.size[0] + 0.05)) { continue; }
                *p = if y > o.cut { [0.0; 4] } else { let a = p[3]; [a * 0.05, a * 0.05, a * 0.06, a] };
            }
        }
        // крыша Corvette нарисована выше кузова и при крене сдвигается сильнее
        let flat = !matches!(look, Look::Png(d) if !std::ptr::eq(d.as_ptr(), CORVETTE.as_ptr()));
        let k = w as f32 / 2.0;
        let bulbs = if lights { bulbs(&px, w, h, (w / 66).max(3)).into_iter().map(|b| Bulb { x: b.x / k - 1.0, y: (b.y - h as f32 / 2.0) / k, ..b }).collect() } else { vec![] };
        let mut mips = vec![Mip { w, h, px }];
        while mips.last().unwrap().w > 20 {
            let m = mips.last().unwrap();
            let (w, h) = (m.w.div_ceil(2), m.h.div_ceil(2));
            let mut px = vec![[0.0; 4]; w * h];
            for y in 0..h { for x in 0..w { for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = (x * 2 + dx, y * 2 + dy);
                if sx < m.w && sy < m.h { for k in 0..4 { px[y * w + x][k] += m.px[sy * m.w + sx][k] * 0.25; } }
            }}}
            mips.push(Mip { w, h, px });
        }
        TopCar { mips, flat, wheels, bulbs }
    }

    pub fn sprite_size(scale: f32) -> usize { ((scale * 2.7) as usize + 8) / 2 * 2 }

    pub fn render(&self, pose: &Pose, scale: f32, out: &mut Sprite) {
        let size = Self::sprite_size(scale);
        out.size = size;
        out.argb.clear(); out.argb.resize(size * size, 0);
        out.shadow.clear(); out.shadow.resize(size * size, 0);
        let c0 = size as f32 / 2.0;
        let (sn, cs) = pose.heading.sin_cos();
        let level = |tex_per_px: f32| (tex_per_px.max(1.0).log2().round() as usize).min(self.mips.len() - 1);
        let half = self.mips[0].w as f32 / 2.0; // пикселей спрайта на половину длины
        let main = &self.mips[level(half / scale / 1.6)];
        let blur = &self.mips[level(half / scale * 7.0)];
        let (ss, cc) = pose.steer.sin_cos();
        // крыша стоит выше кузова: при крене и клевке она смещается сильнее, и машина читается объёмной
        let (tx, ty) = (pose.pitch * 0.035, pose.roll * 0.055);
        let grow = 1.0 + (pose.squash - 1.0) * 0.35;
        const O: [(f32, f32); 4] = [(-0.125, -0.375), (0.375, -0.125), (0.125, 0.375), (-0.375, 0.125)];
        for y in 0..size { for x in 0..size {
            let (px, py) = (x as f32 + 0.5 - c0, y as f32 + 0.5 - c0);
            // тень: размытый силуэт со сдвигом вправо-вниз
            let (qx, qy) = (px / scale - 0.07 - 0.02 * pose.roll, py / scale - 0.11);
            let (lx, ly) = (qx * cs + qy * sn, -qx * sn + qy * cs);
            if lx.abs() < 1.25 && ly.abs() < 0.75 {
                let k = blur.w as f32 / 2.0;
                out.shadow[y * size + x] = blur.at(lx * k + blur.w as f32 / 2.0, ly * k + blur.h as f32 / 2.0)[3] as u8;
            }
            let (lx, ly) = ((px * cs + py * sn) / scale / grow, (-px * sn + py * cs) / scale / grow);
            if lx.abs() > 1.12 || ly.abs() > 0.66 { continue; }
            let mut acc = [0.0f32; 4];
            for (ox, oy) in O {
                let (a, b) = (px + ox, py + oy);
                let (lx, ly) = ((a * cs + b * sn) / scale / grow, (-a * sn + b * cs) / scale / grow);
                let h = if !self.flat { 0.4 } else { 0.25 + 0.75 * bump(lx, -0.95, -0.45) * (1.0 - bump(lx, 0.0, 0.42)) * (1.0 - bump(ly.abs(), 0.22, 0.42)) };
                let k = main.w as f32 / 2.0;
                let (u, v) = ((lx - tx * h) * k + main.w as f32 / 2.0, (ly + ty * h) * k);
                let mid = main.h as f32 / 2.0;
                let mut c = if self.flat || pose.flip > 0.98 { main.at(u, mid + v) } else if pose.flip < -0.98 { main.at(u, mid - v) } else {
                    let (p, q, w) = (main.at(u, mid + v), main.at(u, mid - v), pose.flip * 0.5 + 0.5);
                    std::array::from_fn(|k| q[k] + (p[k] - q[k]) * w)
                };
                if c[3] < 254.0 {
                    // под кузовом: вывернутые передние колёса и свет стоп-сигналов
                    let mut under = [0.0f32; 4];
                    if let Some(o) = &self.wheels { for ([wx, wy], turn) in [(o.front, true), (o.rear, false)] {
                        let (dx, dy) = (lx - wx, ly - wy * ly.signum());
                        let (dx, dy) = if turn { (dx * cc + dy * ss, -dx * ss + dy * cc) } else { (dx, dy) };
                        // шина со скруглёнными углами: тёмные боковины, на протекторе две продольные канавки и поперечные шашки
                        let (ex, ey) = (o.size[0] - dx.abs(), o.size[1] - dy.abs());
                        const R: f32 = 0.028;
                        if ex > 0.0 && ey > 0.0 && (R - ex).max(0.0).hypot((R - ey).max(0.0)) < R {
                            let rib = dy.abs() / o.size[1];
                            let g = if ex.min(ey) < 0.013 { 17.0 } else if (rib - 0.36).abs() < 0.09 { 24.0 } else if (dx * 52.0 + rib * 1.6).sin() > 0.45 { 60.0 } else { 38.0 };
                            under = [g, g, g + 3.0, 255.0];
                        }
                    } }
                    if self.flat && pose.brake > 0.02 && lx < -0.9 {
                        let d = ((lx + 1.0) / 0.10).powi(2) + ((ly.abs() - 0.27) / 0.13).powi(2);
                        let a = (1.0 - d).max(0.0) * pose.brake * 235.0;
                        if a > under[3] { under = [a, a * 0.16, a * 0.10, a]; }
                    }
                    let q = 1.0 - c[3] / 255.0;
                    for k in 0..4 { c[k] += under[k] * q; }
                }
                for k in 0..4 { acc[k] += c[k] * 0.25; }
            }
            let a = (acc[3] + 0.5) as u32;
            if a > 0 {
                let q = |v: f32| ((v + 0.5) as u32).min(a);
                out.argb[y * size + x] = a << 24 | q(acc[0]) << 16 | q(acc[1]) << 8 | q(acc[2]);
            }
        }}
    }
}
