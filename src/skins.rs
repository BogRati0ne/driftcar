//! Каталог скинов: встроенные (SKINS) и дополнения, которые программа докачивает сама.
//! Новые скины добавляются дополнениями: папка addons в репозитории, новая версия не нужна.
use crate::car3d::{CarRenderer, Pose, Sprite, COLORS, KY, KZ};
use crate::cartop::TopCar;
use std::sync::RwLock;

pub enum Look {
    Png(&'static [u8]),
    Corvette([f32; 3]), // перекрашенный по карте покраски
    Toon(usize),        // объёмная мультяшная, номер цвета; сейчас таких в каталоге нет
}
pub struct Skin { pub key: &'static str, pub name: &'static str, pub look: Look, pub size: f32, pub wheels: Option<Wheels>, pub lights: bool } // lights: обмотана гирляндой, огоньки светятся

/// Где у машины колёса. Все числа в половинах длины картинки, x вперёд от середины, y от оси машины вбок.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Wheels {
    pub front: [f32; 2], pub rear: [f32; 2], // середина колеса
    pub size: [f32; 2],                      // половина длины и половина ширины
    pub cut: f32, // колёса, нарисованные на самой картинке дальше этой линии от оси, убираются. 0: убирать нечего
}
const fn wheels(front: [f32; 2], rear: [f32; 2], size: [f32; 2], cut: f32) -> Option<Wheels> { Some(Wheels { front, rear, size, cut }) }
const VETTE: Option<Wheels> = wheels([0.50, 0.385], [-0.60, 0.385], [0.175, 0.066], 0.0);
const SKYLINE: Option<Wheels> = wheels([0.49, 0.378], [-0.55, 0.370], [0.175, 0.066], 0.0);

pub const CORVETTE: &[u8] = include_bytes!("../assets/skins/corvette.png");
pub const CORVETTE_PAINT: &[u8] = include_bytes!("../assets/skins/corvette_paint.png");
macro_rules! png { ($k:literal, $n:literal, $s:literal, $w:expr) => { Skin { key: $k, name: $n, look: Look::Png(include_bytes!(concat!("../assets/skins/", $k, ".png"))), size: $s, wheels: $w, lights: false } } }
const fn vette(key: &'static str, name: &'static str, c: [f32; 3]) -> Skin { Skin { key, name, look: Look::Corvette(c), size: 1.0, wheels: VETTE, lights: false } }

const SKINS: [Skin; 13] = [
    Skin { key: "corvette", name: "Corvette\nчёрный", look: Look::Png(CORVETTE), size: 1.0, wheels: VETTE, lights: false },
    vette("corvette_red", "Corvette\nкрасный", [0.90, 0.13, 0.15]),
    vette("corvette_blue", "Corvette\nсиний", [0.12, 0.40, 0.95]),
    vette("corvette_yellow", "Corvette\nжёлтый", [1.0, 0.76, 0.10]),
    vette("corvette_white", "Corvette\nбелый", [0.94, 0.95, 0.97]),
    vette("corvette_orange", "Corvette\nоранжевый", [1.0, 0.44, 0.08]),
    png!("lashes_pink", "Розовая\nс ресницами", 0.94, wheels([0.567, 0.392], [-0.64, 0.392], [0.150, 0.060], 0.455)),
    png!("skyline_blue", "Nissan\nсиний", 1.0, SKYLINE),
    png!("skyline_stripes", "Nissan\nс полосами", 1.0, SKYLINE),
    png!("skyline_gray", "Nissan\nсерый", 1.0, SKYLINE),
    png!("skyline_white", "Nissan\nбелый", 1.0, SKYLINE),
    png!("skyline_black", "Nissan\nчёрный", 1.0, SKYLINE),
    png!("supra_orange", "Supra\nоранжевая", 1.02, wheels([0.49, 0.392], [-0.53, 0.384], [0.175, 0.070], 0.0)),
];

static BUILT: [Skin; SKINS.len()] = SKINS;
static MORE: RwLock<Vec<&'static Skin>> = RwLock::new(Vec::new()); // дополнения, только растёт: номера не меняются

pub fn count() -> usize { BUILT.len() + MORE.read().unwrap().len() }
pub fn skin(i: usize) -> &'static Skin { BUILT.get(i).unwrap_or_else(|| MORE.read().unwrap()[i - BUILT.len()]) }
pub fn find(key: &str) -> Option<usize> { (0..count()).find(|i| skin(*i).key == key) }

