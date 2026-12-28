//! Настройки: простой текстовый файл в %APPDATA%\DriftCar.
use std::path::PathBuf;
use driftcar::{glow, sim::Tune, skins::{find as skin_id, skin}};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use windows::core::w;
use windows::Win32::System::Registry::*;

pub struct Slider { pub key: &'static str, pub name: &'static str, pub min: u32, pub max: u32, pub def: u32, pub unit: &'static str }
const fn sl(key: &'static str, name: &'static str, min: u32, max: u32) -> Slider { Slider { key, name, min, max, def: 100, unit: "%" } }

/// Ползунки в процентах; 100 = как задумано. Порядок = порядок в окне.
pub const SLIDERS: [Slider; 14] = [
    sl("size_pct", "Размер машинки", 50, 200),
    sl("aggr", "Реакция на музыку", 40, 200),
    sl("speed", "Скорость", 50, 170),
    sl("drift", "Угол заноса", 0, 150),
    sl("weight", "Тяжесть", 50, 200),
    sl("marks_pct", "Следы шин", 0, 250),
    sl("smoke", "Количество дыма", 0, 250),
    sl("smoke_dens", "Густота дыма", 30, 200),
    sl("smoke_life", "Как долго висит", 40, 200),
    sl("fire", "Размер вспышки", 0, 200),
    sl("fire_rate", "Частота выстрелов", 0, 200),
    Slider { key: "cars", name: "Сколько машин", min: 1, max: 6, def: 3, unit: "" },
    sl("dist", "Дистанция в строю", 80, 200),
    Slider { key: "road", name: "Видимость дороги", min: 30, max: 100, def: 92, unit: "%" },
];
pub const SIZE: usize = 0;
pub const AGGR: usize = 1;
pub const MARKS: usize = 5;
pub const CARS: usize = 11;
pub const DIST: usize = 12;
pub const ROAD: usize = 13;

pub const SILENT: u32 = u32::MAX;
pub struct Settings {
    pub on_top: AtomicBool, pub paused: AtomicBool, pub quit: AtomicBool, pub follow: AtomicBool,
    pub plan: AtomicUsize, pub auto_update: AtomicBool,
    pub skins: Mutex<Vec<usize>>, pub skins_rev: AtomicU32, // номер растёт при каждой смене скинов
    pub repo: Mutex<String>,
    pub source: AtomicUsize, pub route: AtomicUsize,
    pub trouble: AtomicU32, // почему не слышно микрофон: 0 всё хорошо, 1 нет доступа, 2 нет устройства
    pub screen: Mutex<String>, // имя монитора, пусто = все
    pub vals: [AtomicU32; SLIDERS.len()],
    pub test_pop: AtomicBool,
    pub race: AtomicBool, pub road: AtomicUsize, // дрифт-гонка и вид дороги
    pub lamps: AtomicBool,              // фары
    pub drive: AtomicBool,              // человек за рулём (или просится)
    pub neon: Mutex<Vec<(usize, usize)>>, // (скин, цвет)
    pub heard: AtomicU32, // интенсивность в процентах или SILENT
}
pub static SET: Settings = Settings {
    on_top: AtomicBool::new(true), paused: AtomicBool::new(false), quit: AtomicBool::new(false), follow: AtomicBool::new(false),
    plan: AtomicUsize::new(0), auto_update: AtomicBool::new(true),
    skins: Mutex::new(vec![]), skins_rev: AtomicU32::new(1), repo: Mutex::new(String::new()), source: AtomicUsize::new(0), route: AtomicUsize::new(0), trouble: AtomicU32::new(0), screen: Mutex::new(String::new()),
    vals: { let mut v = [const { AtomicU32::new(100) }; SLIDERS.len()]; let mut i = 0; while i < SLIDERS.len() { v[i] = AtomicU32::new(SLIDERS[i].def); i += 1; } v }, test_pop: AtomicBool::new(false), race: AtomicBool::new(false), road: AtomicUsize::new(0), lamps: AtomicBool::new(false), drive: AtomicBool::new(false), neon: Mutex::new(vec![]), heard: AtomicU32::new(SILENT),
};

pub fn val(i: usize) -> f32 { SET.vals[i].load(Relaxed) as f32 / 100.0 }
pub fn put(i: usize, v: u32) { SET.vals[i].store(v.clamp(SLIDERS[i].min, SLIDERS[i].max), Relaxed) }
pub fn tune() -> Tune {
    Tune { speed: val(2), drift: val(3), weight: val(4), smoke: val(6), smoke_dens: val(7), smoke_life: val(8), fire: val(9), fire_rate: val(10) }
}

/// Под что катаются.
pub const SOURCES: [&str; 3] = ["Под музыку на компьютере", "Под звук с микрофона", "Без звука, просто катаются"];
pub const MIC: usize = 1;
pub const NOTHING: usize = 2;
/// Выбрали маршрут: слежение за курсором его бы перебивало.
pub fn set_route(i: usize) {
    SET.route.store(i.min(driftcar::route::MIX), Relaxed);
    if i != driftcar::route::FREE { SET.follow.store(false, Relaxed); }
}

/// Репозиторий, из которого обновляться. Сборка на GitHub сама вшивает свой адрес.
pub fn repo() -> String {
    let r = SET.repo.lock().unwrap().clone();
    if r.is_empty() { option_env!("DRIFTCAR_REPO").unwrap_or("").to_string() } else { r }
}
pub fn skins() -> Vec<usize> { SET.skins.lock().unwrap().clone() }
pub fn set_skins(v: Vec<usize>) { if !v.is_empty() { *SET.skins.lock().unwrap() = v; SET.skins_rev.fetch_add(1, Relaxed); } }

pub fn neon(skin: usize) -> usize { SET.neon.lock().unwrap().iter().find(|n| n.0 == skin).map_or(0, |n| n.1) }
pub fn set_neon(skin: usize, color: usize) {
    let mut v = SET.neon.lock().unwrap();
    v.retain(|n| n.0 != skin);
    if color > 0 && color < glow::NEONS.len() { v.push((skin, color)); }
    SET.skins_rev.fetch_add(1, Relaxed);
}

fn path() -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("APPDATA")?).join("DriftCar").join("settings.txt")) }

