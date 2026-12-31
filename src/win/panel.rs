//! Окно настроек. Всё рисуем сами на свой холст: страница слева выбирается, справа карточки со строками.
//! Настройки применяются сразу. Перерисовываем только то, что изменилось или движется.
use super::settings::{self, CARS, ROAD, DIST, SET, SILENT, SLIDERS};
use super::text::{self, F};
use super::theme::{self, Theme};
use super::{clock, draw::*, gallery, icons, neon, pad, routes, update};
use driftcar::{course::{Class, LEVELS}, route::ROUTES, skins, world::PLANS};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_SETSEL, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Страницы, которые открывают из меню трея.
pub const RIDE: usize = 0;
pub const SKINS: usize = 1;
pub const UPDATES: usize = 7;
const NAMES: [&str; 8] = ["Поездка", "Скины", "Компания", "Настройки", "Эффекты", "Управление", "Разное", "Обновления"];
const HINT: &str = "Отметь одну или несколько, машины разберут их по номерам. Цвет неона для выбранной внизу.";
/// Пояснения к строю, по порядку PLANS.
const PLAN_NOTES: [&str; 5] = ["Сами выбирают, как ехать дальше", "Катаются кто где", "Друг за другом по одной линии", "Рядом, одинаковыми дугами", "По одному большому кругу"];
/// Пояснения к ползункам, по порядку SLIDERS.
const NOTES: [&str; 14] = ["", "Насколько музыка их заводит", "", "Насколько боком ставит машину", "Чем больше, тем плавнее и ленивее", "Сколько резины остаётся за машиной",
    "", "", "", "", "Как часто стреляет выхлоп", "", "Сколько места между машинами", "Насколько сильно она закрывает рабочий стол"];

const SIDE: f32 = 204.0; // ширина боковой панели
const SIDE_TOP: f32 = 96.0; // над разделами: название и машинка вокруг него
const HEAD: f32 = 60.0; // место под заголовок страницы
const PAD: f32 = 24.0;
const FOOT: f32 = 78.0; // полоса неона под скинами
const SIZE_W: f32 = 924.0;
const SIZE_H: f32 = 624.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Id { Side(usize), Look(usize), Source(usize), Status, Follow, Route(usize), Cars(usize), Plan(usize), Screen, OnTop, Slider(usize), Reset, Pop, Lamps, Drive, Track, Level(usize), Discord, Time(usize), Auto, Repo, Check, Upd, Skin(usize), Neon(usize), Bar }

struct Item { id: Id, q: R, g: usize, fix: bool }
enum Deco { Card(R), Sep(f32, f32, f32), Text(F, String, R, f32, bool), Key(R, String), Seg(R, usize, Id) }
struct Anim { a: f32, b: f32, t0: f32, dur: f32 }
impl Anim { fn at(&self, t: f32) -> f32 { let u = if self.dur <= 0.0 { 1.0 } else { ((t - self.t0) / self.dur).clamp(0.0, 1.0) }; self.a + (self.b - self.a) * (1.0 - (1.0 - u).powi(3)) } }
/// Раскрытый список экранов.
struct Menu { q: R, opts: Vec<(String, String)>, on: usize, hot: usize, t0: f32 }
const OPT: f32 = 34.0;

/// Что сделать после разбора события, когда состояние окна уже отпущено.
enum Do { Close, Edit, Leave }

struct P {
    win: HWND, edit: HWND, cv: Canvas, w: f32, h: f32, th: &'static Theme,
    page: usize, items: Vec<Item>, deco: Vec<Deco>, view: R, full: f32, scroll: f32, glide: f32, to: f32,
    hover: Option<Id>, press: Option<Id>, focus: Option<Id>, keys: bool, mouse: (f32, f32), grab: f32, tracking: bool, still: bool,
    anims: HashMap<(Id, u8), Anim>, start: Instant, t: f32, last: f32, page_t0: f32,
    moved: Option<R>, dirty: Vec<R>, hot: Vec<R>, live: Vec<R>, cur: R, tick: u32, active: bool,
    times: [String; 2], status: String, upd: String, fresh: String, repo: String, repo_bad: bool, editing: bool, seen: Vec<u32>, screens: Vec<(String, String)>,
    menu: Option<Menu>, undo: Option<Vec<u32>>, gal: gallery::Gallery, mini: routes::Mini, lap: gallery::Lap, turn: f32, level: f32,
}
thread_local! {
    static UI: RefCell<Option<P>> = const { RefCell::new(None) };
    static WIN: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static FIELD: Cell<(u32, u32, HBRUSH, HFONT)> = const { Cell::new((0, 0, HBRUSH(std::ptr::null_mut()), HFONT(std::ptr::null_mut()))) }; // поле ввода: фон, буквы
    static GAL: RefCell<gallery::Gallery> = RefCell::new(Default::default()); // между открытиями окна
    static OLD: Cell<isize> = const { Cell::new(0) };
}
/// Доступ к окну. Пусто, если окна нет или оно уже занято этим же потоком.
fn with<T>(f: impl FnOnce(&mut P) -> T) -> Option<T> { UI.with(|u| u.try_borrow_mut().ok().and_then(|mut u| u.as_mut().map(f))) }

pub fn window() -> HWND { WIN.get() }
static SHOWN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0); // открытое окно, для других потоков
/// Открыто ли окно. Можно спрашивать из любого потока.
pub fn is_open() -> bool { SHOWN.load(Relaxed) != 0 }
/// Окно, если оно открыто и не свёрнуто. Можно звать из любого потока.
pub unsafe fn visible() -> Option<HWND> {
    let h = HWND(SHOWN.load(Relaxed) as _);
    (!h.is_invalid() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool()).then_some(h)
}
/// Где оно на экране.
pub unsafe fn area() -> Option<[i32; 4]> {
    let h = visible()?;
    let mut q = RECT::default();
    // видимая рамка: у обычной по краям ещё несколько прозрачных точек
    if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, std::mem::size_of::<RECT>() as u32).is_err() || q.right <= q.left { GetWindowRect(h, &mut q).ok()?; }
    Some([q.left, q.top, q.right, q.bottom])
}

/// Открыть окно на странице `page`.
pub unsafe fn open(page: usize) {
    let old = window();
    if !old.is_invalid() {
        leave_edit();
        with(|p| { p.go(page); p.flush(); });
        if IsIconic(old).as_bool() { let _ = ShowWindow(old, SW_RESTORE); }
        let _ = SetForegroundWindow(old);
        return;
    }
    let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
    let cls = w!("DriftCarPanel");
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: cls,
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), hIcon: LoadIconW(hi, PCWSTR(1 as _)).unwrap_or_default(), ..Default::default()
    });
    // на том экране, где сейчас мышь
    let mut at = POINT::default();
    let _ = GetCursorPos(&mut at);
    let mon = MonitorFromPoint(at, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut mi);
    let (mut dpi, mut dy) = (96, 96);
    let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
    let k = dpi as f32 / 96.0;
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_THICKFRAME | WS_CLIPCHILDREN;
    let mut q = RECT { left: 0, top: 0, right: (SIZE_W * k) as i32, bottom: (SIZE_H * k) as i32 };
    let _ = AdjustWindowRectExForDpi(&mut q, style, false, WINDOW_EX_STYLE(0), dpi);
    let wa = mi.rcWork;
    let (ww, wh) = ((q.right - q.left).min(wa.right - wa.left), (q.bottom - q.top).min(wa.bottom - wa.top));
    let Ok(win) = CreateWindowExW(WINDOW_EX_STYLE(0), cls, w!("Настройки машинки"), style,
        wa.left + (wa.right - wa.left - ww) / 2, wa.top + (wa.bottom - wa.top - wh) / 2, ww, wh, None, None, hi, None) else { return };
    let edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), None, WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, win, None, hi, None).unwrap_or_default();
    SendMessageW(edit, 0xC5, WPARAM(250), LPARAM(0)); // длина не больше
    OLD.set(SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize));
    WIN.set(win); SHOWN.store(win.0 as isize, Relaxed);
    let k = GetDpiForWindow(win).max(48) as f32 / 96.0;
    let mut p = P {
        win, edit, cv: Canvas::new(1, 1, k), w: 1.0, h: 1.0, th: theme::now(),
        page, items: vec![], deco: vec![], view: R::default(), full: 0.0, scroll: 0.0, glide: 0.0, to: 0.0,
        hover: None, press: None, focus: None, keys: false, mouse: (-1.0, -1.0), grab: 0.0, tracking: false, still: !moves(),
        anims: HashMap::new(), start: Instant::now(), t: 0.0, last: 0.0, page_t0: -9.0,
        moved: None, dirty: vec![], hot: vec![], live: vec![], cur: R::default(), tick: 0, active: true,
        times: [clock::session(), clock::total()], status: String::new(), upd: String::new(), fresh: String::new(), repo: settings::repo(), repo_bad: false, editing: false, seen: vec![], screens: super::monitor_names(),
        menu: None, undo: None, gal: GAL.take(), mini: Default::default(), lap: Default::default(), turn: 0.0, level: 0.0,
    };
    if page == SKINS { update::look_for_skins(); }
    p.words();
    p.seen = snapshot();
    let th = p.th;
    UI.with(|u| *u.borrow_mut() = Some(p));
    dress(win, th, k);
    with(|p| { p.resize(); p.flush(); });
    SetTimer(win, 1, 250, None);
    let _ = ShowWindow(win, SW_SHOW);
    let _ = SetForegroundWindow(win);
}

/// Настройки поменяли в другом месте: меню трея, руль.
pub unsafe fn sync() { with(|p| { p.screens = super::monitor_names(); p.words(); p.seen = snapshot(); p.layout(); p.all(); p.flush(); }); }

/// Разрешены ли в Windows анимации.
unsafe fn moves() -> bool {
    let mut b = BOOL(1);
    let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut b as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    b.as_bool()
}
/// Заголовок окна в цвет темы, кисть и шрифт поля ввода.
unsafe fn dress(win: HWND, th: &Theme, k: f32) {
    let dark = BOOL(th.dark as i32);
    let set = |a: i32, v: *const std::ffi::c_void| DwmSetWindowAttribute(win, DWMWINDOWATTRIBUTE(a), v, 4).is_ok();
    if !set(20, &dark as *const _ as _) { set(19, &dark as *const _ as _); }
    let (round, side, ink) = (2u32, th.side.bgr(), th.text.bgr());
    set(33, &round as *const _ as _); set(35, &side as *const _ as _); set(36, &ink as *const _ as _); // Windows 11
    let old = FIELD.get();
    let font = CreateFontW(-(14.0 * k).round() as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET.0 as u32, 0, 0, CLEARTYPE_QUALITY.0 as u32, 0, w!("Segoe UI"));
    FIELD.set((th.well.bgr(), th.text.bgr(), CreateSolidBrush(COLORREF(th.well.bgr())), font));
    if let Ok(e) = GetWindow(win, GW_CHILD) { SendMessageW(e, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1)); let _ = InvalidateRect(e, None, true); }
    if !old.2.is_invalid() { let _ = DeleteObject(old.2); let _ = DeleteObject(old.3); }
}