/// Строка списка дополнений: ключ|название/вторая строка|размер|sha256|колёса|огни
/// Колёса: перед x, y, зад x, y, половина длины, половина ширины и, если надо, линия среза. Версии до 0.5.12 колёса не читают.
/// Слово «огни» в конце: на машине гирлянда, её лампочки светятся.
pub struct Addon { pub key: String, pub name: String, pub size: f32, pub sum: String, pub wheels: Option<Wheels>, pub lights: bool }
fn parse_wheels(t: &str) -> Option<Wheels> {
    let v = t.split(',').map(|n| n.trim().parse::<f32>().ok().filter(|n| n.abs() <= 1.0)).collect::<Option<Vec<_>>>()?;
    let cut = match v.len() { 6 => 0.0, 7 => v[6], _ => return None };
    (v[4] > 0.0 && v[5] > 0.0).then_some(Wheels { front: [v[0], v[1]], rear: [v[2], v[3]], size: [v[4].min(0.3), v[5].min(0.15)], cut })
}
/// Колёса дополнения, известные самой программе: уже скачанный раньше список их ещё не содержит.
pub fn known_wheels(key: &str) -> Option<Wheels> { parse_addons(include_str!("../addons/index.txt")).into_iter().find(|a| a.key == key)?.wheels }
pub fn parse_addons(t: &str) -> Vec<Addon> {
    let line = |l: &str| {
        let mut p = l.trim().split('|').map(str::trim);
        let a = Addon { key: p.next()?.into(), name: p.next()?.chars().filter(|c| !c.is_control()).take(40).collect::<String>().replacen('/', "\n", 1), size: p.next()?.parse().ok()?, sum: p.next()?.to_lowercase(), wheels: p.next().and_then(parse_wheels), lights: p.next() == Some("огни") };
        // ключ становится именем файла, поэтому только простые буквы
        let ok = !a.key.is_empty() && a.key.len() <= 40 && a.key.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            && !a.name.is_empty() && (0.5..=1.5).contains(&a.size) && a.sum.len() == 64 && a.sum.bytes().all(|c| c.is_ascii_hexdigit());
        ok.then_some(a)
    };
    t.lines().filter(|l| !l.starts_with('#')).filter_map(line).take(300).collect()
}
/// Годится ли картинка: RGBA, 8 бит, разумного размера и без повреждений.
pub fn good_png(d: &[u8]) -> bool {
    let go = || {
        let mut r = png::Decoder::new(std::io::Cursor::new(d)).read_info().ok()?;
        let i = r.info();
        if i.color_type != png::ColorType::Rgba || i.bit_depth != png::BitDepth::Eight || !(64..=1200).contains(&i.width) || !(24..=1200).contains(&i.height) || i.height > i.width { return None; }
        let mut b = vec![0; r.output_buffer_size()?];
        r.next_frame(&mut b).ok()
    };
    go().is_some()
}
/// Добавить дополнение в каталог. Уже знакомый ключ не трогаем: новая картинка появится со следующего запуска.
pub fn add(a: &Addon, png: Vec<u8>) -> bool {
    if find(&a.key).is_some() || !good_png(&png) { return false; }
    let leak = |s: &str| -> &'static str { Box::leak(s.to_string().into_boxed_str()) };
    let s = Skin { key: leak(&a.key), name: leak(&a.name), look: Look::Png(Box::leak(png.into_boxed_slice())), size: a.size, wheels: a.wheels.or_else(|| known_wheels(&a.key)), lights: a.lights };
    MORE.write().unwrap().push(Box::leak(Box::new(s)));
    true
}

pub fn is_toon(i: usize) -> bool { matches!(skin(i).look, Look::Toon(_)) }
/// Наклон камеры: если в гараже одни мультяшные, смотрим чуть сбоку, иначе все строго сверху.
pub fn top_view(list: &[usize]) -> bool { !list.iter().all(|i| is_toon(*i)) }
pub fn camera(top: bool) -> (f32, f32) { if top { (1.0, 0.0) } else { (KY, KZ) } }

/// Картинка одного скина для окна выбора и значка.
pub struct Art { skin: usize, top: Option<TopCar>, car: Option<CarRenderer>, pub sprite: Sprite }
impl Art {
    pub fn new(skin: usize) -> Self {
        let t = is_toon(skin);
        Art { skin, top: (!t).then(|| TopCar::new(&self::skin(skin).look, self::skin(skin).wheels, self::skin(skin).lights)), car: t.then(CarRenderer::new), sprite: Sprite { size: 0, argb: vec![], shadow: vec![] } }
    }
    pub fn draw(&mut self, scale: f32, heading: f32) {
        let mut pose = Pose { heading, flip: if heading.cos() < 0.0 { -1.0 } else { 1.0 }, ..Default::default() };
        if let Look::Toon(c) = skin(self.skin).look { pose.color = COLORS[c].1; }
        let s = scale * skin(self.skin).size;
        if let Some(t) = &self.top { t.render(&pose, s, &mut self.sprite); }
        if let Some(c) = &mut self.car { c.cam = (KY, KZ); c.render(&pose, s, &mut self.sprite); }
    }
}

/// Значок программы нужного размера (премультиплицированный ARGB). Тот же, что у файла и в Discord.
pub fn logo(px: usize) -> Vec<u32> {
    let mut r = png::Decoder::new(std::io::Cursor::new(&include_bytes!("../assets/icon.png")[..])).read_info().expect("png");
    let mut b = vec![0; r.output_buffer_size().expect("png")];
    r.next_frame(&mut b).expect("png");
    let n = r.info().width as usize;
    let k = n as f32 / px as f32;
    // среднее по площади: каждая точка собирает все точки исходника, которые она накрывает
    let span = |i: usize| { let (a, z) = (i as f32 * k, (i + 1) as f32 * k);
        (a as usize..(z.ceil() as usize).min(n)).map(move |j| (j, (z.min(j as f32 + 1.0) - a.max(j as f32)).max(0.0))) };
    (0..px * px).map(|i| {
        let (mut c, mut w) = ([0f32; 4], 0.0);
        for (y, wy) in span(i / px) { for (x, wx) in span(i % px) {
            let q = &b[(y * n + x) * 4..][..4]; let v = wx * wy; w += v;
            c[3] += q[3] as f32 * v;
            for e in 0..3 { c[e] += q[e] as f32 * q[3] as f32 / 255.0 * v; }
        } }
        let u = |e: usize| (c[e] / w + 0.5) as u32;
        u(3) << 24 | u(0) << 16 | u(1) << 8 | u(2)
    }).collect()
}
