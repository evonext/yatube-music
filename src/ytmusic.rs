//! Второй источник звука: YouTube Music. Волну и очередь строит Яндекс, а играет сайт
//! music.youtube.com внутри программы (WebView2 на Windows, WebView на Android), под входом
//! и подпиской пользователя. Сюда приходят только команды и состояние: звук страница играет сама,
//! он не перехватывается и не скачивается. Команды и поиск — в `assets/ytmusic.js`.

use crate::api::{Res, Track};
use crate::config::log;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub(crate) const HOME: &str = "https://music.youtube.com/";
/// Куда ведёт «Войти» на этой странице. Кто уже вошёл, сразу попадёт обратно на неё.
pub(crate) const SIGN_IN: &str = "https://accounts.google.com/ServiceLogin?ltmpl=music&service=youtube&uilel=3&passive=true&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26app%3Ddesktop%26next%3Dhttps%253A%252F%252Fmusic.youtube.com%252F";
/// Сколько ждать первую загрузку страницы.
const PAGE_LOAD: Duration = Duration::from_secs(25);

#[derive(Clone, Debug)]
pub struct State {
    ready: bool,
    since: Instant,
    pub id: String,
    /// 0 пауза, 1 играет, 2 буферизация, 3 трек кончился.
    pub kind: i64,
    pub duration: f32,
    /// Чем играет: «Opus 146 кбит/с, 1080p».
    pub quality: String,
    /// Идёт реклама (без подписки).
    pub ad: bool,
    pos: f32,
    at: Instant,
}

impl State {
    /// Позиция сейчас: между обновлениями время идёт само.
    pub fn pos(&self) -> f32 {
        let run = if self.kind == 1 { self.at.elapsed().as_secs_f32().min(3.0) } else { 0.0 };
        let p = self.pos + run;
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }

    /// Страница пропала: ушла с сайта или перестала отвечать посреди трека.
    pub fn lost(&self) -> bool {
        !self.ready && self.since.elapsed() > Duration::from_secs(8) || self.kind == 1 && self.at.elapsed() > Duration::from_secs(8)
    }
}

#[derive(Deserialize)]
struct Found {
    id: String,
    title: String,
    by: String,
    seconds: f32,
    explicit: bool,
}

pub(crate) type Sink = Box<dyn Fn(Value) + Send>;

struct Inner {
    on: AtomicBool,
    /// Играть видео (клип), а не трек: в клипах цензуры часто нет.
    video: AtomicBool,
    /// Не нашлось — искать во втором виде, и только потом отдавать трек Яндексу.
    both: AtomicBool,
    /// Когда открыта страница и куда слать ей команды.
    page: Mutex<Option<(Instant, Sink)>>,
    /// Почему страницу открыть нельзя.
    broken: Mutex<Option<String>>,
    state: Mutex<State>,
    /// Команды, пришедшие до загрузки страницы.
    waiting: Mutex<Vec<Value>>,
    asked: Mutex<HashMap<u64, Sender<Res<Vec<Found>>>>>,
    /// Источник только что включили: если входа нет, показать окно.
    login: AtomicBool,
    /// Окно открыто ради входа: пока оно не закрыто, играет Яндекс.
    signing: AtomicBool,
    /// Что должна делать страница: эффекты на стыках и уровень звука для дыма.
    mix: AtomicBool,
    listen: AtomicBool,
    /// Последний уровень и когда он пришёл.
    level: Mutex<(f32, Instant)>,
    /// Трек Яндекса → id записи на YouTube. None — искали и не нашли (до перезапуска).
    found: Mutex<Option<HashMap<String, Option<String>>>>,
}

