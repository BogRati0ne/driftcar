//! Окно настроек с ползунками. Всё применяется сразу, пока двигаешь.
use super::settings::{self, SET, SILENT, SLIDERS};
use driftcar::{race::ROADS, world::PLANS};
use std::cell::RefCell;
use std::sync::atomic::Ordering::Relaxed;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_TOP: usize = 200;
const ID_FOLLOW: usize = 201;
const ID_RESET: usize = 202;
const ID_POP: usize = 203;
const ID_PLAN: usize = 204;
const ID_SCREEN: usize = 209;
const HINT: &str = "Отметь одну или несколько, машины разберут их по номерам. Цвет неона для выбранной внизу.";
const ID_SOURCE: usize = 210;
const ID_LAMPS: usize = 211;
const ID_DRIVE: usize = 212;
const ID_RACE: usize = 213;
const ID_RACE_ME: usize = 214;
const ID_ROAD: usize = 215;
const ID_AUTO: usize = 206;
const ID_CHECK: usize = 207;
const ID_REPO: usize = 208;
// сообщения трекбара (WM_USER + n)
const GETPOS: u32 = 0x400;
const SETPOS: u32 = 0x405;
const SETRANGE: u32 = 0x406;
const SETPAGE: u32 = 0x415;
const SETLINE: u32 = 0x417;

#[derive(Default)]
struct Ui { win: HWND, fresh: HWND, source: HWND, routes: HWND, ids: Vec<usize>, bars: Vec<HWND>, vals: Vec<HWND>, top: HWND, lamps: HWND, race: HWND, road: HWND, follow: HWND, plan: HWND, screen: HWND, status: HWND, tab: HWND, pages: Vec<(HWND, usize)>, auto: HWND, repo: HWND, upd: HWND, fonts: Vec<HFONT> }
thread_local! { static UI: RefCell<Ui> = RefCell::new(Ui::default()); }

pub fn window() -> HWND { UI.with(|u| u.try_borrow().map(|u| u.win).unwrap_or_default()) }

unsafe fn text(h: HWND, s: &str) { let _ = SetWindowTextW(h, &HSTRING::from(s)); }
fn shown(i: usize, v: u32) -> String { if v == 0 { "нет".into() } else { format!("{v}{}", SLIDERS[i].unit) } }