/// Слепок настроек: по нему видно, что их поменяли не здесь.
fn snapshot() -> Vec<u32> {
    let b = |v: &std::sync::atomic::AtomicBool| v.load(Relaxed) as u32;
    let mut v = vec![b(&SET.on_top), b(&SET.follow), b(&SET.auto_update), b(&SET.lamps), b(&SET.discord), b(&SET.drive), b(&SET.track), SET.level.load(Relaxed) as u32, pad::kind(), SET.plan.load(Relaxed) as u32, SET.source.load(Relaxed) as u32, SET.route.load(Relaxed) as u32, SET.skins_rev.load(Relaxed), skins::count() as u32];
    v.extend(SET.vals.iter().map(|a| a.load(Relaxed)));
    for l in 0..LEVELS.len() { v.extend([best(l, 0) as u32, best(l, 1) as u32]); }
    v
}
/// Рекорд. class: 0 клавиатура и геймпад, 1 мышка.
fn best(level: usize, class: usize) -> i64 { super::score::best(level, if class == 0 { Class::Wheel } else { Class::Mouse }) }
fn shown(i: usize) -> String { let v = SET.vals[i].load(Relaxed); if v == 0 { "нет".into() } else { format!("{v}{}", SLIDERS[i].unit) } }

/// Сборка страницы сверху вниз.
struct Build { x: f32, y: f32, w: f32, g: usize, deco: Vec<Deco>, items: Vec<Item>, card: Option<usize> }
/// Строки «действие: клавиши».
fn keyboard(b: &mut Build, rows: &[(&str, &[&str])]) {
    for (name, keys) in rows {
        let q = b.row(46.0);
        b.label(q, name, "", 320.0);
        let mut x = q.right() - 16.0;
        for k in keys.iter().rev() {
            let tw = text::width(F::Head, k) + 2.0;
            if *k == "или" { let tw = text::width(F::Small, k); x -= tw + 8.0; b.text(F::Small, k, r(x, q.y, tw + 1.0, q.h), 0.0, true); x -= 8.0; continue; }
            let kw = (tw + 18.0).max(28.0);
            x -= kw;
            b.deco.push(Deco::Key(r(x, q.cy() - 14.0, kw, 27.0), k.to_string()));
            x -= 6.0;
        }
    }
}

impl Build {
    fn text(&mut self, f: F, s: &str, q: R, at: f32, dim: bool) { self.deco.push(Deco::Text(f, s.into(), q, at, dim)); }
    fn item(&mut self, id: Id, q: R) { self.items.push(Item { id, q, g: self.g, fix: false }); }
    fn next(&mut self) { self.g += 1; }
    fn head(&mut self, s: &str) { self.y += 20.0; let q = r(self.x + 4.0, self.y, self.w, 20.0); self.text(F::Head, s, q, 0.0, false); self.y += 28.0; }
    fn open(&mut self) { self.card = Some(self.deco.len()); self.deco.push(Deco::Card(r(self.x, self.y, self.w, 0.0))); }
    fn close(&mut self) { if let Some(i) = self.card.take() { if let Deco::Card(q) = &mut self.deco[i] { q.h = self.y - q.y; } } }
    /// Место под строку карточки, с чертой между соседними.
    fn row(&mut self, h: f32) -> R {
        if let Some(i) = self.card { if let Deco::Card(q) = &self.deco[i] { if self.y > q.y { let (x, y, w) = (self.x + 16.0, self.y, self.w - 16.0); self.deco.push(Deco::Sep(x, y, w)); } } }
        let q = r(self.x, self.y, self.w, h);
        self.y += h;
        q
    }
    /// Высота строки: с длинным пояснением выше.
    fn tall(&self, note: &str, room: f32, h: f32) -> f32 {
        if note.is_empty() { return 44.0; }
        h + 16.0 * (text::wrap(F::Small, note, self.w - 32.0 - room, 3).len() - 1) as f32
    }
    /// Название слева и пояснение под ним. room: сколько места занято справа.
    fn label(&mut self, q: R, name: &str, note: &str, room: f32) {
        let w = q.w - 32.0 - room;
        if note.is_empty() { self.text(F::Body, name, r(q.x + 16.0, q.y, w, q.h), 0.0, false); return; }
        let lines = text::wrap(F::Small, note, w, 3);
        let top = q.y + (q.h - 20.0 - 16.0 * lines.len() as f32) / 2.0;
        self.text(F::Body, name, r(q.x + 16.0, top, w, 20.0), 0.0, false);
        for (i, l) in lines.iter().enumerate() { self.text(F::Small, l, r(q.x + 16.0, top + 20.0 + 16.0 * i as f32, w, 16.0), 0.0, true); }
    }
    fn toggle(&mut self, id: Id, name: &str, note: &str) {
        let h = self.tall(note, 60.0, 54.0);
        let q = self.row(h);
        self.label(q, name, note, 60.0);
        self.next();
        self.item(id, q);
    }
    fn slider(&mut self, i: usize) {
        let h = self.tall(NOTES[i], 340.0, 52.0);
        let q = self.row(h);
        self.label(q, SLIDERS[i].name, NOTES[i], 340.0);
        self.next();
        self.item(Id::Slider(i), r(q.right() - 336.0, q.y + (q.h - 36.0) / 2.0, 268.0, 36.0));
    }
    /// Переключатель из нескольких частей у правого края строки.
    fn seg(&mut self, q: R, w: f32, names: &[String], id: fn(usize) -> Id) {
        let s = r(q.right() - 12.0 - w, q.cy() - 15.0, w, 30.0);
        self.deco.push(Deco::Seg(s, names.len(), id(0)));
        self.next();
        let one = w / names.len() as f32;
        for i in 0..names.len() { self.item(id(i), r(s.x + one * i as f32, s.y, one, s.h)); }
    }
    fn button(&mut self, id: Id, q: R, w: f32) { self.next(); self.item(id, r(q.right() - 12.0 - w, q.cy() - 15.0, w, 30.0)); }
}

impl P {
    fn dirty(&mut self, q: R) { if q.w > 0.0 && q.h > 0.0 { self.dirty.push(q); } }
    fn all(&mut self) { let q = r(0.0, 0.0, self.w, self.h); self.dirty(q); }
    /// Перерисовать деталь (с запасом на обводку).
    fn mark(&mut self, id: Option<Id>) { if let Some(q) = id.and_then(|i| self.place(i)) { self.dirty(q.grow(7.0)); } }
    fn place(&self, id: Id) -> Option<R> { self.items.iter().find(|i| i.id == id).map(|i| if i.fix { i.q } else { i.q.shift(0.0, -self.scroll) }) }

    /// Плавное значение. Меняется цель: едет к ней за `ms`.
    fn an(&mut self, id: Id, ch: u8, to: f32, ms: f32) -> f32 {
        let (t, dur) = (self.t, if self.still { 0.0 } else { ms / 1000.0 });
        let a = self.anims.entry((id, ch)).or_insert(Anim { a: to, b: to, t0: t, dur: 0.0 });
        if a.b != to { *a = Anim { a: a.at(t), b: to, t0: t, dur }; }
        let v = a.at(t);
        if t < a.t0 + a.dur { self.hot.push(self.cur.grow(7.0)); }
        v
    }

    /// Свежие строки состояния.
    fn words(&mut self) {
        let follow = SET.follow.load(Relaxed);
        let tail = if follow { " Включено «Ехать за курсором», маршрут отдыхает." } else { "" };
        self.status = match (SET.source.load(Relaxed), SET.heard.load(Relaxed), SET.trouble.load(Relaxed)) {
            (settings::NOTHING, ..) => format!("Едут всегда, звук не нужен.{tail}"),
            (settings::MIC, _, 1) => "Windows не даёт доступ к микрофону. Разреши его: Параметры, Конфиденциальность, Микрофон.".into(),
            (settings::MIC, _, 2) => "Микрофон не найден.".into(),
            (settings::MIC, SILENT, _) => format!("Микрофон: тихо. Включи музыку, пой или хлопай.{tail}"),
            (settings::MIC, v, _) => format!("Микрофон: слышу, накал {v}%.{tail}"),
            (_, SILENT, _) => "Музыка: не слышу. Чтобы ехали и в тишине, выбери «Без звука».".into(),
            (_, v, _) => format!("Музыка: слышу, накал {v}%.{tail}"),
        };
        self.upd = update::status();
        if self.upd.is_empty() { self.upd = if SET.auto_update.load(Relaxed) { "Проверка идёт сама: после запуска и потом каждые 6 часов.".into() } else { "Автоматическая проверка выключена.".into() }; }
        let new = update::fresh_skins();
        self.fresh = if new.is_empty() { HINT.to_string() } else { format!("Новые машины: {new}") };
    }

    /// Четыре раза в секунду: что изменилось само.
    fn check(&mut self) {
        let (s, u, f) = (self.status.clone(), self.upd.clone(), self.fresh.clone());
        let times = [clock::session(), clock::total()];
        for i in 0..2 { if times[i] != self.times[i] { self.times[i] = times[i].clone(); self.mark(Some(Id::Time(i))); } }
        self.words();
        if s != self.status { self.mark(Some(Id::Status)); }
        if u != self.upd && self.page == UPDATES { self.layout(); self.all(); }
        let now = snapshot();
        if now != self.seen || f != self.fresh { self.seen = now; self.layout(); self.all(); }
        self.retheme();
    }
    fn retheme(&mut self) -> bool {
        let th = theme::now();
        if th.dark == self.th.dark { return false; }
        self.th = th;
        self.all();
        unsafe { let _ = PostMessageW(self.win, WM_APP, WPARAM(0), LPARAM(0)); } // заголовок и поле ввода перекрасим вне рисования
        true
    }

    unsafe fn resize(&mut self) {
        let mut c = RECT::default();
        let _ = GetClientRect(self.win, &mut c);
        if c.right <= 0 || c.bottom <= 0 { return; }
        let k = GetDpiForWindow(self.win).max(48) as f32 / 96.0;
        if k != self.cv.k { text::forget(); }
        self.cv = Canvas::new(c.right, c.bottom, k);
        (self.w, self.h) = (c.right as f32 / k, c.bottom as f32 / k);
        self.menu = None;
        self.dirty.clear();
        self.layout();
        self.all();
    }

    fn go(&mut self, page: usize) {
        let page = page.min(NAMES.len() - 1);
        if page == SKINS { update::look_for_skins(); }
        if page == self.page { return; }
        self.page = page;
        self.menu = None; self.undo = None;
        (self.scroll, self.glide, self.to) = (0.0, 0.0, 0.0);
        self.page_t0 = if self.still { -9.0 } else { self.t };
        self.anims.retain(|k, _| matches!(k.0, Id::Side(_)));
        self.hover = None;
        if !matches!(self.focus, Some(Id::Side(_))) { self.focus = None; }
        self.words();
        self.layout();
        self.all();
    }