fn it() -> &'static Inner {
    static I: OnceLock<Inner> = OnceLock::new();
    I.get_or_init(|| Inner {
        on: AtomicBool::new(false),
        video: AtomicBool::new(false),
        both: AtomicBool::new(true),
        page: Mutex::default(),
        broken: Mutex::default(),
        state: Mutex::new(State { ready: false, since: Instant::now(), id: String::new(), kind: -1, duration: 0.0, quality: String::new(), ad: false, pos: 0.0, at: Instant::now() }),
        waiting: Mutex::default(),
        asked: Mutex::default(),
        login: AtomicBool::new(false),
        signing: AtomicBool::new(false),
        mix: AtomicBool::new(false),
        listen: AtomicBool::new(false),
        level: Mutex::new((0.0, Instant::now())),
        found: Mutex::default(),
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Играть через YouTube Music. Пока пользователь входит в аккаунт — ещё нет.
pub fn on() -> bool {
    it().on.load(Relaxed) && !it().signing.load(Relaxed)
}

pub fn set_on(on: bool) {
    it().on.store(on, Relaxed);
    if on {
        open_page();
    }
}

/// Что искать первым, трек или видео, и искать ли второе, если первого нет.
pub fn set_order(video: bool, both: bool) {
    it().video.store(video, Relaxed);
    it().both.store(both, Relaxed);
}

/// Переключатель источника. Возвращает, что сказать пользователю.
pub fn switch(player: &crate::player::Player, on: bool) -> &'static str {
    let login = on && ask_login();
    player.send(crate::player::Cmd::External(on));
    match (on, login) {
        (true, true) => "Войдите в YouTube Music, и трек перейдёт туда",
        (true, false) => "Играет YouTube Music, треки выбирает Яндекс",
        (false, _) => "Играет Яндекс Музыка",
    }
}

/// Эффекты на стыке треков внутри страницы: фильтр и эхо.
pub fn set_mix(on: bool) {
    if it().mix.swap(on, Relaxed) != on {
        send(json!({ "c": "mix", "v": on }));
    }
}

/// Нужен ли сейчас уровень звука от страницы (на него откликается дым).
pub fn listen(on: bool) {
    if it().listen.swap(on, Relaxed) != on {
        ask_level();
    }
}

fn ask_level() {
    send(json!({ "c": "listen", "v": it().listen.load(Relaxed), "to": crate::output::TAP.react() }));
}

/// На что откликается дым: и под свой звук, и под страницу.
pub fn set_react(react: i32) {
    crate::output::TAP.set_react(react);
    ask_level();
}

/// Последний уровень страницы, от 0 до 1. Кроме этого числа, звук оттуда не выходит.
pub fn level() -> f32 {
    let (v, at) = *lock(&it().level);
    if at.elapsed() < Duration::from_millis(500) { v } else { 0.0 }
}

/// Источник включил сам пользователь. Если он не вошёл в YouTube Music, сразу открывается окно
/// входа. Возвращает, открылось ли оно.
pub fn ask_login() -> bool {
    open_page();
    it().login.store(true, Relaxed);
    if !login_file().exists() {
        sign_in();
    }
    it().signing.load(Relaxed)
}

/// Отметка, что вход уже был: без неё пришлось бы ждать загрузки страницы.
fn login_file() -> std::path::PathBuf {
    crate::config::dir().join("ytmusic-login")
}

fn sign_in() {
    if lock(&it().page).is_none() {
        return;
    }
    it().login.store(false, Relaxed);
    it().signing.store(true, Relaxed);
    send(json!({ "c": "login" }));
}

/// Окно закрыли. Не вошли — страница играет и без входа, с рекламой.
pub(crate) fn closed() {
    if it().signing.swap(false, Relaxed) {
        let mut s = lock(&it().state);
        (s.ready, s.since) = (false, Instant::now());
        drop(s);
        send(json!({ "c": "home" }));
    }
}

/// Показать окно YouTube Music.
pub fn show() {
    open_page();
    send(json!({ "c": "show" }));
}

/// Показать в окне страницу `page` расширения из папки `folder`. Как и на время входа, играет пока
/// Яндекс, а когда окно закроют, музыка туда вернётся (см. `closed`).
#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn show_page(folder: &str, page: &str) {
    open_page();
    it().signing.store(true, Relaxed);
    on_message(r#"{"t":"state","ready":false}"#);
    send(json!({ "c": "page", "folder": folder, "page": page }));
}

/// В папке расширений что-то поменялось: пусть открытое окно догонит. Закрытое прочтёт её само.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn sync_extensions() {
    send(json!({ "c": "extensions" }));
}

