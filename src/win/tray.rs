//! Значок в трее и меню. Живёт в своём потоке, чтобы машинка не замирала при открытом меню.
use super::panel;
use super::settings::{self, SET};
use driftcar::{race::ROADS, route::ROUTES, skins::Art, world::PLANS};
use std::sync::atomic::Ordering::Relaxed;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
static TASKBAR_MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

pub fn spawn() {
    std::thread::spawn(|| unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let cls = w!("DriftCarTray");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: cls, ..Default::default() });
        TASKBAR_MSG.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, cls, w!("DriftCar"), WS_POPUP, 0, 0, 0, 0, None, None, hi, None) else { return };
        add_icon(h, true);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let p = panel::window();
            if !p.is_invalid() && IsDialogMessageW(p, &m).as_bool() { continue; }
            let _ = TranslateMessage(&m); DispatchMessageW(&m); }
    });
}

unsafe fn icon() -> HICON {
    let n = GetSystemMetrics(SM_CXSMICON).max(16) as usize * 2;
    let data = Art::icon(settings::skins().first().copied().unwrap_or(0), n);
    // CreateIconIndirect ждёт непремультиплицированный цвет
    let data: Vec<u32> = data.iter().map(|&p| { let a = p >> 24; if a == 0 { return 0; }
        let u = |s: u32| ((p >> s & 255) * 255 / a).min(255) << s; a << 24 | u(16) | u(8) | u(0) }).collect();
    let col = CreateBitmap(n as i32, n as i32, 1, 32, Some(data.as_ptr() as _));
    let mask = CreateBitmap(n as i32, n as i32, 1, 1, None);
    let ic = CreateIconIndirect(&ICONINFO { fIcon: TRUE, hbmColor: col, hbmMask: mask, ..Default::default() }).unwrap_or_default();
    let _ = DeleteObject(col); let _ = DeleteObject(mask);
    ic
}

unsafe fn nid(h: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, ..Default::default() }
}
fn put(dst: &mut [u16], s: &str) { for (d, c) in dst.iter_mut().zip(wide(s)) { *d = c; } }

unsafe fn add_icon(h: HWND, hello: bool) {
    let mut d = nid(h);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = icon();
    put(&mut d.szTip, "Машинка: клик откроет меню");
    if hello {
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_NONE;
        if std::env::args().any(|a| a == "--updated") {
            put(&mut d.szInfoTitle, "Машинка обновилась");
            put(&mut d.szInfo, &format!("Теперь версия {}.", super::update::VERSION));
        } else {
            put(&mut d.szInfoTitle, "Машинка на месте");
            put(&mut d.szInfo, "Включи музыку, и она поедет. Настройки и выход: значок в трее.");
        }
    }
    let _ = Shell_NotifyIconW(NIM_ADD, &d);
    let _ = DestroyIcon(d.hIcon);
}

/// Скин сменили: обновить значок.
pub unsafe fn refresh() {
    let Ok(h) = FindWindowW(w!("DriftCarTray"), None) else { return };
    let mut d = nid(h);
    d.uFlags = NIF_ICON; d.hIcon = icon();
    let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    let _ = DestroyIcon(d.hIcon);
}
/// Сел за руль: напомнить клавиши (один раз за запуск).
pub unsafe fn driving() {
    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if TOLD.swap(true, Relaxed) { return; }
    let Ok(h) = FindWindowW(w!("DriftCarTray"), None) else { return };
    let mut d = nid(h);
    d.uFlags = NIF_INFO; d.dwInfoFlags = NIIF_NONE;
    put(&mut d.szInfoTitle, "Ты за рулём");
    put(&mut d.szInfo, "W A S D или стрелки: езда. Пробел: ручник. F: выстрел. L: фары. Tab: другая машина. Esc: отпустить руль.");
    let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
}
/// Перед выходом, чтобы в трее не остался призрак.
pub unsafe fn remove() { if let Ok(h) = FindWindowW(w!("DriftCarTray"), None) { let _ = Shell_NotifyIconW(NIM_DELETE, &nid(h)); } }