    /// Расставить всё на странице.
    fn layout(&mut self) {
        let foot = if self.page == SKINS { FOOT } else { 0.0 };
        self.view = r(SIDE, HEAD, self.w - SIDE, self.h - HEAD - foot);
        let w = (self.w - SIDE - PAD * 2.0).min(880.0);
        let x = SIDE + (self.w - SIDE - w) / 2.0;
        let mut b = Build { x, y: HEAD + 4.0, w, g: 1, deco: vec![], items: vec![], card: None };
        for i in 0..NAMES.len() { b.items.push(Item { id: Id::Side(i), q: r(10.0, SIDE_TOP + 36.0 * i as f32, SIDE - 20.0, 34.0), g: 0, fix: true }); }
        let look = self.look();
        for i in 0..3 { b.items.push(Item { id: Id::Look(i), q: r(look.x + look.w / 3.0 * i as f32, look.y, look.w / 3.0, look.h), g: 98, fix: true }); }
        match self.page {
            RIDE => {
                b.open();
                let q = b.row(48.0);
                b.label(q, "Под что катаются", "", 330.0);
                b.seg(q, 324.0, &["Музыка".into(), "Микрофон".into(), "Без звука".into()], Id::Source);
                let q = b.row(48.0);
                b.items.push(Item { id: Id::Status, q, g: 99, fix: false });
                b.close();
                b.head("Маршрут");
                b.next();
                let (gap, n) = (10.0, 3);
                let rows = ROUTES.len().div_ceil(n) as f32;
                let tw = (w - gap * (n - 1) as f32) / n as f32;
                let th = ((self.h - b.y - 20.0 - gap * (rows - 1.0)) / rows).clamp(92.0, 124.0);
                for i in 0..ROUTES.len() { b.item(Id::Route(i), r(x + (tw + gap) * (i % n) as f32, b.y + (th + gap) * (i / n) as f32, tw, th)); }
                b.y += th * rows + gap * (rows - 1.0);
            }
            SKINS => {
                for l in text::wrap(F::Small, &self.fresh, w - 8.0, 2) { let q = r(x + 4.0, b.y, w, 18.0); b.text(F::Small, &l, q, 0.0, true); b.y += 18.0; }
                b.y += 10.0;
                b.next();
                let gap = 10.0;
                let n = ((w + gap) / 112.0).floor().max(3.0) as usize;
                let tw = (w - gap * (n - 1) as f32) / n as f32;
                let th = tw * 0.70 + 40.0;
                self.gal.size(((tw * 0.70 - 6.0) / 2.0 * self.cv.k).round());
                for i in 0..skins::count() { b.item(Id::Skin(i), r(x + (tw + gap) * (i % n) as f32, b.y + (th + gap) * (i / n) as f32, tw, th)); }
                b.y += (th + gap) * skins::count().div_ceil(n) as f32 - gap;
                b.next();
                let one = ((w - 190.0) / neon::COUNT as f32).min(38.0);
                let y = self.h - FOOT + (FOOT - 40.0) / 2.0;
                for i in 0..neon::COUNT { b.items.push(Item { id: Id::Neon(i), q: r(x + w - one * (neon::COUNT - i) as f32, y, one, 40.0), g: b.g, fix: true }); }
            }
            2 => {
                b.open();
                let q = b.row(48.0);
                b.label(q, SLIDERS[CARS].name, "", 270.0);
                b.seg(q, 264.0, &(1..=6).map(|i| i.to_string()).collect::<Vec<_>>(), Id::Cars);
                b.slider(DIST);
                b.close();
                b.head("Как катаются вместе");
                b.open();
                b.next();
                for (i, p) in PLANS.iter().enumerate() {
                    let q = b.row(38.0);
                    b.text(F::Body, p.0, r(q.x + 42.0, q.y, 260.0, q.h), 0.0, false);
                    b.text(F::Small, PLAN_NOTES[i], r(q.x + 300.0, q.y, q.w - 316.0, q.h), 1.0, true);
                    b.item(Id::Plan(i), q);
                }
                b.close();
            }
            3 => {
                b.open();
                for i in [2, 3, 4, 1] { b.slider(i); }
                b.close();
                b.head("Вид");
                b.open();
                for i in [0, 5] { b.slider(i); }
                b.close();
                b.head("Экраны");
                b.open();
                let on = SET.screen.lock().unwrap().clone();
                let lost = !on.is_empty() && !self.screens.iter().any(|s| s.0 == on);
                let q = b.row(if lost { 54.0 } else { 48.0 });
                b.label(q, "Где катаются", if lost { "Выбранный экран отключён, пока ездят по всем" } else { "" }, 290.0);
                b.button(Id::Screen, q, 280.0);
                b.toggle(Id::OnTop, "Поверх всех окон", "Выключи, и машины будут кататься под окнами, по рабочему столу");
                b.close();
                b.y += 20.0;
                b.open();
                let (n, t) = if self.undo.is_some() { ("Всё сброшено", "Передумал? Верну, как было до сброса") } else { ("Исходные значения", "Все ползунки, число машин и дистанция. Скины и маршрут останутся") };
                let h = b.tall(t, 180.0, 54.0);
                let q = b.row(h);
                b.label(q, n, t, 180.0);
                b.button(Id::Reset, q, 156.0);
                b.close();
            }
            4 => {
                b.y -= 20.0;
                b.head("Дым");
                b.open(); for i in 6..9 { b.slider(i); } b.close();
                b.head("Выхлоп");
                b.open();
                for i in 9..11 { b.slider(i); }
                let q = b.row(48.0);
                b.label(q, "Посмотреть, как стреляет", "", 190.0);
                b.button(Id::Pop, q, 172.0);
                b.close();
                b.head("Свет");
                b.open();
                b.toggle(Id::Lamps, "Фары", "Ночной режим: перед каждой машиной лучи. Цвет неона выбирается в разделе «Скины»");
                b.close();
            }
            5 => {
                b.open();
                let q = b.row(76.0);
                b.label(q, "Порулить самому", "Одной машиной управляешь ты, остальные её объезжают. Мышка в это время занята машиной, выйти можно по Esc или этой же кнопкой.", 220.0);
                b.button(Id::Drive, q, 184.0);
                b.toggle(Id::Follow, "Ехать за курсором", "Машины гонятся за мышью, маршрут в это время отдыхает");
                b.close();
                b.head("Дрифт-трасса");
                b.open();
                let q = b.row(76.0);
                b.label(q, "Проехать на очки", "Дорога сама строится перед машиной. Очки дают за занос в поворотах, в золотой полосе втрое больше. Чистые повороты подряд поднимают множитель.", 220.0);
                b.button(Id::Track, q, 184.0);
                let q = b.row(52.0);
                b.label(q, "Сложность", "", 320.0);
                b.seg(q, 300.0, &LEVELS.map(|l| l.name.to_string()), Id::Level);
                b.slider(ROAD);
                b.close();
                b.head("Рекорды за всё время");
                b.open();
                let col = |q: &R, i: usize| r(q.right() - [376.0, 176.0][i], q.y, 160.0, q.h);
                let q = b.row(38.0);
                b.text(F::Small, "Сложность", r(q.x + 16.0, q.y, 160.0, q.h), 0.0, true);
                for (i, n) in ["Клавиатура, геймпад", "Мышка"].into_iter().enumerate() { b.text(F::Small, n, col(&q, i), 1.0, true); }
                for (n, l) in LEVELS.iter().enumerate() {
                    let q = b.row(44.0);
                    b.label(q, l.name, "", 400.0);
                    for i in 0..2 { let v = best(n, i); b.text(F::Strong, &if v > 0 { super::score::number(v) } else { "нет".into() }, col(&q, i), 1.0, v == 0); }
                }
                b.close();
                b.head("Клавиши");
                b.open();
                let q = b.row(54.0);
                b.label(q, "Тянуть машину", "Зажми кнопку в любом месте экрана и веди, как игрушечную", 170.0);
                let kw = text::width(F::Head, "Мышка") + 20.0;
                b.deco.push(Deco::Key(r(q.right() - 16.0 - kw, q.cy() - 14.0, kw, 27.0), "Мышка".into()));
                let rows: [(&str, &[&str]); 10] = [("Езда", &["W", "A", "S", "D", "или", "←", "↑", "↓", "→"]), ("Ручник", &["Пробел"]), ("Выстрел", &["F"]), ("Фары", &["L"]), ("Другая машина", &["Tab"]), ("На трассу и обратно", &["T"]), ("Трасса заново", &["R"]), ("Другая трасса", &["N"]), ("Отпустить руль", &["Esc"]), ("Сесть за руль из любой программы", &["Ctrl", "Alt", "D"])];
                keyboard(&mut b, &rows);
                b.close();
                b.head("Геймпад");
                b.open();
                let kind = pad::kind();
                let q = b.row(54.0);
                b.label(q, ["Не подключён", "Подключён Xbox", "Подключён PlayStation"][kind as usize], if kind == pad::NONE { "Подключи его, он найдётся сам. Подходят Xbox, DualShock 4 и DualSense" } else { "Сядь за руль, и можно ехать" }, 0.0);
                let rows: [(&str, &[&str]); 9] = if kind == pad::SONY { [("Тормоз и газ", &["L2", "R2"]), ("Руль", &["Левый стик"]), ("Ручник", &["Крестик"]), ("Выстрел", &["Квадрат"]), ("Фары", &["Треугольник"]), ("Другая машина", &["R1"]), ("На трассу и обратно", &["Share"]), ("Трасса заново", &["Options"]), ("Другая трасса", &["Круг"])] }
                    else { [("Тормоз и газ", &["LT", "RT"]), ("Руль", &["Левый стик"]), ("Ручник", &["A"]), ("Выстрел", &["X"]), ("Фары", &["Y"]), ("Другая машина", &["RB"]), ("На трассу и обратно", &["View"]), ("Трасса заново", &["Menu"]), ("Другая трасса", &["B"])] };
                keyboard(&mut b, &rows);
                b.close();
            }
            6 => {
                b.y -= 20.0;
                b.head("Сколько накатали");
                b.open();
                for (i, (n, t)) in [("За эту сессию", "С запуска программы"), ("За всё время", "Считается, только пока машины едут по экрану")].into_iter().enumerate() {
                    let q = b.row(54.0);
                    b.label(q, n, t, 220.0);
                    b.items.push(Item { id: Id::Time(i), q: r(q.right() - 216.0, q.cy() - 12.0, 200.0, 24.0), g: 99, fix: false });
                }
                b.close();
                b.head("Discord");
                b.open();
                b.toggle(Id::Discord, "Показывать в Discord", "Друзья увидят, что у тебя дрифтуют машины и какие именно");
                b.close();
            }
            _ => {
                b.open();
                let q = b.row(76.0);
                let n = text::wrap(F::Small, &self.upd, q.w - 230.0, 2).len() as f32;
                let top = q.cy() - (21.0 + 16.0 * n) / 2.0;
                b.text(F::Strong, &format!("Версия {}", update::VERSION), r(q.x + 16.0, top, 300.0, 20.0), 0.0, false);
                b.items.push(Item { id: Id::Upd, q: r(q.x + 16.0, top + 20.0, q.w - 230.0, 34.0), g: 99, fix: false });
                b.button(Id::Check, q, 172.0);
                b.toggle(Id::Auto, "Обновляться автоматически", "Новые версии и новые машины скачиваются сами");
                b.close();
                b.head("Откуда обновляться");
                b.open();
                let q = b.row(56.0);
                b.label(q, "Репозиторий на GitHub", if self.repo_bad { "Нужно так: владелец/имя" } else { "Владелец/имя или ссылка" }, 350.0);
                b.next();
                b.item(Id::Repo, r(q.right() - 12.0 - 336.0, q.cy() - 16.0, 336.0, 32.0));
                b.close();
            }
        }
        self.full = b.y + 20.0 - HEAD;
        let max = (self.full - self.view.h).max(0.0);
        if self.scroll > max { self.scroll = max; self.glide = max; }
        self.to = self.to.min(max);
        (self.deco, self.items) = (b.deco, b.items);
        if max > 0.0 { let q = self.thumb().unwrap_or_default(); self.items.push(Item { id: Id::Bar, q: r(self.w - 14.0, q.y, 14.0, q.h), g: 99, fix: true }); }
    }
    /// Выбор темы внизу боковой панели.
    fn look(&self) -> R { r(10.0, self.h - 42.0, SIDE - 20.0, 28.0) }
    /// Ползунок прокрутки.
    fn thumb(&self) -> Option<R> {
        let max = self.full - self.view.h;
        if max <= 0.5 { return None; }
        let room = self.view.h - 8.0;
        let h = (room * self.view.h / self.full).max(36.0);
        Some(r(self.w - 10.0, self.view.y + 4.0 + (room - h) * self.scroll / max, 6.0, h))
    }