pub fn state() -> State {
    lock(&it().state).clone()
}

fn open_page() {
    let mut page = lock(&it().page);
    if page.is_some() {
        return;
    }
    *lock(&it().broken) = None;
    #[cfg(all(any(windows, target_os = "android"), not(test)))]
    {
        *page = Some((Instant::now(), window::open()));
    }
    #[cfg(not(all(any(windows, target_os = "android"), not(test))))]
    {
        *page = None;
        *lock(&it().broken) = Some("YouTube Music есть только в версиях для Windows и Android".into());
    }
}

/// Окно открыть не удалось.
pub(crate) fn fail(why: String) {
    log(format!("YouTube Music: {why}"));
    *lock(&it().broken) = Some(why);
    *lock(&it().page) = None;
    it().signing.store(false, Relaxed);
}

fn send(v: Value) {
    if let Some((_, page)) = &*lock(&it().page) {
        page(v);
    }
}

/// Страница не ответила: при запуске не было сети, её увели с сайта, она упала. Открыть заново,
/// но не чаще раза в `PAGE_LOAD`.
fn reload() {
    {
        let mut s = lock(&it().state);
        if !s.ready && s.since.elapsed() < PAGE_LOAD {
            return;
        }
        (s.ready, s.since) = (false, Instant::now());
    }
    send(json!({ "c": "home" }));
}

fn command(v: Value) {
    if state().ready {
        return send(v);
    }
    // Нужны только последний трек и громкость.
    let mut w = lock(&it().waiting);
    w.retain(|x| x["c"] != v["c"]);
    w.push(v);
}

/// Сообщение от страницы.
pub(crate) fn on_message(text: &str) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    if v["t"] == "level" {
        *lock(&it().level) = (v["v"].as_f64().unwrap_or(0.0) as f32, Instant::now());
        return;
    }
    if v["t"] == "found" {
        let Some(tx) = v["n"].as_u64().and_then(|n| lock(&it().asked).remove(&n)) else { return };
        let _ = tx.send(match v["error"].as_str() {
            Some(e) => Err(format!("поиск YouTube Music: {e}")),
            None => serde_json::from_value(v["items"].clone()).map_err(|e| e.to_string()),
        });
        return;
    }
    let num = |k: &str| v[k].as_f64().unwrap_or(0.0) as f32;
    let ready = v["ready"] == true;
    let woke;
    {
        let mut s = lock(&it().state);
        woke = ready && !s.ready;
        if s.ready != ready {
            s.ready = ready;
            s.since = Instant::now();
        }
        s.id = v["id"].as_str().unwrap_or_default().to_string();
        s.kind = v["kind"].as_i64().unwrap_or(-1);
        s.ad = v["ad"] == true;
        s.quality = v["quality"].as_str().unwrap_or_default().to_string();
        (s.pos, s.duration, s.at) = (num("pos"), num("duration"), Instant::now());
    }
    if !ready {
        return;
    }
    if woke {
        // Страница загрузилась заново и настроек не помнит.
        send(json!({ "c": "mix", "v": it().mix.load(Relaxed) }));
        ask_level();
    }
    for c in std::mem::take(&mut *lock(&it().waiting)) {
        send(c);
    }
    let login = v["login"] == true;
    // Отметку на диске трогаем, только когда вход изменился.
    static KNOWN: Mutex<Option<bool>> = Mutex::new(None);
    if lock(&KNOWN).replace(login) != Some(login) {
        let _ = if login { std::fs::write(login_file(), b"") } else { std::fs::remove_file(login_file()) };
    }
    if login {
        it().login.store(false, Relaxed);
        if it().signing.swap(false, Relaxed) {
            send(json!({ "c": "hide" }));
        }
    } else if it().login.swap(false, Relaxed) {
        sign_in();
    }
}