unsafe fn menu(h: HWND) {
    let Ok(m) = CreatePopupMenu() else { return };
    let item = |m: HMENU, id: usize, on: bool, s: &str| {
        let t = wide(s);
        let _ = AppendMenuW(m, MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED }, id, PCWSTR(t.as_ptr()));
    };
    let sub = |s: &str, items: &[(usize, bool, &str)]| {
        let Ok(p) = CreatePopupMenu() else { return };
        for (id, on, s) in items { item(p, *id, *on, s); }
        let t = wide(s);
        let _ = AppendMenuW(m, MF_POPUP, p.0 as usize, PCWSTR(t.as_ptr()));
    };
    let sep = || { let _ = AppendMenuW(m, MF_SEPARATOR, 0, None); };
    item(m, 6, false, "Настройки…");
    item(m, 8, false, "Скины…");
    sep();
    item(m, 1, SET.on_top.load(Relaxed), "Поверх всех окон");
    item(m, 5, SET.follow.load(Relaxed), "Ехать за курсором");
    item(m, 11, SET.lamps.load(Relaxed), "Фары (ночной режим)");
    item(m, 12, SET.drive.load(Relaxed), "Порулить самому\tCtrl+Alt+D");
    item(m, 13, SET.race.load(Relaxed), "Дрифт-гонка");
    let road = SET.road.load(Relaxed);
    let v: Vec<_> = ROADS.iter().enumerate().map(|(i, s)| (130 + i, i == road, *s)).collect();
    if SET.race.load(Relaxed) { sub("Дорога в гонке", &v); }
    let src = SET.source.load(Relaxed);
    let v: Vec<_> = settings::SOURCES.iter().enumerate().map(|(i, s)| (100 + i, i == src, *s)).collect();
    sub("Под что катаются", &v);
    let route = SET.route.load(Relaxed);
    let v: Vec<_> = ROUTES.iter().enumerate().map(|(i, s)| (110 + i, i == route, *s)).collect();
    sub("Маршрут", &v);
    let cars = SET.vals[settings::CARS].load(Relaxed);
    sub("Сколько машин", &[(61, cars == 1, "1"), (62, cars == 2, "2"), (63, cars == 3, "3"), (64, cars == 4, "4"), (65, cars == 5, "5"), (66, cars == 6, "6")]);
    let plan = SET.plan.load(Relaxed);
    let ps: Vec<_> = PLANS.iter().enumerate().map(|(i, p)| (70 + i, i == plan, p.0)).collect();
    if cars > 1 { sub("Как катаются", &ps); }
    let screens = super::monitor_names();
    if screens.len() > 1 {
        let on = SET.screen.lock().unwrap().clone();
        let mut v = vec![(80, !screens.iter().any(|s| s.0 == on), "Все экраны")];
        v.extend(screens.iter().enumerate().map(|(i, s)| (81 + i, s.0 == on, s.1.as_str())));
        sub("Где катаются", &v);
    }
    sep();
    item(m, 3, SET.paused.load(Relaxed), "Спрятать");
    item(m, 4, settings::autostart(), "Запускать вместе с Windows");
    item(m, 10, false, "Проверить обновления");
    sep();
    item(m, 9, false, "Выход");
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    let _ = SetForegroundWindow(h);
    let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, 0, h, None).0 as usize;
    let _ = PostMessageW(h, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(m);
    match id {
        1 => { SET.on_top.fetch_xor(true, Relaxed); }
        3 => { SET.paused.fetch_xor(true, Relaxed); }
        4 => settings::set_autostart(!settings::autostart()),
        5 => { SET.follow.fetch_xor(true, Relaxed); }
        11 => { SET.lamps.fetch_xor(true, Relaxed); }
        12 => { SET.drive.fetch_xor(true, Relaxed); }
        13 => { SET.race.fetch_xor(true, Relaxed); }
        6 => panel::open(0),
        100..=109 => SET.source.store((id - 100).min(2), Relaxed),
        110..=125 => settings::set_route(id - 110),
        130..=139 => SET.road.store((id - 130).min(ROADS.len() - 1), Relaxed),
        8 => panel::open(2),
        10 => { panel::open(3); super::update::check_now(); }
        61..=66 => settings::put(settings::CARS, id as u32 - 60),
        80..=99 => *SET.screen.lock().unwrap() = if id == 80 { String::new() } else { screens.get(id - 81).map(|s| s.0.clone()).unwrap_or_default() },
        70..=79 => SET.plan.store((id - 70).min(PLANS.len() - 1), Relaxed),
        9 => { let _ = Shell_NotifyIconW(NIM_DELETE, &nid(h)); SET.quit.store(true, Relaxed); }
        _ => return,
    }
    settings::save();
    panel::sync();
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        let e = l.0 as u32 & 0xffff;
        if e == WM_LBUTTONUP || e == WM_RBUTTONUP { menu(h); }
        return LRESULT(0);
    }
    if msg == TASKBAR_MSG.load(Relaxed) && msg != 0 { add_icon(h, false); }
    DefWindowProcW(h, msg, w, l)
}