    /// Нарисовать область `q`.
    fn render(&mut self, q: &R) {
        self.cv.whole();
        self.cv.enter(q);
        let (th, w, h) = (self.th, self.w, self.h);
        self.cv.rect(&r(0.0, 0.0, w, h), 0.0, th.side);
        // страница лежит листом поверх панели
        let sheet = r(SIDE, 0.0, w - SIDE + 20.0, h + 20.0);
        self.cv.shadow(&sheet, 10.0, 8.0, hex(0).a(th.shadow * 0.35));
        self.cv.rect(&sheet, 10.0, th.page);
        self.sidebar();

        let f = if self.still { 1.0 } else { (1.0 - ((self.t - self.page_t0) / 0.20).clamp(0.0, 1.0)).powi(3) };
        let f = if self.still { 0.0 } else { f };
        let zone = r(SIDE, 0.0, w - SIDE, h);
        if f > 0.0 { self.hot.push(r(SIDE + 1.0, 0.0, w - SIDE, h)); }
        let slide = f * 10.0;
        let left = self.deco_x();
        text::put(&mut self.cv, F::Title, NAMES[self.page], &r(left + 2.0, slide * 0.5, 500.0, HEAD), 0.0, th.text);
        let old = self.cv.enter(&self.view);
        if self.cv.sees(&self.view) {
            let dy = -self.scroll + slide;
            for i in 0..self.deco.len() { self.deco(i, dy); }
            for i in 0..self.items.len() { if !self.items[i].fix { self.item(i, dy); } }
        }
        self.cv.leave(old);
        if self.scroll > 0.5 { let v = self.view; self.cv.rect(&r(v.x, v.y, v.w, self.cv.hair()), 0.0, th.line.a((self.scroll / 12.0).min(1.0))); }
        if self.page == SKINS { self.footer(); }
        for i in 0..self.items.len() { if self.items[i].fix && !matches!(self.items[i].id, Id::Side(_)) { self.item(i, 0.0); } }
        if f > 0.0 { let old = self.cv.enter(&zone); self.cv.rect(&sheet, 10.0, th.page.a(f)); self.cv.leave(old); }
        self.ring();
        self.popup();
    }
    fn deco_x(&self) -> f32 { let w = (self.w - SIDE - PAD * 2.0).min(880.0); SIDE + (self.w - SIDE - w) / 2.0 }

    fn sidebar(&mut self) {
        let th = self.th;
        let zone = r(0.0, 0.0, SIDE - 1.0, self.h);
        if !self.cv.sees(&zone) { return; }
        // машинка наматывает круги вокруг названия; окно неактивно, она ждёт
        let top = r(0.0, 0.0, SIDE - 1.0, SIDE_TOP - 1.0);
        if self.cv.sees(&top) {
            text::put(&mut self.cv, F::Strong, "DriftCar", &r(0.0, 27.0, SIDE - 1.0, 20.0), 0.5, th.text);
            text::put(&mut self.cv, F::Small, &format!("Версия {}", update::VERSION), &r(0.0, 45.0, SIDE - 1.0, 18.0), 0.5, th.dim);
            let ride = self.active && !self.still;
            self.lap.draw(&mut self.cv, &th, &r(26.0, 15.0, SIDE - 53.0, 62.0), settings::SET.vals[settings::CARS].load(Relaxed).max(1) as usize, self.t, ride);
            if ride { self.live.push(top); }
        }
        let look = self.look();
        text::put(&mut self.cv, F::Small, "Тема", &r(look.x + 4.0, look.y - 21.0, look.w, 16.0), 0.0, th.dim);
        self.rail(&look, 3, Id::Look(0), th.text.a(0.08));
        let first = self.items[0].q;
        self.cur = r(first.x, first.y, first.w, 36.0 * NAMES.len() as f32);
        let y = self.an(Id::Side(0), 9, self.page as f32, 200.0);
        self.cv.blob(&first.shift(0.0, 36.0 * y), 8.0, th.accent);
        for i in 0..NAMES.len() {
            let q = self.items[i].q;
            self.cur = q;
            let near = (1.0 - (y - i as f32).abs()).clamp(0.0, 1.0);
            let hv = self.an(Id::Side(i), 0, (self.hover == Some(Id::Side(i)) && i != self.page) as u8 as f32, 120.0);
            if hv > 0.0 { self.cv.rect(&q, 8.0, th.over.a(hv * 1.4)); }
            icons::section(&mut self.cv, i, q.x + 21.0, q.cy(), th.ink.mix(hex(0xFFFFFF), near));
            text::put(&mut self.cv, F::Body, NAMES[i], &r(q.x + 42.0, q.y, q.w - 46.0, q.h), 0.0, th.text.mix(hex(0xFFFFFF), near));
        }
    }

    fn deco(&mut self, i: usize, dy: f32) {
        let th = self.th;
        let cv = &mut self.cv;
        match &self.deco[i] {
            Deco::Card(q) => {
                let q = q.shift(0.0, dy);
                if !cv.sees(&q.grow(4.0)) { return; }
                if !th.dark { cv.shadow(&q.shift(0.0, 1.0), 11.0, 3.0, hex(0).a(0.05)); }
                cv.rect(&q, 11.0, th.card);
                cv.frame(&q, 11.0, 0.0, th.edge);
            }
            Deco::Sep(x, y, w) => { let h = cv.hair(); cv.rect(&r(*x, y + dy, *w, h), 0.0, th.line); }
            Deco::Text(f, s, q, at, dim) => { let q = q.shift(0.0, dy); if cv.sees(&q) { text::put(cv, *f, s, &q, *at, if *dim { th.dim } else { th.text }); } }
            Deco::Key(q, s) => { // клавиша с толщиной снизу
                let q = q.shift(0.0, dy);
                cv.rect(&r(q.x, q.y + 1.5, q.w, q.h), 6.0, if th.dark { hex(0x17171A) } else { hex(0xB9B9C3) });
                cv.rect(&q, 6.0, if th.dark { hex(0x4A4A52) } else { hex(0xFAFAFC) });
                cv.frame(&q, 6.0, 0.0, th.edge.a(1.6));
                text::put(cv, F::Head, s, &q, 0.5, th.text);
            }
            Deco::Seg(q, n, id) => { let (q, n, id) = (q.shift(0.0, dy), *n, *id); self.rail(&q, n, id, th.well); }
        }
    }
    /// Дорожка переключателя из `n` частей с выбранной плашкой.
    fn rail(&mut self, q: &R, n: usize, id: Id, back: Col) {
        let th = self.th;
        self.cv.rect(q, 8.0, back);
        self.cur = *q;
        let on = match id { Id::Cars(_) => SET.vals[CARS].load(Relaxed).max(1) as usize - 1, Id::Look(_) => SET.look.load(Relaxed), Id::Level(_) => SET.level.load(Relaxed), _ => SET.source.load(Relaxed) };
        let at = self.an(id, 9, on as f32, 200.0);
        let one = q.w / n as f32;
        let pill = r(q.x + one * at + 2.0, q.y + 2.0, one - 4.0, q.h - 4.0);
        self.cv.shadow(&pill.shift(0.0, 1.0), 6.0, 3.0, hex(0).a(th.shadow * 0.9));
        self.cv.blob(&pill, 6.5, th.pill);
        for i in 1..n { // чёрточки между невыбранными
            let far = ((at + 0.5 - i as f32).abs() - 0.5).clamp(0.0, 1.0);
            if far > 0.0 { let h = self.cv.hair(); self.cv.rect(&r(q.x + one * i as f32, q.y + 8.0, h, q.h - 16.0), 0.0, th.text.a(0.18 * far)); }
        }
    }

    /// Плашка-плитка: фон, рамка выбранной.
    fn tile(&mut self, q: &R, id: Id, on: bool) -> f32 {
        let th = self.th;
        let hv = self.an(id, 0, (self.hover == Some(id)) as u8 as f32, 130.0);
        let pr = self.an(id, 1, (self.press == Some(id)) as u8 as f32, 90.0);
        let sel = self.an(id, 2, on as u8 as f32, 180.0);
        if !th.dark { self.cv.shadow(&q.shift(0.0, 1.0), 11.0, 3.0 + 5.0 * hv, hex(0).a(0.05 + 0.05 * hv)); }
        self.cv.rect(q, 11.0, th.card.mix(th.tint, sel));
        self.cv.rect(q, 11.0, th.over.a(hv * 0.6 * (1.0 - sel) + pr));
        sel
    }
    fn tile_frame(&mut self, q: &R, sel: f32) {
        self.cv.frame(q, 11.0, 0.0, self.th.edge.a(1.0 - sel));
        if sel > 0.0 { self.cv.frame(q, 11.0, 2.0, (if self.th.dark { self.th.ink } else { self.th.accent }).a(sel)); }
    }
    fn button(&mut self, q: &R, id: Id, s: &str, main: bool) {
        let th = self.th;
        let hv = self.an(id, 0, (self.hover == Some(id)) as u8 as f32, 120.0);
        let pr = self.an(id, 1, (self.press == Some(id)) as u8 as f32, 80.0);
        let rad = q.h / 2.0;
        self.cv.rect(q, rad, if main { th.accent } else { th.btn });
        self.cv.rect(q, rad, hex(if main || !th.dark { 0 } else { 0xFFFFFF }).a(0.07 * hv + 0.12 * pr));
        text::put(&mut self.cv, F::Strong, s, q, 0.5, if main { hex(0xFFFFFF) } else { th.text });
    }