/// Включить видео с секунды `at`.
pub fn play_video(id: &str, at: f32) {
    command(json!({ "c": "open", "id": id, "at": at }));
}

pub fn play() {
    command(json!({ "c": "play" }));
}

pub fn pause() {
    lock(&it().waiting).clear();
    if state().ready {
        send(json!({ "c": "pause" }));
    }
}

pub fn seek(sec: f32) {
    {
        let mut s = lock(&it().state);
        (s.pos, s.at) = (sec, Instant::now());
    }
    command(json!({ "c": "seek", "v": sec }));
}

/// `v` от 0 до 1.
pub fn volume(v: f32) {
    command(json!({ "c": "volume", "v": (v * 100.0).round() }));
}

// ---------- поиск ----------

fn cache_file() -> std::path::PathBuf {
    crate::config::dir().join("ytmusic.json")
}

fn cached(id: &str) -> Option<Option<String>> {
    let mut found = lock(&it().found);
    let map = found.get_or_insert_with(|| {
        let saved: HashMap<String, String> =
            std::fs::read_to_string(cache_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        saved.into_iter().map(|(k, v)| (k, Some(v))).collect()
    });
    map.get(id).cloned()
}

fn remember(id: &str, video: Option<String>) {
    let mut found = lock(&it().found);
    let Some(map) = found.as_mut() else { return };
    map.insert(id.to_string(), video);
    let good: HashMap<&String, &String> = map.iter().filter_map(|(k, v)| Some((k, v.as_ref()?))).collect();
    let _ = std::fs::write(cache_file(), serde_json::to_string(&good).unwrap_or_default());
}

/// Запись не включилась (удалили, закрыли в стране): до перезапуска её не предлагать.
pub fn reject(video: &str) {
    for v in lock(&it().found).iter_mut().flat_map(|m| m.values_mut()) {
        if v.as_deref() == Some(video) {
            *v = None;
        }
    }
}

/// Насколько запись похожа на трек; None — это другая запись.
fn score(t: &Track, f: &Found) -> Option<f32> {
    use crate::uncensor::norm;
    let diff = (f.seconds - t.duration_ms as f32 / 1000.0).abs();
    let want = norm(&t.title);
    let (got, by) = (norm(&f.title), norm(&f.by));
    if diff > 6.0 || want.is_empty() || !got.contains(&want) {
        return None;
    }
    let artist = t.artist_list.iter().map(|a| norm(&a.name)).any(|a| !a.is_empty() && (by.contains(&a) || got.contains(&a)));
    // «Скриптонит» там бывает и «Skriptonit»: то же название и та же длина до секунды — та же запись.
    if !artist && (got != want || diff > 1.5) {
        return None;
    }
    // Концерт, ремикс и караоке — другие записи, если этого слова нет у самого трека.
    let (own, low) = (format!("{} {}", t.title, t.version).to_lowercase(), f.title.to_lowercase());
    let other = ["live", "remix", "cover", "karaoke", "clean", "караоке", "ремикс", "кавер", "speed up", "sped up", "slowed", "nightcore"];
    if other.iter().any(|w| low.contains(w) && !own.contains(w)) {
        return None;
    }
    // Из двух изданий лучше то, что с пометкой E: в нём ничего не вырезано.
    Some(if artist { 10.0 } else { 0.0 } + if got == want { 2.0 } else { 0.0 } + if f.explicit { 3.0 } else { 0.0 } - diff)
}

/// Насколько видео похоже на трек. У клипа с канала артиста бывает вступление, поэтому длина
/// может отличаться сильно; чужая загрузка годится, только если длина та же.
fn score_video(t: &Track, f: &Found) -> Option<f32> {
    use crate::uncensor::norm;
    let diff = (f.seconds - t.duration_ms as f32 / 1000.0).abs();
    let (want, got) = (norm(&t.title), norm(&f.title));
    let channel = norm(f.by.split('•').next().unwrap_or_default());
    let named = |s: &str| t.artist_list.iter().map(|a| norm(&a.name)).any(|a| !a.is_empty() && s.contains(&a));
    let own_channel = named(&channel);
    if want.is_empty() || !got.contains(&want) || !(own_channel || named(&got)) || diff > if own_channel { 60.0 } else { 4.0 } {
        return None;
    }
    let (own, low) = (format!("{} {}", t.title, t.version).to_lowercase(), f.title.to_lowercase());
    let other = [
        "live", "remix", "cover", "karaoke", "clean", "караоке", "ремикс", "кавер", "speed up", "sped up", "slowed", "nightcore", "mashup", "мэшап",
        "demo", "snippet", "сниппет", "teaser", "тизер", "reverb", "backwards", "назад", "прикол", "минус", "instrumental", "no words", "8d", "bass boosted",
        "reaction", "реакция", "смотрит", "концерт", " x ", " х ",
    ];
    if other.iter().any(|w| low.contains(w) && !own.contains(w)) {
        return None;
    }
    Some(if own_channel { 20.0 - diff / 10.0 } else { -diff })
}

/// Запись трека на YouTube Music в порядке из настроек. Ok(None) — там такой нет.
pub fn find(t: &Track) -> Res<Option<String>> {
    let video = it().video.load(Relaxed);
    match lookup(t, video)? {
        None if it().both.load(Relaxed) => lookup(t, !video),
        found => Ok(found),
    }
}

fn lookup(t: &Track, video: bool) -> Res<Option<String>> {
    let key = if video { format!("video:{}", t.id) } else { t.id.clone() };
    if let Some(v) = cached(&key) {
        return Ok(v);
    }
    let opened = lock(&it().page).as_ref().map(|p| p.0);
    // Страница не загрузилась за своё время — каждый следующий трек её долго не ждёт.
    let until = opened.map_or(Instant::now(), |at| at + PAGE_LOAD).max(Instant::now() + Duration::from_secs(1));
    while !state().ready {
        if let Some(why) = lock(&it().broken).clone() {
            return Err(why);
        }
        if Instant::now() >= until {
            reload();
            return Err("YouTube Music не открылся".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    static N: AtomicU64 = AtomicU64::new(1);
    let n = N.fetch_add(1, Relaxed);
    let (tx, rx) = mpsc::channel();
    lock(&it().asked).insert(n, tx);
    send(json!({ "c": "find", "n": n, "video": video, "q": format!("{} {} {}", t.artists, t.title, t.version).trim() }));
    let items = rx.recv_timeout(Duration::from_secs(10));
    lock(&it().asked).remove(&n);
    let Ok(items) = items else {
        reload();
        return Err("поиск YouTube Music не ответил".into());
    };
    let items = items?;
    let best = items.iter().filter_map(|f| Some((if video { score_video(t, f) } else { score(t, f) }?, f))).max_by(|a, b| a.0.total_cmp(&b.0));
    let id = best.map(|(_, f)| f.id.clone());
    log(format!("YouTube Music{}: {} - {} → {}", if video { ", видео" } else { "" }, t.artists, t.title, id.as_deref().unwrap_or("нет")));
    remember(&key, id.clone());
    Ok(id)
}

#[cfg(target_os = "android")]
use crate::web as window;

/// Окно со страницей: свой поток, своё сообщение-цикл. Закрытие только прячет его.
#[cfg(all(windows, not(test)))]
mod window {
    use super::*;
    use std::sync::atomic::AtomicIsize;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{BrowserExtensionRemoveCompletedHandler, ProfileAddBrowserExtensionCompletedHandler};
    use windows::core::{Interface, HSTRING, PWSTR};
    use wry::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
    use wry::{WebViewBuilderExtWindows, WebViewExtWindows};

    /// Расширения из папки `extensions` в движке окна: папка → то, что он загрузил.
    struct Extensions {
        view: ICoreWebView2,
        loaded: Rc<RefCell<HashMap<String, ICoreWebView2BrowserExtension>>>,
    }

    impl Extensions {
        /// Догрузить новые, убрать выключенные и показать страницу `(папка, страница)`, если просят.
        /// Код расширения знает только движок, поэтому адрес страницы собирается после загрузки.
        fn sync(&self, page: Option<(&str, &str)>) {
            let on: Vec<String> = crate::extensions::scan().into_iter().filter(|e| e.on).map(|e| e.folder).collect();
            let profile = unsafe { self.view.cast::<ICoreWebView2_13>().and_then(|v| v.Profile()).and_then(|p| p.cast::<ICoreWebView2Profile7>()) };
            let profile = match profile {
                Ok(p) => p,
                Err(e) => {
                    if !on.is_empty() {
                        log(format!("расширения: WebView2 старее 120 ({e})"));
                    }
                    if page.is_some() {
                        say(&self.view, "Для расширений нужен WebView2 версии 120 или новее. Обнови Microsoft Edge WebView2 Runtime.");
                    }
                    return;
                }
            };
            self.loaded.borrow_mut().retain(|folder, e| {
                on.contains(folder) || {
                    let done = BrowserExtensionRemoveCompletedHandler::create(Box::new(|_| Ok(())));
                    let gone = unsafe { e.Remove(&done) };
                    log(format!("расширение {folder} убрано: {}", gone.is_ok()));
                    false
                }
            });
            for folder in on {
                let page = page.filter(|p| p.0 == folder).map(|p| p.1.to_string());
                if let Some(e) = self.loaded.borrow().get(&folder) {
                    if let Some(page) = page {
                        visit(&self.view, e, &page);
                    }
                    continue;
                }
                let path = HSTRING::from(crate::extensions::dir().join(&folder).as_path());
                let (view, loaded, name) = (self.view.clone(), self.loaded.clone(), folder.clone());
                let done = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |res, e| {
                    match (res, e) {
                        (Ok(()), Some(e)) => {
                            log(format!("расширение {name} загружено, код {}", id(&e)));
                            if let Some(page) = page {
                                visit(&view, &e, &page);
                            }
                            loaded.borrow_mut().insert(name, e);
                        }
                        (res, _) => {
                            let why = res.err().map_or("без причины".into(), |e| e.to_string());
                            log(format!("расширение {name} не загрузилось: {why}"));
                            if page.is_some() {
                                say(&view, &format!("Движок не принял расширение «{name}»: {why}"));
                            }
                        }
                    }
                    Ok(())
                }));
                if let Err(e) = unsafe { profile.AddBrowserExtension(&path, &done) } {
                    log(format!("расширение {folder}: {e}"));
                }
            }
        }
    }

    fn id(e: &ICoreWebView2BrowserExtension) -> String {
        let mut id = PWSTR::null();
        match unsafe { e.Id(&mut id) } {
            Ok(()) => webview2_com::take_pwstr(id),
            Err(_) => String::new(),
        }
    }

    fn visit(view: &ICoreWebView2, e: &ICoreWebView2BrowserExtension, page: &str) {
        let url = format!("chrome-extension://{}/{page}", id(e));
        if let Err(e) = unsafe { view.Navigate(&HSTRING::from(&url)) } {
            log(format!("{url}: {e}"));
        }
    }

    /// Сообщение прямо в окне: пользователь смотрит туда.
    fn say(view: &ICoreWebView2, text: &str) {
        let text = text.replace('&', "&amp;").replace('<', "&lt;");
        let html = format!("<meta charset=utf-8><body style='background:#111;color:#eee;font:18px Segoe UI;padding:40px'>{text}");
        let _ = unsafe { view.NavigateToString(&HSTRING::from(html)) };
    }

    struct Parent(HWND);

    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let h = std::num::NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
            // Окно живёт до конца программы.
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(h))) })
        }
    }

    unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_CLOSE {
            unsafe { ShowWindow(h, SW_HIDE) };
            closed();
            return 0;
        }
        unsafe { DefWindowProcW(h, msg, w, l) }
    }

    pub fn open() -> Sink {
        let (tx, rx) = mpsc::channel::<Value>();
        static HWND_: AtomicIsize = AtomicIsize::new(0);
        std::thread::spawn(move || unsafe {
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let (class, title) = (wide("yamusic-rs-youtube"), wide("YouTube Music"));
            let module = GetModuleHandleW(std::ptr::null());
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(proc);
            c.hInstance = module;
            c.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
            c.lpszClassName = class.as_ptr();
            RegisterClassW(&c);
            let h = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, 1100, 760, std::ptr::null_mut(), std::ptr::null_mut(), module, std::ptr::null());
            if h.is_null() {
                return fail("окно не открылось".into());
            }
            let mut ctx = wry::WebContext::new(Some(crate::config::dir().join("youtube")));
            let view = wry::WebViewBuilder::new_with_web_context(&mut ctx)
                .with_browser_extensions_enabled(true)
                // Своя карточка в Windows и медиаклавиши уже есть у программы; скрытое окно не должно засыпать.
                .with_additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,HardwareMediaKeyHandling --autoplay-policy=no-user-gesture-required --disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows")
                .with_initialization_script(include_str!("assets/ytmusic.js"))
                .with_ipc_handler(|r| {
                    // Команды отсюда идут через очередь окна: внутри обработчика страницу не трогаем.
                    // В окне бывают и чужие страницы (вход Google): их сообщения не нужны.
                    if r.uri().host() == Some("music.youtube.com") {
                        on_message(r.body())
                    }
                })
                .build(&Parent(h));
            let view = match view {
                Ok(v) => v,
                Err(e) => {
                    DestroyWindow(h);
                    log(format!("WebView2: {e}"));
                    return fail("Для YouTube Music нужен Microsoft Edge WebView2 Runtime".into());
                }
            };
            HWND_.store(h as isize, Relaxed);
            // Сначала расширения, потом страница: иначе первую загрузку они пропустят.
            let extensions = Extensions { view: view.webview(), loaded: Default::default() };
            extensions.sync(None);
            let _ = view.load_url(HOME);
            let run = |v: Value| match v["c"].as_str() {
                Some("extensions") => extensions.sync(None),
                Some(c @ ("show" | "login" | "page")) => {
                    match (c, v["folder"].as_str(), v["page"].as_str()) {
                        ("login", ..) => drop(view.load_url(SIGN_IN)),
                        ("page", Some(folder), Some(page)) => extensions.sync(Some((folder, page))),
                        _ => {}
                    }
                    ShowWindow(h, SW_SHOWNORMAL);
                    SetForegroundWindow(h);
                }
                // Окно открыто — в нём входят в аккаунт или что-то смотрят: не сбивать.
                Some("home") if IsWindowVisible(h) == 0 => {
                    let _ = view.load_url(HOME);
                }
                Some("hide") => {
                    ShowWindow(h, SW_HIDE);
                }
                _ => {
                    if let Err(e) = view.evaluate_script(&format!("window.__ya && window.__ya({v})")) {
                        log(format!("YouTube Music: {e}"));
                    }
                }
            };
            rx.try_iter().for_each(run);
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
                if m.hwnd == h && m.message == WM_APP {
                    rx.try_iter().for_each(run);
                    continue;
                }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        });
        Box::new(move |v| {
            let _ = tx.send(v);
            let h = HWND_.load(Relaxed);
            if h != 0 {
                unsafe { PostMessageW(h as HWND, WM_APP, 0, 0) };
            }
        })
    }
}