/// Папка с дополнениями.
pub fn addons_dir() -> Option<PathBuf> { Some(path()?.with_file_name("skins")) }

pub fn load() {
    let t = path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    for l in t.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if k == "skins" { set_skins(v.split(',').filter_map(skin_id).collect()); continue; }
        if k == "neon" {
            for p in v.split(',') { if let Some((s, c)) = p.split_once(':') { if let (Some(s), Some(c)) = (skin_id(s), glow::find(c)) { set_neon(s, c); } } }
            continue;
        }
        if k == "screen" { *SET.screen.lock().unwrap() = v.chars().take(40).collect(); continue; }
        if k == "repo" { if let Some(r) = super::update::clean_repo(v) { *SET.repo.lock().unwrap() = r; } continue; }
        let Ok(n) = v.parse::<usize>() else { continue };
        match k {
            "on_top" => SET.on_top.store(n != 0, Relaxed),
            "auto_update" => SET.auto_update.store(n != 0, Relaxed),
            "race" => SET.race.store(n != 0, Relaxed),
            "road_style" => SET.road.store(n.min(driftcar::race::ROADS.len() - 1), Relaxed),
            "lamps" => SET.lamps.store(n != 0, Relaxed),
            "follow" => SET.follow.store(n != 0, Relaxed),
            "source" => SET.source.store(n.min(SOURCES.len() - 1), Relaxed),
            "route" => SET.route.store(n.min(driftcar::route::MIX), Relaxed),
            "plan" => SET.plan.store(n.min(driftcar::world::PLANS.len() - 1), Relaxed),
            // настройки прошлых версий переводим в ползунки
            "size" => put(SIZE, [72, 100, 142][n.min(2)]),
            "mood" => put(AGGR, [60, 100, 150][n.min(2)]),
            "marks" => put(MARKS, if n == 0 { 0 } else { 100 }),
            _ => if let Some(i) = SLIDERS.iter().position(|s| s.key == k) { put(i, n.min(9999) as u32) },
        }
    }
    if skins().is_empty() { // впервые, или выбранных машин в каталоге больше нет
        set_skins(["corvette", "skyline_stripes", "supra_orange"].into_iter().filter_map(skin_id).collect());
    }
}

pub fn save() {
    let Some(p) = path() else { return };
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let keys: Vec<_> = skins().iter().map(|i| skin(*i).key).collect();
    let mut t = format!("on_top={}\nfollow={}\nplan={}\nauto_update={}\nskins={}\n", SET.on_top.load(Relaxed) as u8, SET.follow.load(Relaxed) as u8, SET.plan.load(Relaxed), SET.auto_update.load(Relaxed) as u8, keys.join(","));
    let neon: Vec<_> = SET.neon.lock().unwrap().iter().map(|n| format!("{}:{}", skin(n.0).key, glow::key(n.1))).collect();
    if !neon.is_empty() { t += &format!("neon={}\n", neon.join(",")); }
    t += &format!("lamps={}\nrace={}\nroad_style={}\n", SET.lamps.load(Relaxed) as u8, SET.race.load(Relaxed) as u8, SET.road.load(Relaxed));
    t += &format!("source={}\nroute={}\n", SET.source.load(Relaxed), SET.route.load(Relaxed));
    let r = SET.repo.lock().unwrap().clone();
    if !r.is_empty() { t += &format!("repo={r}\n"); }
    let m = SET.screen.lock().unwrap().clone();
    if !m.is_empty() { t += &format!("screen={m}\n"); }
    for (i, s) in SLIDERS.iter().enumerate() { t += &format!("{}={}\n", s.key, SET.vals[i].load(Relaxed)); }
    let _ = std::fs::write(p, t);
}

const RUN: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("DriftCar"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if !on { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("DriftCar")); return; }
        let Ok(exe) = std::env::current_exe() else { return };
        let v: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, w!("DriftCar"), REG_SZ.0, Some(v.as_ptr() as _), (v.len() * 2) as u32);
    }
}

/// Короткий журнал рядом с настройками: только смена последнего события.
pub fn log(msg: &str) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let mut l = LAST.lock().unwrap();
    if *l == msg { return; }
    *l = msg.to_string();
    let Some(p) = path().map(|p| p.with_file_name("log.txt")) else { return };
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let big = std::fs::metadata(&p).map(|m| m.len() > 64 * 1024).unwrap_or(false);
    let f = std::fs::OpenOptions::new().create(true).write(true).append(!big).truncate(big).open(&p);
    if let Ok(mut f) = f { use std::io::Write; let _ = writeln!(f, "{msg}"); }
}