    fn item(&mut self, i: usize, dy: f32) {
        let th = self.th;
        let id = self.items[i].id;
        let q = self.items[i].q.shift(0.0, dy);
        if !self.cv.sees(&q.grow(6.0)) { return; }
        self.cur = q;
        match id {
            Id::Side(_) => {}
            Id::Source(i) => { let s = ["Музыка", "Микрофон", "Без звука"][i]; self.part(&q, id, s, SET.source.load(Relaxed) == i); }
            Id::Look(i) => self.part(&q, id, theme::LOOKS[i], SET.look.load(Relaxed) == i),
            Id::Cars(i) => { let s = (i + 1).to_string(); self.part(&q, id, &s, SET.vals[CARS].load(Relaxed) as usize == i + 1); }
            Id::Status => {
                let (src, heard) = (SET.source.load(Relaxed), SET.heard.load(Relaxed));
                let trouble = src == settings::MIC && SET.trouble.load(Relaxed) > 0;
                let on = src != settings::NOTHING && heard != SILENT && !trouble;
                let meter = r(q.x + 16.0, q.cy() - 9.0, 70.0, 18.0);
                let to = if on { (heard as f32 / 100.0).clamp(0.0, 1.0) } else { 0.0 };
                self.level += (to - self.level) * if self.still { 1.0 } else { 0.25 };
                if self.active && (on || self.level > 0.01) { self.live.push(q); }
                for n in 0..12 {
                    let fill = (self.level * 12.0 - n as f32).clamp(0.0, 1.0);
                    let x = meter.x + n as f32 * 5.9;
                    let hh = 6.0 + n as f32 * 0.9;
                    self.cv.rect(&r(x, meter.cy() - hh / 2.0, 3.0, hh), 1.5, if src == settings::NOTHING { th.track.a(0.6) } else { th.track.mix(if th.dark { th.ink } else { th.accent }, fill) });
                }
                let w = q.w - 118.0;
                let lines = text::wrap(F::Small, &self.status, w, 2);
                let top = q.cy() - 8.0 * lines.len() as f32;
                for (i, l) in lines.iter().enumerate() { text::put(&mut self.cv, F::Small, l, &r(q.x + 102.0, top + 16.0 * i as f32, w, 16.0), 0.0, if trouble { th.text } else { th.dim }); }
            }
            Id::Time(n) => text::put(&mut self.cv, F::Strong, &self.times[n], &q, 1.0, th.text),
            Id::Upd => {
                let lines = text::wrap(F::Small, &self.upd, q.w, 2);
                for (i, l) in lines.iter().enumerate() { text::put(&mut self.cv, F::Small, l, &r(q.x, q.y + 1.0 + 16.0 * i as f32, q.w, 16.0), 0.0, th.dim); }
            }
            Id::Follow | Id::OnTop | Id::Lamps | Id::Discord | Id::Auto => self.toggle(&q, id),
            Id::Slider(n) => self.slider(&q, n),
            Id::Plan(n) => {
                let hv = self.an(id, 0, (self.hover == Some(id)) as u8 as f32 + (self.press == Some(id)) as u8 as f32, 120.0);
                let in_ = r(q.x + 4.0, q.y + 3.0, q.w - 8.0, q.h - 6.0);
                if hv > 0.0 { self.cv.rect(&in_, 8.0, th.over.a(hv)); }
                let on = self.an(id, 2, (SET.plan.load(Relaxed) == n) as u8 as f32, 160.0);
                if on > 0.0 { icons::check(&mut self.cv, q.x + 23.0, q.cy(), th.ink.a(on)); }
            }
            Id::Screen => {
                let hv = self.an(id, 0, (self.hover == Some(id)) as u8 as f32 + self.menu.is_some() as u8 as f32, 120.0);
                self.cv.rect(&q, 8.0, th.well);
                self.cv.rect(&q, 8.0, th.over.a(hv));
                let on = SET.screen.lock().unwrap().clone();
                let s = self.screens.iter().find(|s| s.0 == on).map_or("Все экраны", |s| &s.1).to_string();
                let s = text::fit(F::Body, &s, q.w - 44.0);
                text::put(&mut self.cv, F::Body, &s, &r(q.x + 12.0, q.y, q.w - 40.0, q.h), 0.0, th.text);
                icons::updown(&mut self.cv, q.right() - 15.0, q.cy(), th.dim);
            }
            Id::Reset => { let s = if self.undo.is_some() { "Вернуть" } else { "Сбросить всё" }; self.button(&q, id, s, false) }
            Id::Pop => self.button(&q, id, "Пробный выстрел", false),
            Id::Check => self.button(&q, id, "Проверить сейчас", false),
            Id::Level(i) => self.part(&q, id, LEVELS[i].name, SET.level.load(Relaxed) == i),
            Id::Track => { let on = SET.drive.load(Relaxed) && SET.track.load(Relaxed); self.button(&q, id, if on { "Сойти с трассы" } else { "На трассу" }, true) }
            Id::Drive => { let on = SET.drive.load(Relaxed) && !SET.track.load(Relaxed); self.button(&q, id, if on { "Отпустить руль" } else { "Сесть за руль" }, true) }
            Id::Repo => {
                let hv = self.an(id, 0, (self.hover == Some(id) && !self.editing) as u8 as f32, 120.0);
                self.cv.rect(&q, 8.0, th.well);
                self.cv.rect(&q, 8.0, th.over.a(hv));
                if self.editing { self.cv.frame(&q, 8.0, 2.0, if th.dark { th.ink } else { th.accent }); return; }
                let (s, c) = if self.repo.is_empty() { ("владелец/имя", th.dim) } else { (self.repo.as_str(), th.text) };
                let s = text::fit(F::Body, s, q.w - 24.0);
                text::put(&mut self.cv, F::Body, &s, &r(q.x + 12.0, q.y, q.w - 24.0, q.h), 0.0, c);
            }
            Id::Route(n) => {
                let on = SET.route.load(Relaxed) == n;
                let sel = self.tile(&q, id, on);
                let go = self.an(id, 3, (on || self.hover == Some(id) || (self.keys && self.focus == Some(id))) as u8 as f32, 200.0);
                if go > 0.0 && (self.active || self.hover == Some(id)) { self.live.push(q.grow(1.0)); }
                self.mini.draw(&mut self.cv, th, n, &q, sel, if self.still { 0.0 } else { go }, self.t);
                text::put(&mut self.cv, F::Small, ROUTES[n], &r(q.x, q.bottom() - 28.0, q.w, 20.0), 0.5, th.text);
                self.tile_frame(&q, sel);
            }
            Id::Skin(n) => self.skin(&q, n),
            Id::Neon(n) => {
                let car = neon::who();
                let hv = self.an(id, 0, (self.hover == Some(id)) as u8 as f32, 120.0);
                let on = self.an(id, 2, (settings::neon(car) == n) as u8 as f32, 160.0);
                let (x, y) = (q.cx(), q.cy());
                neon::swatch(&mut self.cv, th, n, x, y, 11.0 + hv, if self.still { 0.0 } else { self.t });
                if on > 0.0 { self.cv.arc(x, y, 15.2, 0.0, std::f32::consts::TAU, 2.0, (if th.dark { th.ink } else { th.accent }).a(on)); }
                if neon::alive(n) && self.active && !self.still { self.live.push(q); }
            }
            Id::Bar => {
                let Some(t) = self.thumb() else { return };
                let hv = self.an(id, 0, (self.hover == Some(id) || self.press == Some(id)) as u8 as f32, 130.0);
                self.cv.blob(&r(t.x - hv * 2.0, t.y, t.w + hv * 2.0, t.h), 4.0, th.text.a(0.26 + 0.24 * hv));
            }
        }
    }
    /// Часть переключателя: сама подпись, выбранная плашка уже нарисована.
    fn part(&mut self, q: &R, id: Id, s: &str, on: bool) {
        let hv = self.an(id, 0, (self.hover == Some(id) && !on) as u8 as f32, 120.0);
        if hv > 0.0 { self.cv.rect(&r(q.x + 2.0, q.y + 2.0, q.w - 4.0, q.h - 4.0), 6.5, self.th.over.a(hv)); }
        text::put(&mut self.cv, if let Id::Look(_) = id { F::Small } else { F::Body }, s, q, 0.5, self.th.text);
    }
    fn toggle(&mut self, q: &R, id: Id) {
        let th = self.th;
        let v = match id { Id::Follow => &SET.follow, Id::OnTop => &SET.on_top, Id::Lamps => &SET.lamps, Id::Discord => &SET.discord, _ => &SET.auto_update }.load(Relaxed);
        let on = self.an(id, 2, v as u8 as f32, 200.0);
        let pr = self.an(id, 1, (self.press == Some(id)) as u8 as f32, 120.0);
        let hv = self.an(id, 0, (self.hover == Some(id)) as u8 as f32, 120.0);
        let s = r(q.right() - 16.0 - 40.0, q.cy() - 12.0, 40.0, 24.0);
        self.cv.rect(&s, 12.0, th.off.mix(th.accent, on));
        self.cv.rect(&s, 12.0, hex(0).a(0.06 * hv));
        let kw = 20.0 + 4.0 * pr; // под пальцем ручка чуть тянется
        let k = r(s.x + 2.0 + (36.0 - kw) * on, s.y + 2.0, kw, 20.0);
        self.cv.shadow(&k.shift(0.0, 1.0), 10.0, 3.0, hex(0).a(0.22));
        self.cv.blob(&k, 10.0, th.knob);
    }
    fn slider(&mut self, q: &R, n: usize) {
        let th = self.th;
        let id = Id::Slider(n);
        let s = &SLIDERS[n];
        let v = SET.vals[n].load(Relaxed);
        let span = (s.max - s.min) as f32;
        let drag = self.press == Some(id);
        let u = self.an(id, 3, (v - s.min.min(v)) as f32 / span, if drag { 0.0 } else { 180.0 });
        let hv = self.an(id, 0, (self.hover == Some(id) || drag) as u8 as f32, 120.0);
        let (x0, w, y) = (q.x + 10.0, q.w - 20.0, q.cy());
        // засечка на исходном значении
        let d = x0 + w * (s.def - s.min) as f32 / span;
        let far = (((d - x0 - w * u).abs() - 8.0) / 6.0).clamp(0.0, 1.0); // под самой ручкой не нужна
        self.cv.rect(&r(d - 0.75, y + 6.0, 1.5, 5.0), 0.7, th.dim.a(0.7 * far));
        self.cv.rect(&r(x0 - 2.0, y - 2.0, w + 4.0, 4.0), 2.0, th.track);
        self.cv.blob(&r(x0 - 2.0, y - 2.0, 4.0 + w * u, 4.0), 2.0, if th.dark { th.ink } else { th.accent });
        let rad = 9.0 + 0.8 * hv;
        let k = r(x0 + w * u - rad, y - rad, rad * 2.0, rad * 2.0);
        self.cv.shadow(&k.shift(0.0, 1.0), rad, 4.0, hex(0).a(0.26));
        self.cv.blob(&k.grow(0.6), rad + 0.6, hex(0).a(0.12));
        self.cv.blob(&k, rad, th.knob);
        text::put(&mut self.cv, F::Body, &shown(n), &r(q.right() + 4.0, q.y, 48.0, q.h), 1.0, th.dim);
    }
    fn dot(q: &R) -> R { r(q.x + 7.0, q.y + 7.0, 18.0, 18.0) }
    fn skin(&mut self, q: &R, n: usize) {
        let th = self.th;
        let id = Id::Skin(n);
        let place = settings::skins().iter().position(|k| *k == n);
        let over = self.hover == Some(id) && self.press != Some(Id::Bar);
        let sel = self.tile(q, id, place.is_some());
        let ready = self.gal.ready(n);
        if over { self.live.push(q.grow(3.0)); }
        let show = self.an(id, 5, ready as u8 as f32, 220.0);
        let old = self.cv.enter(&q.grow(-2.0));
        let body = r(q.x + 2.0, q.y + 2.0, q.w - 4.0, q.h - 38.0);
        self.gal.draw(&mut self.cv, th, n, &body, if over { self.turn.max(0.001) } else { 0.0 }, self.turn, show);
        self.cv.leave(old);
        let mut l = skins::skin(n).name.split('\n');
        let (a, b) = (l.next().unwrap_or(""), l.next().unwrap_or(""));
        for (i, (s, f, c)) in [(a, F::Head, th.text), (b, F::Small, th.dim)].into_iter().enumerate() {
            let y = q.bottom() - 37.0 + 16.0 * i as f32 + if b.is_empty() { 7.0 } else { 0.0 };
            let s = text::fit(f, s, q.w - 10.0);
            text::put(&mut self.cv, f, &s, &r(q.x, y, q.w, 16.0), 0.5, c);
        }
        self.tile_frame(q, sel);
        if let Some(k) = place { // кружок неона слева, номер в очереди справа
            let d = Self::dot(q);
            let mine = neon::who() == n;
            self.cv.disc(d.cx(), d.cy(), 9.0, th.card);
            neon::swatch(&mut self.cv, th, settings::neon(n), d.cx(), d.cy(), 6.0, 0.0);
            self.cv.arc(d.cx(), d.cy(), 9.0, 0.0, std::f32::consts::TAU, if mine { 2.0 } else { 1.0 }, if !mine { th.dim.a(0.6) } else if th.dark { th.ink } else { th.accent });
            let s = (k + 1).to_string();
            let bw = (text::width(F::Mini, &s) + 11.0).max(18.0);
            let b = r(q.right() - 7.0 - bw, q.y + 7.0, bw, 18.0);
            self.cv.rect(&b, 9.0, th.accent);
            text::put(&mut self.cv, F::Mini, &s, &b, 0.5, hex(0xFFFFFF));
        }
    }
    /// Низ страницы скинов: чей неон и какой.
    fn footer(&mut self) {
        let th = self.th;
        let x = self.deco_x();
        let q = r(SIDE, self.h - FOOT, self.w - SIDE, FOOT);
        if !self.cv.sees(&q) { return; }
        self.cv.rect(&r(q.x, q.y, q.w, self.cv.hair()), 0.0, th.line);
        let car = neon::who();
        let c = match self.hover { Some(Id::Neon(i)) => i, _ => settings::neon(car) };
        let room = self.items.iter().find(|i| i.id == Id::Neon(0)).map_or(200.0, |i| i.q.x - x - 8.0);
        let s = text::fit(F::Strong, &format!("Неон: {}", skins::skin(car).name.replace('\n', " ")), room);
        text::put(&mut self.cv, F::Strong, &s, &r(x + 4.0, q.cy() - 20.0, room, 20.0), 0.0, th.text);
        text::put(&mut self.cv, F::Small, neon::name(c), &r(x + 4.0, q.cy() + 1.0, room, 18.0), 0.0, th.dim);
    }
    /// Обводка того, что выбрано с клавиатуры.
    fn ring(&mut self) {
        if !self.keys || self.menu.is_some() { return; }
        let Some(id) = self.focus else { return };
        let Some(q) = self.place(id) else { return };
        let fix = self.items.iter().any(|i| i.id == id && i.fix);
        let (q, rad) = match id {
            Id::Slider(_) => (r(q.x - 2.0, q.y + 5.0, q.w + 4.0, q.h - 10.0), 13.0),
            Id::Follow | Id::OnTop | Id::Lamps | Id::Discord | Id::Auto => (r(q.right() - 60.0, q.cy() - 16.0, 48.0, 32.0), 16.0),
            Id::Reset | Id::Pop | Id::Check | Id::Drive | Id::Track => (q.grow(4.0), 19.0),
            Id::Route(_) | Id::Skin(_) => (q.grow(4.0), 15.0),
            Id::Neon(_) => (r(q.cx() - 19.0, q.cy() - 19.0, 38.0, 38.0), 19.0),
            Id::Plan(_) => (r(q.x + 3.0, q.y + 2.0, q.w - 6.0, q.h - 4.0), 9.0),
            _ => (q.grow(3.0), 11.0),
        };
        let old = if fix { self.cv.clip() } else { let v = self.view; self.cv.enter(&v) };
        self.cv.frame(&q, rad, 2.5, self.th.ink.a(0.95));
        self.cv.leave(old);
    }
    fn popup(&mut self) {
        let th = self.th;
        let Some((q, on, hot, t0, opts)) = self.menu.as_ref().map(|m| (m.q, m.on, m.hot, m.t0, m.opts.iter().map(|o| o.1.clone()).collect::<Vec<_>>())) else { return };
        let f = if self.still { 1.0 } else { 1.0 - (1.0 - ((self.t - t0) / 0.15).clamp(0.0, 1.0)).powi(3) };
        if f < 1.0 { self.hot.push(q.grow(24.0)); }
        let q = q.shift(0.0, (1.0 - f) * 6.0);
        self.cv.shadow(&q.shift(0.0, 4.0), 11.0, 20.0, hex(0).a(th.shadow * f));
        self.cv.rect(&q, 11.0, th.menu.a(f));
        self.cv.frame(&q, 11.0, 0.0, th.edge.a(1.8 * f));
        for (i, s) in opts.iter().enumerate() {
            let o = r(q.x + 5.0, q.y + 5.0 + OPT * i as f32, q.w - 10.0, OPT);
            if i == hot { self.cv.rect(&o, 7.0, th.accent.a(f)); }
            let c = if i == hot { hex(0xFFFFFF) } else { th.text }.a(f);
            if i == on { icons::check(&mut self.cv, o.x + 14.0, o.cy(), c); }
            text::put(&mut self.cv, F::Body, &text::fit(F::Body, s, o.w - 38.0), &r(o.x + 30.0, o.y, o.w - 34.0, o.h), 0.0, c);
        }
    }