/// Вместо страницы — `page`: получает команды; ответы шлёт в `test_message`.
#[cfg(test)]
pub fn test_setup(page: impl Fn(Value) + Send + 'static) {
    *lock(&it().found) = Some(HashMap::new());
    *lock(&it().page) = Some((Instant::now(), Box::new(page)));
    set_on(true);
}

#[cfg(test)]
pub fn test_message(v: &Value) {
    on_message(&v.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dead_video_is_not_offered_again() {
        // База общая на процесс: свои ключи, чтобы не мешать другим тестам.
        lock(&it().found).get_or_insert_with(HashMap::new).extend([("x1".into(), Some("gone".into())), ("x2".into(), Some("fine".into()))]);
        reject("gone");
        assert_eq!((cached("x1"), cached("x2")), (Some(None), Some(Some("fine".into()))));
    }

    #[test]
    fn a_reloaded_page_gets_its_settings_again() {
        let (tx, rx) = mpsc::channel();
        *lock(&it().page) = Some((Instant::now(), Box::new(move |v| drop(tx.send(v)))));
        // Отметка о входе на диске остаётся, какой была.
        let state = |ready: bool| on_message(&json!({"t": "state", "ready": ready, "login": login_file().exists()}).to_string());
        let got = |v: &Value| rx.try_iter().any(|x| x == *v);
        listen(true);
        assert!(got(&json!({"c": "listen", "v": true, "to": "bass"})));
        for _ in 0..2 {
            state(false);
            assert!(rx.try_iter().next().is_none());
            state(true);
            assert!(got(&json!({"c": "listen", "v": true, "to": "bass"})), "страница забыла, что нужен бас");
            state(true);
            assert!(rx.try_iter().next().is_none(), "повтор без перезагрузки");
        }
        on_message(r#"{"t":"level","v":0.5}"#);
        assert_eq!(level(), 0.5);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(level(), 0.0, "старый уровень");
        listen(false);
        *lock(&it().page) = None;
    }

    #[test]
    fn matching_picks_the_same_recording() {
        let track = |title: &str, by: &str, ms: u32| crate::api::parse_track(&json!({"id": 1, "title": title, "durationMs": ms, "artists": [{"id": 1, "name": by}]})).unwrap();
        let f = |title: &str, by: &str, seconds: f32, explicit: bool| Found { id: "x".into(), title: title.into(), by: by.into(), seconds, explicit };
        // Строки с живого сайта.
        let t = track("Про красивую жизнь", "БАНД'ЭРОС", 221_000);
        assert!(score(&t, &f("Про красивую жизнь", "Банд’Эрос • Коламбия Пикчерз не представляет • 3:41 • 64M plays", 221.0, false)).is_some());
        assert!(score(&t, &f("жизнь удалась", "RANDOMCHIK • 2:46", 166.0, true)).is_none());
        assert!(score(&t, &f("Про красивую жизнь (Remix)", "Банд’Эрос", 221.0, false)).is_none());
        assert!(score(&t, &f("Про красивую жизнь", "Кто-то", 225.0, false)).is_none());
        let clean = score(&t, &f("Про красивую жизнь", "Банд’Эрос", 221.0, false));
        assert!(score(&t, &f("Про красивую жизнь", "Банд’Эрос", 222.0, true)) > clean);
        let t = track("Бар «2 лесбухи»", "Jillzay", 237_000);
        assert!(score(&t, &f("Бар 2 лесбухи (feat. MAGG '98, Cheenah, Benz & Скриптонит)", "JILLZAY • Open Season • 3:58", 238.0, true)).is_some());

        let t = track("ASPHALT 8", "MACAN", 132_000);
        let clip = score_video(&t, &f("ASPHALT 8", "MACAN • 125M views • 2:16", 136.0, false));
        let copy = score_video(&t, &f("MACAN-ASPHALT 8", "HHHO • 1.1K views • 2:12", 132.0, false));
        assert!(clip > copy && copy.is_some());
        for (title, by, s) in [("MACAN – ASPHALT 8 (Slowed)", "barcode group", 132.0), ("MACAN - ASPHALT 8", "hexx", 182.0), ("Asphalt 8:Airborne OST", "BallPenguin", 132.0)] {
            assert!(score_video(&t, &f(title, by, s, false)).is_none(), "{title}");
        }
    }
}