/// page: 0 режимы, 1 настройки, 2 скины, 3 обновления, 4 дрифт-гонка
pub unsafe fn open(page: usize) {
    let old = window();
    if !old.is_invalid() { show(page); let _ = ShowWindow(old, SW_RESTORE); let _ = SetForegroundWindow(old); return; }
    let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
    let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES | ICC_TAB_CLASSES });
    let cls = w!("DriftCarPanel");
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: cls, hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as _),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), hIcon: LoadIconW(hi, PCWSTR(1 as _)).unwrap_or_default(), ..Default::default()
    });
    let dpi = GetDpiForSystem() as i32;
    let px = |v: i32| v * dpi / 96;
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut r = RECT { left: 0, top: 0, right: px(700), bottom: px(520) };
    let _ = AdjustWindowRectEx(&mut r, style, false, WINDOW_EX_STYLE(0));
    let mut wa = RECT::default();
    let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let Ok(win) = CreateWindowExW(WINDOW_EX_STYLE(0), cls, w!("Настройки машинки"), style,
        wa.left + (wa.right - wa.left - ww) / 2, (wa.top + (wa.bottom - wa.top - wh) / 2).max(wa.top), ww, wh, None, None, hi, None) else { return };

    let font = |size: i32, weight: i32| CreateFontW(-px(size), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET.0 as u32, 0, 0, CLEARTYPE_QUALITY.0 as u32, 0, w!("Segoe UI"));
    let (body, bold) = (font(13, 400), font(14, 600));
    let (page_now, pages) = (std::cell::Cell::new(9usize), RefCell::new(vec![]));
    let add = |c: PCWSTR, s: &str, st: u32, x: i32, y: i32, w: i32, h: i32, id: usize, f: HFONT| -> HWND {
        let v = CreateWindowExW(WINDOW_EX_STYLE(0), c, &HSTRING::from(s), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(st), px(x), px(y), px(w), px(h), win, HMENU(id as _), hi, None).unwrap_or_default();
        SendMessageW(v, WM_SETFONT, WPARAM(f.0 as usize), LPARAM(1));
        pages.borrow_mut().push((v, page_now.get()));
        v
    };
    let (stat, btn, tab) = (w!("STATIC"), w!("BUTTON"), WS_TABSTOP.0);
    let mut ui = Ui { win, fonts: vec![body, bold], ..Default::default() };
    ui.tab = add(w!("SysTabControl32"), "", tab, 12, 8, 676, 27, 300, body);
    for (i, t) in ["Режимы", "Настройки", "Скины", "Обновления", "Дрифт-гонка"].iter().enumerate() {
        let mut t: Vec<u16> = t.encode_utf16().chain([0]).collect();
        let it = TCITEMW { mask: TCIF_TEXT, pszText: windows::core::PWSTR(t.as_mut_ptr()), ..Default::default() };
        SendMessageW(ui.tab, TCM_INSERTITEMW, WPARAM(i), LPARAM(&it as *const _ as isize));
    }

    // --- скины ---
    page_now.set(2);
    ui.fresh = add(stat, HINT, 0, 20, 46, 660, 20, 0, body);
    super::gallery::register(hi);
    add(w!("DriftCarGallery"), "", tab | WS_VSCROLL.0, 14, 68, 672, 400, 301, body);
    super::neon::register(hi);
    add(w!("DriftCarNeon"), "", tab, 14, 472, 672, 42, 303, body);

    // --- обновления ---
    page_now.set(3);
    add(stat, &format!("Версия {}", super::update::VERSION), 0, 20, 52, 400, 22, 0, bold);
    ui.auto = add(btn, "Обновляться автоматически", tab | BS_AUTOCHECKBOX as u32, 20, 84, 260, 24, ID_AUTO, body);
    add(stat, "Репозиторий на GitHub (владелец/имя или ссылка):", 0, 20, 126, 400, 20, 0, body);
    ui.repo = add(w!("EDIT"), &settings::repo(), tab | WS_BORDER.0 | ES_AUTOHSCROLL as u32, 20, 148, 420, 24, ID_REPO, body);
    add(btn, "Проверить сейчас", tab, 20, 188, 160, 30, ID_CHECK, body);
    ui.upd = add(stat, "", 0, 20, 236, 640, 44, 0, body);

    let combo = |id: usize, x: i32, y: i32, w: i32| add(w!("COMBOBOX"), "", tab | 3 | WS_VSCROLL.0, x, y, w, 260, id, body);
    let mut rows: Vec<(usize, HWND, HWND)> = vec![];
    let mut slider = |i: usize, x: i32, y: i32| {
        let s = &SLIDERS[i];
        let v = SET.vals[i].load(Relaxed);
        add(stat, s.name, 0, x, y + 5, 124, 20, 0, body);
        let b = add(w!("msctls_trackbar32"), s.name, tab | 0x10, x + 124, y, 150, 28, 100 + i, body); // 0x10 = без делений
        SendMessageW(b, SETRANGE, WPARAM(1), LPARAM((s.min | s.max << 16) as isize));
        let few = s.max < 20;
        SendMessageW(b, SETLINE, WPARAM(0), LPARAM(if few { 1 } else { 5 }));
        SendMessageW(b, SETPAGE, WPARAM(0), LPARAM(if few { 1 } else { 20 }));
        SendMessageW(b, SETPOS, WPARAM(1), LPARAM(v as isize));
        rows.push((i, b, add(stat, &shown(i, v), 0, x + 278, y + 5, 44, 20, 0, body)));
    };

    // --- режимы ---
    page_now.set(0);
    add(stat, "Под что катаются", 0, 20, 46, 250, 22, 0, bold);
    ui.source = combo(ID_SOURCE, 20, 72, 290);
    for p in settings::SOURCES { SendMessageW(ui.source, 0x143, WPARAM(0), LPARAM(HSTRING::from(p).as_ptr() as isize)); }
    ui.status = add(stat, "", 0, 325, 68, 355, 40, 0, body);
    add(stat, "Маршрут", 0, 20, 116, 250, 22, 0, bold);
    super::routes::register(hi);
    ui.routes = add(w!("DriftCarRoutes"), "", tab, 14, 142, 672, 200, 302, body);
    add(stat, "Компания", 0, 20, 358, 250, 22, 0, bold);
    slider(settings::CARS, 20, 384);
    slider(settings::DIST, 20, 418);
    add(stat, "Как катаются вместе", 0, 365, 358, 250, 22, 0, bold);
    ui.plan = combo(ID_PLAN, 365, 386, 290);
    for p in PLANS { SendMessageW(ui.plan, 0x143, WPARAM(0), LPARAM(HSTRING::from(p.0).as_ptr() as isize)); }
    add(stat, "Экраны", 0, 365, 424, 60, 20, 0, body);
    ui.screen = combo(ID_SCREEN, 425, 420, 230);
    ui.follow = add(btn, "Ехать за курсором", tab | BS_AUTOCHECKBOX as u32, 20, 466, 150, 24, ID_FOLLOW, body);
    ui.lamps = add(btn, "Фары (ночной режим)", tab | BS_AUTOCHECKBOX as u32, 180, 466, 170, 24, ID_LAMPS, body);
    ui.top = add(btn, "Поверх всех окон", tab | BS_AUTOCHECKBOX as u32, 365, 466, 145, 24, ID_TOP, body);
    add(btn, "Порулить самому", tab, 520, 463, 160, 30, ID_DRIVE, body);

    // --- настройки ---
    page_now.set(1);
    let cols: [(i32, &[(&str, std::ops::Range<usize>)]); 2] = [(20, &[("Езда", 0..6)]), (365, &[("Дым", 6..9), ("Выхлоп", 9..11)])];
    for (x, groups) in cols {
        let mut y = 46;
        for (title, range) in groups {
            add(stat, title, 0, x, y, 200, 22, 0, bold);
            y += 26;
            for i in range.clone() { slider(i, x, y); y += 34; }
            y += 10;
        }
    }
    add(btn, "Пробный выстрел", tab, 20, 312, 150, 30, ID_POP, body);
    add(btn, "Сбросить всё", tab, 182, 312, 128, 30, ID_RESET, body);
    add(stat, "За рулём", 0, 20, 366, 200, 22, 0, bold);
    add(btn, "Порулить самому", tab, 20, 394, 150, 30, ID_DRIVE, body);
    add(stat, "или Ctrl+Alt+D. Щёлкни в другое окно, и машина снова поедет сама.", 0, 182, 400, 500, 20, 0, body);
    add(stat, "W A S D или стрелки: езда      Пробел: ручник      F: выстрел", 0, 20, 436, 640, 20, 0, body);
    add(stat, "L: фары      Tab: другая машина      Esc: отпустить руль", 0, 20, 458, 640, 20, 0, body);

    // --- дрифт-гонка ---
    page_now.set(4);
    add(stat, "Бесконечная дорога прямо по рабочему столу", 0, 20, 46, 500, 22, 0, bold);
    add(stat, "Машина держится на месте, а дорога выезжает ей навстречу из-за края экрана.", 0, 20, 72, 650, 20, 0, body);
    ui.race = add(btn, "Включить дрифт-гонку", tab | BS_AUTOCHECKBOX as u32, 20, 106, 220, 24, ID_RACE, body);
    add(btn, "Порулить в гонке", tab, 20, 142, 170, 30, ID_RACE_ME, body);
    add(stat, "Без руля все машины едут сами.", 0, 204, 148, 440, 20, 0, body);
    slider(settings::ROAD, 20, 190);
    add(stat, "Дорога", 0, 365, 195, 60, 20, 0, body);
    ui.road = combo(ID_ROAD, 425, 191, 230);
    for p in ROADS { SendMessageW(ui.road, 0x143, WPARAM(0), LPARAM(HSTRING::from(p).as_ptr() as isize)); }
    add(stat, "Клавиши", 0, 20, 238, 200, 22, 0, bold);
    add(stat, "W A S D или стрелки: езда      Пробел: ручник      F: выстрел", 0, 20, 264, 640, 20, 0, body);
    add(stat, "Tab: пересесть в другую машину      Esc: отпустить руль      Ctrl+Alt+D: снова за руль", 0, 20, 286, 640, 20, 0, body);
    add(stat, "Число машин во вкладке «Режимы», скорость и угол заноса в «Настройках».", 0, 20, 324, 650, 20, 0, body);
    for (i, b, v) in rows { ui.ids.push(i); ui.bars.push(b); ui.vals.push(v); }
    ui.pages = pages.into_inner();
    UI.with(|u| *u.borrow_mut() = ui);
    show(page);
    sync();
    status();
    SetTimer(win, 1, 250, None);
    let _ = ShowWindow(win, SW_SHOW);
    let _ = SetForegroundWindow(win);
}