    /// Перерисовать накопленное и показать. Заводит таймер, если что-то движется.
    fn flush(&mut self) {
        self.t = self.start.elapsed().as_secs_f32();
        if self.dirty.is_empty() { return self.pace(); }
        let mut v: Vec<R> = vec![];
        for mut q in std::mem::take(&mut self.dirty) { // пересекающиеся области сливаем, если это не раздувает их
            while let Some(i) = v.iter().position(|o| { let u = o.union(&q); o.hits(&q) && u.w * u.h < (o.w * o.h + q.w * q.h) * 1.3 }) { q = q.union(&v.swap_remove(i)); }
            v.push(q);
        }
        unsafe {
            let dc = GetDC(self.win);
            let moved = self.moved.take();
            for q in &v { self.render(q); if moved.is_none() { self.show(dc, self.cv.snap(q)); } }
            if let Some(m) = moved { // при прокрутке показываем всё разом, чтобы не было шва
                self.show(dc, self.cv.snap(&m));
                for q in &v { self.show(dc, self.cv.snap(q)); }
            }
            ReleaseDC(self.win, dc);
        }
        self.pace();
    }
    unsafe fn show(&self, dc: HDC, q: [i32; 4]) {
        let c = &self.cv;
        let (x0, y0, x1, y1) = (q[0].max(0), q[1].max(0), q[2].min(c.w), q[3].min(c.h));
        if x0 >= x1 || y0 >= y1 { return; }
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: c.w, biHeight: -(y1 - y0), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        SetDIBitsToDevice(dc, x0, y0, (x1 - x0) as u32, (y1 - y0) as u32, x0, 0, 0, (y1 - y0) as u32, c.px[(y0 * c.w) as usize..].as_ptr() as _, &bi, DIB_RGB_COLORS);
    }
    /// Таймер: часто для плавных переходов, реже для катающихся машинок, иначе никакого.
    fn pace(&mut self) {
        let asleep = unsafe { IsIconic(self.win).as_bool() };
        if self.page == SKINS && !asleep { self.order(); }
        let want = if asleep { 0 } else if self.gal.busy() || !self.hot.is_empty() || self.glide != self.to { 15 } else if !self.live.is_empty() { 33 } else { 0 };
        if want == self.tick { return; }
        self.tick = want;
        unsafe { if want == 0 { let _ = KillTimer(self.win, 2); } else { SetTimer(self.win, 2, want, None); } }
    }
    fn step(&mut self) {
        self.t = self.start.elapsed().as_secs_f32();
        let dt = (self.t - self.last).clamp(0.0, 0.05);
        self.last = self.t;
        self.dirty.append(&mut self.hot);
        self.dirty.append(&mut self.live);
        if let Some(Id::Skin(_)) = self.hover { self.turn += dt * 2.2; }
        if self.glide != self.to {
            let s = if self.still { self.to } else { self.glide + (self.to - self.glide) * (1.0 - (-dt * 17.0).exp()) };
            self.set_scroll(if (self.to - s).abs() < 0.4 { self.to } else { s });
        }
        if self.page == SKINS {
            for n in self.gal.take() { self.mark(Some(Id::Skin(n))); }
            self.order();
        }
        self.flush();
    }
    /// Заказать картинки тех плиток, что видны и ещё пусты.
    fn order(&mut self) {
        let v = self.view;
        let miss = self.items.iter().filter_map(|i| match i.id { Id::Skin(n) if !self.gal.ready(n) && i.q.shift(0.0, -self.scroll).hits(&v) => Some(n), _ => None }).collect();
        self.gal.order(miss);
    }
    /// Прокрутить: готовое сдвигаем, рисуем только открывшуюся полосу.
    fn set_scroll(&mut self, s: f32) {
        self.glide = s;
        let k = self.cv.k;
        let s = (s * k).round() / k; // целыми точками экрана
        let d = self.scroll - s;
        if d == 0.0 { return; }
        self.scroll = s;
        let (v, w) = (self.view, self.w);
        if let Some(t) = self.thumb() { if let Some(i) = self.items.iter_mut().find(|i| i.id == Id::Bar) { i.q = r(w - 14.0, t.y, 14.0, t.h); } }
        if d.abs() > v.h * 0.7 || self.t - self.page_t0 < 0.25 { self.dirty(v); }
        else {
            self.cv.slide(&v, (d * k).round() as i32);
            self.moved = Some(v);
            // что собирались перерисовать, уехало вместе со страницей
            for i in 0..self.dirty.len() { let q = self.dirty[i]; if q.hits(&v) { self.dirty.push(q.shift(0.0, d)); } }
            for q in self.hot.iter_mut().chain(&mut self.live) { if q.hits(&v) { *q = q.union(&q.shift(0.0, d)); } }
            let top = d.max(0.0) + 3.0;
            self.dirty(r(v.x, v.y, v.w, top));
            if d < 0.0 { self.dirty(r(v.x, v.bottom() + d - 2.0, v.w, 2.0 - d)); }
            self.dirty(r(w - 16.0, v.y, 16.0, v.h));
        }
        let (x, y) = self.mouse;
        if self.press.is_none() { self.point(x, y); }
    }
    fn scroll_to(&mut self, y: f32) { self.to = y.clamp(0.0, (self.full - self.view.h).max(0.0)); self.pace(); }

    fn hit(&self, x: f32, y: f32) -> Option<Id> {
        let ok = |i: &&Item| i.g != 99 || i.id == Id::Bar;
        let top = self.items.iter().rev().filter(ok).find(|i| i.fix && i.q.has(x, y));
        top.or_else(|| self.view.has(x, y).then(|| self.items.iter().filter(ok).find(|i| !i.fix && i.q.has(x, y + self.scroll))).flatten()).map(|i| i.id)
    }
    /// Мышь теперь здесь.
    fn point(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        if let Some(m) = &mut self.menu {
            let i = ((y - m.q.y - 5.0) / OPT).floor();
            if m.q.has(x, y) && i >= 0.0 && (i as usize) < m.opts.len() && m.hot != i as usize { m.hot = i as usize; let q = m.q; self.dirty(q); }
            return;
        }
        let now = self.hit(x, y);
        if now == self.hover { return; }
        let was = self.hover;
        self.hover = now;
        self.turn = 0.0;
        self.mark(was); self.mark(now);
        if matches!(was, Some(Id::Neon(_))) || matches!(now, Some(Id::Neon(_))) { let q = r(SIDE, self.h - FOOT, self.w - SIDE, FOOT); self.dirty(q); }
    }
    /// Поставить ползунок туда, где мышь.
    fn drag(&mut self, x: f32) {
        match self.press {
            Some(Id::Slider(i)) => {
                let Some(q) = self.place(Id::Slider(i)) else { return };
                let s = &SLIDERS[i];
                let u = ((x - q.x - 10.0) / (q.w - 20.0)).clamp(0.0, 1.0);
                let v = (s.min as f32 + u * (s.max - s.min) as f32).round() as u32;
                self.put(i, if v.abs_diff(100) <= 3 { 100 } else { v }); // около середины прилипает к исходному значению
            }
            Some(Id::Bar) => {
                let Some(t) = self.thumb() else { return };
                let room = self.view.h - 8.0 - t.h;
                let to = (self.mouse.1 - self.grab - self.view.y - 4.0) / room * (self.full - self.view.h);
                self.scroll_to(to);
                let to = self.to;
                self.set_scroll(to);
            }
            _ => {}
        }
    }
    fn put(&mut self, i: usize, v: u32) {
        settings::put(i, v);
        if self.undo.take().is_some() { self.layout(); self.all(); }
        self.seen = snapshot();
        if let Some(q) = self.place(Id::Slider(i)) { self.dirty(r(q.x - 4.0, q.y - 2.0, q.w + 62.0, q.h + 4.0)); }
    }

    fn down(&mut self, x: f32, y: f32) -> Vec<Do> {
        let mut out = vec![];
        if self.editing { out.push(Do::Leave); }
        if self.keys { self.keys = false; let f = self.focus; self.mark(f); }
        if let Some(m) = &self.menu {
            let (inside, i) = (m.q.has(x, y), m.hot);
            if inside { self.pick(i); }
            self.close_menu();
            self.point(x, y);
            return out;
        }
        self.point(x, y);
        let Some(id) = self.hover else { return out };
        self.press = Some(id);
        self.focus = Some(id);
        self.mark(Some(id));
        match id {
            Id::Side(_) | Id::Look(_) | Id::Source(_) | Id::Cars(_) | Id::Level(_) => { out.extend(self.act(id)); } // выбор виден сразу, как нажал
            Id::Slider(_) => self.drag(x),
            Id::Bar => { self.grab = y - self.thumb().map_or(y, |t| t.y); self.focus = None; }
            Id::Screen => self.open_menu(),
            _ => {}
        }
        out
    }
    fn up(&mut self, x: f32, y: f32) -> Vec<Do> {
        let Some(id) = self.press.take() else { return vec![] };
        self.mark(Some(id));
        if let Id::Slider(_) = id { settings::save(); return vec![]; }
        if id == Id::Screen { return vec![]; }
        self.point(x, y);
        if self.hover != Some(id) || matches!(id, Id::Side(_) | Id::Look(_) | Id::Source(_) | Id::Cars(_) | Id::Level(_) | Id::Bar) { return vec![]; }
        if let Id::Skin(n) = id { // щёлкнули по кружку неона
            let dot = self.place(id).is_some_and(|q| Self::dot(&q).grow(5.0).has(x, y));
            if dot && settings::skins().contains(&n) { self.whose(n); return vec![]; }
        }
        self.act(id)
    }
    /// Полоска неона внизу теперь для машины `n`.
    fn whose(&mut self, n: usize) { neon::WHO.store(n, Relaxed); self.all(); }

    /// Нажали на деталь (мышью или с клавиатуры).
    fn act(&mut self, id: Id) -> Vec<Do> {
        let mut out = vec![];
        match id {
            Id::Side(i) => { self.go(i); return out; }
            Id::Look(i) => { SET.look.store(i.min(2), Relaxed); self.retheme(); }
            Id::Source(i) => SET.source.store(i.min(2), Relaxed),
            Id::Follow => { SET.follow.fetch_xor(true, Relaxed); }
            Id::Route(i) => { // выбрали обычную поездку: с трассы сходим
                settings::set_route(i);
                if SET.track.swap(false, Relaxed) { SET.drive.store(false, Relaxed); }
            }
            Id::Cars(i) => { settings::put(CARS, i as u32 + 1); }
            Id::Plan(i) => SET.plan.store(i.min(PLANS.len() - 1), Relaxed),
            Id::Screen => { self.open_menu(); return out; }
            Id::OnTop => { SET.on_top.fetch_xor(true, Relaxed); }
            Id::Lamps => { SET.lamps.fetch_xor(true, Relaxed); }
            Id::Discord => { SET.discord.fetch_xor(true, Relaxed); }
            Id::Auto => { SET.auto_update.fetch_xor(true, Relaxed); }
            Id::Pop => { SET.test_pop.store(true, Relaxed); return out; }
            Id::Level(i) => SET.level.store(i.min(LEVELS.len() - 1), Relaxed),
            Id::Drive | Id::Track => { // второе нажатие возвращает к обычной поездке
                let track = id == Id::Track;
                let stop = SET.drive.load(Relaxed) && SET.track.load(Relaxed) == track;
                SET.track.store(track && !stop, Relaxed);
                SET.drive.store(!stop, Relaxed);
            }
            Id::Reset => match self.undo.take() {
                Some(v) => for (i, v) in v.into_iter().enumerate() { settings::put(i, v); },
                None => {
                    self.undo = Some(SET.vals.iter().map(|v| v.load(Relaxed)).collect());
                    for (i, s) in SLIDERS.iter().enumerate() { settings::put(i, s.def); }
                }
            },
            Id::Check => { self.take_repo(); update::check_now(); self.words(); self.layout(); self.all(); return out; }
            Id::Repo => { out.push(Do::Edit); return out; }
            Id::Neon(i) => settings::set_neon(neon::who(), i),
            Id::Skin(i) => {
                let mut v = settings::skins();
                if !v.contains(&i) { neon::WHO.store(i, Relaxed); }
                match v.iter().position(|k| *k == i) { Some(p) if v.len() > 1 => { v.remove(p); } Some(_) => {} None => v.push(i) }
                settings::set_skins(v);
            }
            Id::Slider(_) | Id::Status | Id::Time(_) | Id::Upd | Id::Bar => return out,
        }
        settings::save();
        self.words();
        self.seen = snapshot();
        if id == Id::Reset || self.screens.is_empty() { self.layout(); }
        self.all();
        out
    }

    /// Запомнить репозиторий из поля ввода.
    fn take_repo(&mut self) {
        match update::clean_repo(&self.repo) {
            Some(q) => { if q != settings::repo() { *SET.repo.lock().unwrap() = q; settings::save(); } self.repo_bad = false; }
            None => { self.repo_bad = !self.repo.trim().is_empty(); if !self.repo_bad { self.repo = settings::repo(); } }
        }
    }

    fn open_menu(&mut self) {
        self.screens = unsafe { super::monitor_names() }; // мониторы могли подключить или отключить
        let Some(b) = self.place(Id::Screen) else { return };
        let on = SET.screen.lock().unwrap().clone();
        let mut opts = vec![(String::new(), "Все экраны".to_string())];
        opts.extend(self.screens.iter().cloned());
        let on = opts.iter().skip(1).position(|o| o.0 == on).map_or(0, |i| i + 1);
        let h = OPT * opts.len() as f32 + 10.0;
        // выбранная строка ложится на кнопку, список не вылезает за окно
        let y = (b.cy() - 5.0 - OPT * (on as f32 + 0.5)).min(self.h - h - 8.0).max(8.0);
        self.menu = Some(Menu { q: r(b.x - 6.0, y, b.w + 12.0, h), opts, on, hot: on, t0: self.t });
        self.hover = None;
        self.all();
    }
    fn close_menu(&mut self) { self.menu = None; self.all(); }
    fn pick(&mut self, i: usize) {
        let Some(o) = self.menu.as_ref().and_then(|m| m.opts.get(i)) else { return };
        *SET.screen.lock().unwrap() = o.0.clone();
        settings::save();
        self.layout();
    }

    /// Выбрано ли это сейчас (для входа в группу с клавиатуры).
    fn on(&self, id: Id) -> bool {
        match id {
            Id::Side(i) => self.page == i, Id::Look(i) => SET.look.load(Relaxed) == i, Id::Source(i) => SET.source.load(Relaxed) == i, Id::Route(i) => SET.route.load(Relaxed) == i,
            Id::Level(i) => SET.level.load(Relaxed) == i, Id::Cars(i) => SET.vals[CARS].load(Relaxed) as usize == i + 1, Id::Plan(i) => SET.plan.load(Relaxed) == i,
            Id::Skin(i) => settings::skins().first() == Some(&i), Id::Neon(i) => settings::neon(neon::who()) == i, _ => false,
        }
    }
    fn set_focus(&mut self, id: Id) {
        let was = self.focus;
        self.focus = Some(id);
        self.keys = true;
        self.mark(was); self.mark(Some(id));
        if let Some(i) = self.items.iter().find(|i| i.id == id && !i.fix) { // подкрутить, чтобы было видно
            let (a, b) = (i.q.y - self.view.y - 12.0, i.q.bottom() - self.view.y + 12.0 - self.view.h);
            if self.to > a { self.scroll_to(a); } else if self.to < b { self.scroll_to(b); }
        }
    }
    fn tab(&mut self, back: bool) {
        let mut gs: Vec<usize> = self.items.iter().map(|i| i.g).filter(|g| *g != 99).collect();
        gs.sort_unstable();
        gs.dedup();
        let cur = self.focus.and_then(|f| self.items.iter().find(|i| i.id == f)).and_then(|i| gs.iter().position(|g| *g == i.g));
        let n = gs.len();
        let k = match (cur, back) { (None, _) => 0, (Some(c), false) => (c + 1) % n, (Some(c), true) => (c + n - 1) % n };
        let mut of = self.items.iter().filter(|i| i.g == gs[k]).map(|i| i.id);
        let Some(first) = of.next() else { return };
        let id = if self.on(first) { first } else { of.find(|i| self.on(*i)).unwrap_or(first) };
        self.set_focus(id);
    }
    /// Стрелка: перейти к соседу в группе.
    fn arrow(&mut self, dx: i32, dy: i32) -> Vec<Do> {
        let Some(f) = self.focus.filter(|f| self.items.iter().any(|i| i.id == *f)) else { self.set_focus(Id::Side(self.page)); return vec![] };
        if let Id::Slider(i) = f { self.nudge(i, (dx - dy) * 5); return vec![]; }
        let me = self.items.iter().position(|i| i.id == f).unwrap();
        let (g, q) = (self.items[me].g, self.items[me].q);
        let same: Vec<&Item> = self.items.iter().filter(|i| i.g == g).collect();
        let to = if dy == 0 { let k = same.iter().position(|i| i.id == f).unwrap() as i32 + dx; (k >= 0).then(|| same.get(k as usize)).flatten().map(|i| i.id) }
        else {
            let far = |i: &&&Item| (((i.q.cy() - q.cy()) * dy as f32) * 8.0 + (i.q.cx() - q.cx()).abs()) as i32;
            same.iter().filter(|i| (i.q.cy() - q.cy()) * dy as f32 > q.h * 0.5).min_by_key(far).map(|i| i.id)
        };
        let Some(id) = to else { if dy != 0 { let y = self.to + 60.0 * dy as f32; self.scroll_to(y); } return vec![] };
        self.set_focus(id);
        if matches!(id, Id::Side(_) | Id::Look(_) | Id::Source(_) | Id::Cars(_) | Id::Level(_) | Id::Plan(_) | Id::Neon(_)) { self.act(id) } else { vec![] }
    }
    fn nudge(&mut self, i: usize, d: i32) { let v = SET.vals[i].load(Relaxed) as i32 + d; self.put(i, v.max(0) as u32); settings::save(); }