/// Переключить вкладку.
unsafe fn show(page: usize) {
    if page == 2 { super::update::look_for_skins(); }
    let (tab, pages) = UI.with(|u| u.try_borrow().map(|u| (u.tab, u.pages.clone())).unwrap_or_default());
    SendMessageW(tab, TCM_SETCURSEL, WPARAM(page), LPARAM(0));
    for (h, p) in pages { if p != 9 { let _ = ShowWindow(h, if p == page { SW_SHOW } else { SW_HIDE }); } }
}

/// Запомнить репозиторий из поля ввода.
unsafe fn take_repo() {
    let h = UI.with(|u| u.try_borrow().map(|u| u.repo).unwrap_or_default());
    if h.is_invalid() { return; }
    let mut b = [0u16; 300];
    let n = GetWindowTextW(h, &mut b) as usize;
    if let Some(r) = super::update::clean_repo(&String::from_utf16_lossy(&b[..n])) {
        if r != settings::repo() { *SET.repo.lock().unwrap() = r; settings::save(); }
    }
}

/// Список экранов: мониторы могли подключить или отключить.
unsafe fn fill_screens() {
    let h = UI.with(|u| u.try_borrow().map(|u| u.screen).unwrap_or_default());
    if h.is_invalid() { return; }
    let on = SET.screen.lock().unwrap().clone();
    let list = super::monitor_names();
    SendMessageW(h, 0x14B, WPARAM(0), LPARAM(0)); // очистить
    SendMessageW(h, 0x143, WPARAM(0), LPARAM(w!("Все экраны").as_ptr() as isize));
    for (_, n) in &list { SendMessageW(h, 0x143, WPARAM(0), LPARAM(HSTRING::from(n.as_str()).as_ptr() as isize)); }
    SendMessageW(h, 0x14E, WPARAM(list.iter().position(|s| s.0 == on).map_or(0, |i| i + 1)), LPARAM(0));
}