    fn key(&mut self, k: VIRTUAL_KEY, shift: bool, ctrl: bool) -> Vec<Do> {
        if let Some(m) = &mut self.menu {
            let n = m.opts.len();
            match k {
                VK_DOWN => m.hot = (m.hot + 1) % n, VK_UP => m.hot = (m.hot + n - 1) % n, VK_HOME => m.hot = 0, VK_END => m.hot = n - 1,
                VK_RETURN | VK_SPACE => { let i = m.hot; self.pick(i); self.close_menu(); }
                VK_ESCAPE | VK_TAB => self.close_menu(),
                _ => return vec![],
            }
            self.all();
            return vec![];
        }
        let slider = match self.focus { Some(Id::Slider(i)) if self.keys => Some(i), _ => None };
        match (k, slider) {
            (VK_ESCAPE, _) => return vec![Do::Close],
            (VK_TAB, _) if ctrl => { let n = NAMES.len(); self.go((self.page + if shift { n - 1 } else { 1 }) % n); }
            (VK_TAB, _) => self.tab(shift),
            (VK_LEFT, _) => return self.arrow(-1, 0), (VK_RIGHT, _) => return self.arrow(1, 0),
            (VK_UP, _) => return self.arrow(0, -1), (VK_DOWN, _) => return self.arrow(0, 1),
            (VK_PRIOR, Some(i)) => self.nudge(i, 20), (VK_NEXT, Some(i)) => self.nudge(i, -20),
            (VK_HOME, Some(i)) => self.nudge(i, -9999), (VK_END, Some(i)) => self.nudge(i, 9999),
            (VK_PRIOR, _) => { let y = self.to - self.view.h * 0.85; self.scroll_to(y); }
            (VK_NEXT, _) => { let y = self.to + self.view.h * 0.85; self.scroll_to(y); }
            (VK_HOME, _) => self.scroll_to(0.0), (VK_END, _) => self.scroll_to(1e9),
            (VK_SPACE | VK_RETURN, _) => if let (true, Some(f)) = (self.keys, self.focus) {
                if let Id::Skin(n) = f { if k == VK_RETURN && settings::skins().contains(&n) { self.whose(n); return vec![]; } }
                return self.act(f);
            },
            _ => {}
        }
        vec![]
    }
}

unsafe fn run(h: HWND, v: Option<Vec<Do>>) {
    for d in v.unwrap_or_default() {
        match d {
            Do::Close => { let _ = DestroyWindow(h); return; }
            Do::Leave => leave_edit(),
            Do::Edit => {
                let Some((e, q, s, k)) = with(|p| p.place(Id::Repo).map(|q| { p.editing = true; p.mark(Some(Id::Repo)); (p.edit, q, p.repo.clone(), p.cv.k) })).flatten() else { continue };
                let f = |v: f32| (v * k).round() as i32;
                let mut m = TEXTMETRICW::default();
                let dc = GetDC(e);
                let old = SelectObject(dc, FIELD.get().3);
                let _ = GetTextMetricsW(dc, &mut m);
                SelectObject(dc, old);
                ReleaseDC(e, dc);
                let _ = SetWindowTextW(e, &HSTRING::from(s));
                let _ = SetWindowPos(e, None, f(q.x + 12.0), f(q.cy()) - m.tmHeight / 2, f(q.w - 24.0), m.tmHeight, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                let _ = SetFocus(e);
                SendMessageW(e, EM_SETSEL, WPARAM(0), LPARAM(-1));
            }
        }
    }
    with(|p| p.flush());
}
/// Закончить ввод репозитория: прочитать, спрятать поле.
unsafe fn leave_edit() {
    let Some(e) = with(|p| (p.editing).then_some(p.edit)).flatten() else { return };
    let mut b = [0u16; 300];
    let n = GetWindowTextW(e, &mut b) as usize;
    with(|p| { p.editing = false; p.repo = String::from_utf16_lossy(&b[..n]); p.take_repo(); p.layout(); p.all(); p.flush(); });
    let _ = ShowWindow(e, SW_HIDE);
    if GetFocus() == e || GetFocus().is_invalid() { let _ = SetFocus(window()); }
}
unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_GETDLGCODE => return LRESULT((DLGC_WANTALLKEYS | DLGC_WANTCHARS | DLGC_WANTARROWS | DLGC_WANTTAB | DLGC_HASSETSEL) as isize),
        WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
            VK_RETURN => { leave_edit(); return LRESULT(0); }
            VK_TAB => { leave_edit(); let back = GetKeyState(VK_SHIFT.0 as i32) < 0; with(|p| { p.focus = Some(Id::Repo); p.tab(back); p.flush(); }); return LRESULT(0); }
            VK_ESCAPE => { with(|p| SetWindowTextW(p.edit, &HSTRING::from(p.repo.as_str()))); leave_edit(); return LRESULT(0); }
            _ => {}
        },
        WM_CHAR if matches!(wp.0, 9 | 13 | 27) => return LRESULT(0),
        _ => {}
    }
    let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(OLD.get()), h, msg, wp, l);
    if msg == WM_KILLFOCUS { leave_edit(); }
    r
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    let at = || { let k = GetDpiForWindow(h).max(48) as f32 / 96.0; ((l.0 & 0xffff) as i16 as f32 / k, (l.0 >> 16 & 0xffff) as i16 as f32 / k) };
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let q = ps.rcPaint;
            with(|p| p.show(dc, [q.left, q.top, q.right, q.bottom]));
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => { with(|p| { p.resize(); p.flush(); }); LRESULT(0) }
        WM_GETMINMAXINFO => {
            let i = &mut *(l.0 as *mut MINMAXINFO);
            let k = GetDpiForWindow(h).max(48) as i32;
            i.ptMinTrackSize = POINT { x: 840 * k / 96, y: 420 * k / 96 };
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let q = &*(l.0 as *const RECT);
            let _ = SetWindowPos(h, None, q.left, q.top, q.right - q.left, q.bottom - q.top, SWP_NOZORDER | SWP_NOACTIVATE);
            leave_edit();
            if let Some((th, k)) = with(|p| { p.resize(); p.flush(); (p.th, p.cv.k) }) { dress(h, th, k); }
            LRESULT(0)
        }
        WM_TIMER => { with(|p| if wp.0 == 2 { p.step() } else if !IsIconic(h).as_bool() { p.check(); p.flush(); }); LRESULT(0) }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => {
            let still = !moves();
            with(|p| { p.still = still; p.screens = super::monitor_names(); p.retheme(); p.layout(); p.all(); p.flush(); });
            DefWindowProcW(h, msg, wp, l)
        }
        WM_APP => { if let Some((th, k)) = with(|p| (p.th, p.cv.k)) { dress(h, th, k); } LRESULT(0) }
        WM_ACTIVATE => {
            let on = wp.0 & 0xffff != 0;
            with(|p| { p.active = on; if !on && p.menu.is_some() { p.close_menu(); } p.all(); p.flush(); });
            DefWindowProcW(h, msg, wp, l)
        }
        WM_MOUSEMOVE => {
            let (x, y) = at();
            let track = with(|p| { p.point(x, y); p.drag(x); p.flush(); !std::mem::replace(&mut p.tracking, true) });
            if track == Some(true) { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); }
            LRESULT(0)
        }
        WM_MOUSELEAVE => { with(|p| { p.tracking = false; p.point(-1.0, -1.0); p.flush(); }); LRESULT(0) }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => { let (x, y) = at(); SetCapture(h); let v = with(|p| p.down(x, y)); run(h, v); LRESULT(0) }
        WM_LBUTTONUP => { let (x, y) = at(); let v = with(|p| p.up(x, y)); let _ = ReleaseCapture(); run(h, v); LRESULT(0) }
        WM_CAPTURECHANGED => { with(|p| if let Some(id) = p.press.take() { if let Id::Slider(_) = id { settings::save(); } p.mark(Some(id)); p.flush(); }); LRESULT(0) }
        WM_MOUSEWHEEL => { let d = (wp.0 >> 16) as i16 as f32 / 120.0; with(|p| if p.menu.is_none() { let y = p.to - d * 96.0; p.scroll_to(y); }); LRESULT(0) }
        WM_GETDLGCODE => LRESULT((DLGC_WANTALLKEYS | DLGC_WANTCHARS | DLGC_WANTARROWS | DLGC_WANTTAB) as isize),
        WM_KEYDOWN => {
            let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
            let v = with(|p| p.key(VIRTUAL_KEY(wp.0 as u16), down(VK_SHIFT), down(VK_CONTROL)));
            run(h, v);
            LRESULT(0)
        }
        WM_COMMAND => { if wp.0 & 0xffff == 2 && l.0 == 0 { let _ = DestroyWindow(h); } LRESULT(0) }
        WM_CTLCOLOREDIT => {
            let f = FIELD.get();
            let dc = HDC(wp.0 as _);
            SetBkColor(dc, COLORREF(f.0));
            SetTextColor(dc, COLORREF(f.1));
            LRESULT(f.2 .0 as isize)
        }
        WM_DESTROY => {
            leave_edit();
            with(|p| p.take_repo());
            settings::save();
            WIN.set(HWND::default()); SHOWN.store(0, Relaxed);
            if let Some(mut p) = UI.with(|u| u.borrow_mut().take()) { p.gal.rest(); GAL.set(p.gal); }
            text::drop_all();
            let f = FIELD.replace(Default::default());
            let _ = DeleteObject(f.2);
            let _ = DeleteObject(f.3);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, l),
    }
}