/// Галочки могли поменять из меню трея.
pub unsafe fn sync() {
    let Some((top, follow, auto, plan, bars)) = UI.with(|u| u.try_borrow().ok().map(|u| (u.top, u.follow, u.auto, u.plan, u.ids.iter().copied().zip(u.bars.iter().copied().zip(u.vals.iter().copied())).collect::<Vec<_>>()))) else { return };
    if top.is_invalid() { return; }
    SendMessageW(top, BM_SETCHECK, WPARAM(SET.on_top.load(Relaxed) as usize), LPARAM(0));
    SendMessageW(follow, BM_SETCHECK, WPARAM(SET.follow.load(Relaxed) as usize), LPARAM(0));
    SendMessageW(auto, BM_SETCHECK, WPARAM(SET.auto_update.load(Relaxed) as usize), LPARAM(0));
    fill_screens();
    let (source, routes, lamps) = UI.with(|u| u.try_borrow().map(|u| (u.source, u.routes, u.lamps)).unwrap_or_default());
    SendMessageW(lamps, BM_SETCHECK, WPARAM(SET.lamps.load(Relaxed) as usize), LPARAM(0));
    let (race, road) = UI.with(|u| u.try_borrow().map(|u| (u.race, u.road)).unwrap_or_default());
    SendMessageW(road, 0x14E, WPARAM(SET.road.load(Relaxed)), LPARAM(0));
    SendMessageW(race, BM_SETCHECK, WPARAM(SET.race.load(Relaxed) as usize), LPARAM(0));
    SendMessageW(source, 0x14E, WPARAM(SET.source.load(Relaxed)), LPARAM(0));
    let _ = InvalidateRect(routes, None, false);
    SendMessageW(plan, 0x14E, WPARAM(SET.plan.load(Relaxed)), LPARAM(0));
    for (i, (b, t)) in bars { let v = SET.vals[i].load(Relaxed); SendMessageW(b, SETPOS, WPARAM(1), LPARAM(v as isize)); text(t, &shown(i, v)); }
}

unsafe fn status() {
    // фары могли переключить с руля
    let lamps = UI.with(|u| u.try_borrow().map(|u| u.lamps).unwrap_or_default());
    if !lamps.is_invalid() { SendMessageW(lamps, BM_SETCHECK, WPARAM(SET.lamps.load(Relaxed) as usize), LPARAM(0)); }
    let follow = SET.follow.load(Relaxed);
    let tail = if follow { " Включено «Ехать за курсором», маршрут отдыхает." } else { "" };
    let s = match (SET.source.load(Relaxed), SET.heard.load(Relaxed), SET.trouble.load(Relaxed)) {
        (settings::NOTHING, ..) => format!("Едут всегда, звук не нужен.{tail}"),
        (settings::MIC, _, 1) => "Windows не даёт доступ к микрофону. Разреши его: Параметры, Конфиденциальность, Микрофон.".into(),
        (settings::MIC, _, 2) => "Микрофон не найден.".into(),
        (settings::MIC, SILENT, _) => format!("Микрофон: тихо. Включи музыку, пой или хлопай.{tail}"),
        (settings::MIC, v, _) => format!("Микрофон: слышу, накал {v}%.{tail}"),
        (_, SILENT, _) => "Музыка: не слышу. Чтобы ехали и в тишине, выбери «Без звука».".into(),
        (_, v, _) => format!("Музыка: слышу, накал {v}%.{tail}"),
    };
    let (h, upd, fresh) = UI.with(|u| u.try_borrow().map(|u| (u.status, u.upd, u.fresh)).unwrap_or_default());
    let mut new = super::update::fresh_skins();
    if new.chars().count() > 80 { new = new.chars().take(78).collect::<String>() + "…"; }
    let hint = if new.is_empty() { HINT.to_string() } else { format!("Новые машины: {new}") };
    for (h, s) in [(h, s), (upd, super::update::status()), (fresh, hint)] {
        if h.is_invalid() { return; }
        let mut b = [0u16; 256];
        let n = GetWindowTextW(h, &mut b) as usize;
        if String::from_utf16_lossy(&b[..n]) != s { text(h, &s); }
    }
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_HSCROLL => {
            let bar = HWND(l.0 as _);
            let hit = UI.with(|u| u.try_borrow().ok().and_then(|u| u.bars.iter().position(|b| *b == bar).map(|i| (u.ids[i], u.vals[i]))));
            if let Some((i, lab)) = hit {
                let mut v = SendMessageW(bar, GETPOS, WPARAM(0), LPARAM(0)).0 as u32;
                if SLIDERS[i].max > 20 && v.abs_diff(100) <= 3 { v = 100; } // около середины прилипает к исходному значению
                settings::put(i, v);
                text(lab, &shown(i, v));
                if wp.0 & 0xffff == 8 { settings::save(); } // отпустили
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wp.0 & 0xffff {
                ID_TOP => { SET.on_top.fetch_xor(true, Relaxed); settings::save(); sync(); }
                ID_FOLLOW => { SET.follow.fetch_xor(true, Relaxed); settings::save(); sync(); status(); }
                ID_LAMPS => { SET.lamps.fetch_xor(true, Relaxed); settings::save(); sync(); }
                ID_RACE => { SET.race.fetch_xor(true, Relaxed); settings::save(); sync(); }
                ID_RACE_ME => { // окно убираем, чтобы не закрывало дорогу
                    SET.race.store(true, Relaxed); settings::save(); sync();
                    let _ = ShowWindow(h, SW_MINIMIZE);
                    SET.drive.store(true, Relaxed);
                }
                ID_DRIVE => SET.drive.store(true, Relaxed),
                ID_AUTO => { SET.auto_update.fetch_xor(true, Relaxed); settings::save(); sync(); }
                ID_CHECK => { take_repo(); super::update::check_now(); status(); }
                ID_SCREEN if wp.0 >> 16 & 0xffff == 7 => fill_screens(), // раскрывают список
                ID_SCREEN if wp.0 >> 16 & 0xffff == 1 => {
                    let k = SendMessageW(HWND(l.0 as _), 0x147, WPARAM(0), LPARAM(0)).0;
                    let id = if k > 0 { super::monitor_names().get(k as usize - 1).map(|s| s.0.clone()).unwrap_or_default() } else { String::new() };
                    *SET.screen.lock().unwrap() = id;
                    settings::save();
                }
                ID_SOURCE if wp.0 >> 16 & 0xffff == 1 => {
                    let k = SendMessageW(HWND(l.0 as _), 0x147, WPARAM(0), LPARAM(0)).0;
                    if k >= 0 { SET.source.store((k as usize).min(2), Relaxed); settings::save(); status(); }
                }
                ID_PLAN if wp.0 >> 16 & 0xffff == 1 => {
                    let k = SendMessageW(HWND(l.0 as _), 0x147, WPARAM(0), LPARAM(0)).0;
                    if k >= 0 { SET.plan.store((k as usize).min(PLANS.len() - 1), Relaxed); settings::save(); }
                }
                ID_ROAD if wp.0 >> 16 & 0xffff == 1 => {
                    let k = SendMessageW(HWND(l.0 as _), 0x147, WPARAM(0), LPARAM(0)).0;
                    if k >= 0 { SET.road.store((k as usize).min(ROADS.len() - 1), Relaxed); settings::save(); }
                }
                ID_POP => SET.test_pop.store(true, Relaxed),
                ID_RESET => {
                    for (i, s) in SLIDERS.iter().enumerate() { settings::put(i, s.def); }
                    settings::save();
                    sync();
                }
                2 => { let _ = DestroyWindow(h); } // Esc
                _ => {}
            }
            LRESULT(0)
        }
        WM_NOTIFY => {
            let n = &*(l.0 as *const NMHDR);
            if n.code == TCN_SELCHANGE { show(SendMessageW(n.hwndFrom, TCM_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize); }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize),
        WM_TIMER => { status(); LRESULT(0) }
        WM_DESTROY => {
            take_repo();
            settings::save();
            let u = UI.with(|u| std::mem::take(&mut *u.borrow_mut()));
            for f in u.fonts { let _ = DeleteObject(f); }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, msg, wp, l),
    }
}
