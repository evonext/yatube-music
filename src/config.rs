//! Настройки (config.json), папка данных приложения и лог.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

/// Секрет на диске: под DPAPI или в связке ключей, а где их нет — открытым текстом.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Kept {
    #[serde(skip_serializing_if = "Option::is_none")]
    sealed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plain: Option<String>,
}

impl Kept {
    fn new(name: &str, secret: Option<&str>) -> Kept {
        let Some(secret) = secret else { return Kept::default() };
        match crate::secret::seal(name, secret) {
            Some(s) => Kept { sealed: Some(s), plain: None },
            None => Kept { sealed: None, plain: Some(secret.to_string()) },
        }
    }

    fn open(&self) -> Option<String> {
        self.sealed.as_deref().and_then(crate::secret::open).or_else(|| self.plain.clone())
    }
}

/// Вошедший аккаунт Яндекса. Токены лежат здесь, только пока играют под другим: у текущего они в
/// [`Config::token`].
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Account {
    pub uid: String,
    pub name: String,
    token: Kept,
    refresh: Kept,
    expires: Option<u64>,
}

impl Account {
    fn keep(&mut self, token: Option<&str>, refresh: Option<&str>, expires: Option<u64>) {
        let (t, r) = (format!("token:{}", self.uid), format!("refresh:{}", self.uid));
        if token.is_none() {
            crate::secret::forget(&t);
            crate::secret::forget(&r);
        }
        (self.token, self.refresh, self.expires) = (Kept::new(&t, token), Kept::new(&r, refresh), expires);
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Токен OAuth в памяти. На диске лежит только зашифрованным (`token_sealed`).
    #[serde(skip)]
    pub token: Option<String>,
    #[serde(skip)]
    pub refresh_token: Option<String>,
    /// Токены под DPAPI или в связке ключей Linux (src/secret.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    token_sealed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_sealed: Option<String>,
    /// Токен открытым текстом: старый формат или Linux без связки ключей. Как только спрятать есть
    /// куда, при запуске переносится туда.
    #[serde(rename = "token", skip_serializing_if = "Option::is_none")]
    token_plain: Option<String>,
    /// Unix-время, когда токен истечёт.
    pub token_expires: Option<u64>,
    /// Под кем играем; пусто — Яндекс ещё не ответил, кто это.
    pub uid: String,
    /// Все вошедшие аккаунты, текущий тоже.
    pub accounts: Vec<Account>,
    pub volume: f32,
    pub discord_enabled: bool,
    pub discord_app_id: String,
    /// system / light / dark
    pub theme: String,
    /// 0 превосходное, 1 оптимальное, 2 экономичное
    pub quality: u8,
    pub eq_on: bool,
    pub eq_preset: usize,
    pub eq_preamp: f32,
    pub eq_gains: [f32; 10],
    /// Язык интерфейса Яндекса: ru, en, uz, kk — уходит в Accept-Language.
    pub lang: String,
    pub navbar_collapsed: bool,
    /// smooth — все анимации, lite — без анимаций и с урезанными кэшами.
    pub mode: String,
    /// Куда скачивать треки. Пусто — Музыка\Яндекс Музыка.
    pub download_dir: String,
    /// Скачивать FLAC, если он есть у трека.
    pub download_flac: bool,
    /// Громкость в децибелах, а не квадратом положения ползунка.
    pub log_volume: bool,
    /// Блоки главной и «Книг и подкастов», которые скрыл пользователь.
    pub hidden_blocks: Vec<HiddenBlock>,
    /// «Треки 18+» в меню профиля.
    pub allow_explicit: bool,
    /// Добавлять треки в конец плейлиста, а не в начало.
    pub add_to_end: bool,
    /// Пятно «Моей волны» движется. Имя новое: раньше было выключено у всех и так записалось.
    #[cfg_attr(not(target_os = "android"), serde(rename = "wave_live"))]
    pub wave_motion: bool,
    /// Крупный экран для машины на магнитоле и планшете (Android).
    pub car_mode: bool,
    /// Студийные записи вместо концертных, которые выдают себя за обычные (`studio.rs`).
    pub studio: bool,
    /// Подставлять треки из своей папки.
    pub own_files: bool,
    /// Папка своих файлов на компьютере; пусто — «Музыка/Оригиналы».
    pub own_dir: String,
    /// Играть через YouTube Music.
    pub youtube: bool,
    /// Там играть видео, а не трек.
    pub youtube_video: bool,
    /// Чего там нет, искать и во втором виде: вместо трека видео, вместо видео трек.
    pub youtube_both: bool,
    /// Обновляться самой.
    pub auto_update: bool,
    /// Сводить треки, как диджей.
    pub dj: bool,
    /// Дым под бас в полноэкранном плеере.
    pub smoke: bool,
    /// Фон «Моей волны»: дым вместо пятна.
    pub wave_smoke: bool,
    /// Лента вайбов слева на «Моей волне».
    pub wave_wheel: bool,
    /// С каким эффектом меняются большой плеер, трек и текст: −1 без эффекта, 0 дым, 1 из дыма,
    /// 2 ветер, 3 клубы. И во сколько раз быстрее обычного.
    pub moves: i32,
    pub moves_speed: f32,
    /// Ручки дыма: густота, удар баса и скорость, 1 — обычные.
    pub smoke_density: f32,
    pub smoke_kick: f32,
    pub smoke_speed: f32,
    /// 0 — цвет обложки, 1 — белый, 2 — переливается.
    pub smoke_color: i32,
    /// На что откликается дым, см. `output::React`.
    pub smoke_react: i32,
    /// Обычное окно при выходе, в пикселях экрана. На Wayland места окна не узнать.
    pub window_pos: Option<[i32; 2]>,
    pub window_size: Option<[u32; 2]>,
    pub window_maximized: bool,
    /// Место мини-плеера при выходе.
    pub mini_pos: Option<[i32; 2]>,
    /// Горячие клавиши, которые поменял пользователь: действие → клавиши по ячейкам, "" — пусто.
    pub hotkeys: std::collections::BTreeMap<String, Vec<String>>,
}

/// Блок запоминается по id из скелета: он постоянный («recommended_playlists»), а заголовок
/// меняется («Летняя» → «Осенняя»). Заголовок — только чтобы показать список в настройках.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct HiddenBlock {
    pub id: String,
    pub title: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            token: None,
            refresh_token: None,
            token_sealed: None,
            refresh_sealed: None,
            token_plain: None,
            token_expires: None,
            uid: String::new(),
            accounts: Vec::new(),
            volume: 0.6,
            discord_enabled: true,
            discord_app_id: String::new(),
            theme: "system".into(),
            quality: 0,
            eq_on: false,
            eq_preset: 1,
            eq_preamp: 1.0,
            eq_gains: [0.0; 10],
            lang: "ru".into(),
            navbar_collapsed: false,
            mode: "smooth".into(),
            download_dir: String::new(),
            download_flac: false,
            log_volume: false,
            hidden_blocks: Vec::new(),
            allow_explicit: true,
            add_to_end: false,
            wave_motion: cfg!(not(target_os = "android")),
            car_mode: true,
            studio: true,
            own_files: false,
            own_dir: String::new(),
            youtube: false,
            youtube_video: false,
            youtube_both: true,
            auto_update: true,
            dj: true,
            smoke: true,
            wave_smoke: true,
            wave_wheel: true,
            moves: -1,
            moves_speed: 1.0,
            smoke_density: 1.0,
            smoke_kick: 1.0,
            smoke_speed: 1.0,
            smoke_color: 0,
            smoke_react: 0,
            window_pos: None,
            window_size: None,
            window_maximized: false,
            mini_pos: None,
            hotkeys: Default::default(),
        }
    }
}

/// Имя папки с данными рядом с exe.
#[cfg(windows)]
const PORTABLE: &str = "yamusic-rs-data";

/// Программа не устанавливается, поэтому на Windows всё своё держит рядом с exe. Если туда нельзя
/// писать (диск только для чтения, Program Files), данные лежат в %APPDATA%.
#[cfg(windows)]
fn portable_dir() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join(PORTABLE);
    std::fs::create_dir_all(&dir).ok()?;
    let probe = dir.join(".write");
    std::fs::write(&probe, b"").ok()?;
    let _ = std::fs::remove_file(probe);
    Some(dir)
}

/// На Windows — папка рядом с exe, иначе %APPDATA%\yamusic-rs или ~/.config/yamusic-rs. Папка прежнего названия (yamusic-lite, ещё раньше yawave) переносится
/// молча, вместе с токеном и настройками. Если её держит запущенная старая версия, этот запуск
/// работает со старой папкой, а перенос повторится в следующий раз.
pub fn dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        #[cfg(windows)]
        if let Some(dir) = portable_dir() {
            return dir;
        }
        let base = crate::sys::config_base();
        let dir = base.join("yamusic-rs");
        if !dir.exists() {
            if let Some(old) = ["yamusic-lite", "yawave"].iter().map(|n| base.join(n)).find(|p| p.exists()) {
                if std::fs::rename(&old, &dir).is_err() {
                    return old;
                }
            }
        }
        dir
    })
    .clone()
}

/// Скачанные шрифты и значки. На Windows лежат рядом с настройками, на Linux — в ~/.cache.
pub fn cache_dir() -> PathBuf {
    #[cfg(windows)]
    return dir();
    #[cfg(not(windows))]
    return crate::sys::cache_base().join("yamusic-rs");
}

impl Config {
    pub fn load() -> Self {
        let path = dir().join("config.json");
        let mut c = match std::fs::read_to_string(&path) {
            Ok(s) => Self::parse(&s).unwrap_or_else(|| {
                // Испорченный файл не затираем молча: копия остаётся рядом.
                let _ = std::fs::copy(&path, dir().join("config.json.bad"));
                let (c, bad) = Self::parse_by_field(&s);
                log(format!("config.json не читается целиком, сброшены: {}; копия в config.json.bad", bad.join(", ")));
                c
            }),
            Err(_) => Config::default(),
        };
        c.token = c.token_sealed.as_deref().and_then(crate::secret::open);
        c.refresh_token = c.refresh_sealed.as_deref().and_then(crate::secret::open);
        if c.token.is_none() && c.token_sealed.is_some() {
            log("сохранённый токен не прочитался (другая учётная запись, связка ключей заперта или в ней нет записи?) — нужно войти заново");
        }
        if let Some(plain) = c.token_plain.clone().filter(|t| !t.trim().is_empty()) {
            if c.token.is_none() {
                c.token = Some(plain.trim().to_string());
            }
            // Открытый токен с диска убираем сразу.
            c.save();
        }
        c
    }

    fn parse(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }

    /// Настройки по одной: одно нечитаемое значение (например, `null` вместо числа после NaN)
    /// сбрасывает только себя, а не весь файл вместе со входом. Второе — имена сброшенных.
    fn parse_by_field(s: &str) -> (Self, Vec<String>) {
        let Ok(serde_json::Value::Object(file)) = serde_json::from_str(s) else { return (Config::default(), vec!["всё".into()]) };
        let Ok(mut merged) = serde_json::to_value(Config::default()) else { return (Config::default(), vec!["всё".into()]) };
        let mut c = Config::default();
        let mut bad = Vec::new();
        for (key, value) in file {
            let mut probe = merged.clone();
            probe[key.as_str()] = value;
            if let Ok(parsed) = serde_json::from_value::<Config>(probe.clone()) {
                merged = probe;
                c = parsed;
            } else {
                bad.push(key);
            }
        }
        (c, bad)
    }

    pub fn save(&self) {
        // Тесты не трогают настоящие настройки.
        if cfg!(test) {
            return;
        }
        let _ = std::fs::create_dir_all(dir());
        let mut disk = self.clone();
        // Токен не прочитался (связка ключей заперта) — запись о нём не трогаем, иначе после
        // разблокировки входить придётся заново. Стирают её только forget_token и forget_refresh.
        if let Some(t) = &self.token {
            disk.token_sealed = crate::secret::seal("token", t);
        }
        if let Some(t) = &self.refresh_token {
            disk.refresh_sealed = crate::secret::seal("refresh", t);
        }
        // Спрятать некуда (Linux без связки ключей) — открытым текстом, в файле только для владельца.
        disk.token_plain = if disk.token_sealed.is_none() { self.token.clone() } else { None };
        if let Ok(s) = serde_json::to_string_pretty(&disk) {
            let path = dir().join("config.json");
            let tmp = dir().join("config.json.tmp");
            if write_private(&tmp, s.as_bytes()).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    /// Выход или токен отозван: убрать и из памяти, и с диска.
    pub fn forget_token(&mut self) {
        self.token = None;
        self.token_sealed = None;
        crate::secret::forget("token");
    }

    pub fn forget_refresh(&mut self) {
        self.refresh_token = None;
        self.refresh_sealed = None;
        crate::secret::forget("refresh");
    }

    // ---------- аккаунты ----------

    /// Яндекс узнал текущий вход: записать, кто это.
    pub fn name_account(&mut self, uid: &str, name: &str) {
        self.uid = uid.to_string();
        if !self.accounts.iter().any(|a| a.uid == uid) {
            self.accounts.push(Account { uid: uid.into(), ..Default::default() });
        }
        for a in self.accounts.iter_mut().filter(|a| a.uid == uid) {
            if !name.is_empty() {
                a.name = name.to_string();
            }
            // Вошли ещё раз под тем же: отложенный вход больше не нужен.
            a.keep(None, None, None);
        }
        self.save();
    }

    /// Вход выполнен. Прежний аккаунт откладывается.
    pub fn enter(&mut self, t: crate::auth::Token) {
        self.set_aside();
        self.token = Some(t.access);
        self.refresh_token = t.refresh;
        self.token_expires = t.expires_in.map(|s| now_secs() + s);
        self.save();
    }

    fn set_aside(&mut self) {
        if let Some(a) = self.accounts.iter_mut().find(|a| a.uid == self.uid) {
            a.keep(self.token.as_deref(), self.refresh_token.as_deref(), self.token_expires);
        }
        self.clear_login();
    }

    fn clear_login(&mut self) {
        self.forget_token();
        self.forget_refresh();
        self.token_expires = None;
        self.uid.clear();
    }

    /// Играть под `uid`. false — его вход не прочитался, такой аккаунт из списка убран.
    pub fn switch_account(&mut self, uid: &str) -> bool {
        let Some(a) = self.accounts.iter().find(|a| a.uid == uid).cloned() else { return false };
        let token = a.token.open();
        if token.is_some() {
            self.set_aside();
            (self.token, self.refresh_token, self.token_expires) = (token, a.refresh.open(), a.expires);
            self.uid = uid.to_string();
            self.accounts.iter_mut().filter(|a| a.uid == uid).for_each(|a| a.keep(None, None, None));
        } else {
            self.accounts.retain(|a| a.uid != uid);
        }
        self.save();
        self.token.is_some() && self.uid == uid
    }

    /// Забыть текущий аккаунт и перейти к следующему. false — больше никого нет.
    pub fn drop_account(&mut self) -> bool {
        let uid = self.uid.clone();
        self.accounts.retain(|a| a.uid != uid);
        self.clear_login();
        while let Some(next) = self.accounts.first().map(|a| a.uid.clone()) {
            if self.switch_account(&next) {
                return true;
            }
        }
        self.save();
        false
    }
}

/// На Linux без связки ключей токен лежит открытым текстом, поэтому файл сразу создаётся
/// только для владельца, а не получает права после записи.
fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
        // Права задаются только новому файлу, у оставшегося старого .tmp они бы не поменялись.
        let _ = std::fs::remove_file(path);
    }
    o.open(path)?.write_all(data)
}

/// Ошибка вместе с причинами. reqwest сам пишет только «error sending request», а что
/// случилось на самом деле (DNS, TLS, прокси, таймаут), лежит в source().
pub fn chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(x) = src {
        s.push_str(": ");
        s.push_str(&x.to_string());
        src = x.source();
    }
    s
}

/// Лог в log.txt папки настроек.
pub fn log(msg: impl AsRef<str>) {
    let msg = msg.as_ref();
    #[cfg(debug_assertions)]
    eprintln!("{msg}");
    // Тесты нарочно вызывают ошибки («Лайк не сохранился: offline»): настоящему журналу они не нужны.
    if cfg!(test) {
        return;
    }
    let _ = std::fs::create_dir_all(dir());
    let path = dir().join("log.txt");
    if std::fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{t}] {msg}");
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}


#[cfg(test)]
#[test]
fn bad_value_resets_only_itself() {
    let s = r#"{"volume": null, "theme": "dark", "dj": false, "eq_gains": [1.0]}"#;
    assert!(Config::parse(s).is_none());
    let (c, mut bad) = Config::parse_by_field(s);
    bad.sort();
    assert_eq!(bad, ["eq_gains", "volume"]);
    assert_eq!(c.theme, "dark");
    assert!(!c.dj);
    assert_eq!(c.volume, Config::default().volume);
    assert_eq!(c.eq_gains, Config::default().eq_gains);
}

#[cfg(test)]
mod account_tests {
    use super::*;

    fn enter(c: &mut Config, name: &str) {
        c.enter(crate::auth::Token { access: format!("t-{name}"), refresh: Some(format!("r-{name}")), expires_in: Some(100) });
        c.name_account(name, &name.to_uppercase());
    }

    fn who(c: &Config) -> (Option<&str>, Option<&str>, &str) {
        (c.token.as_deref(), c.refresh_token.as_deref(), &c.uid)
    }

    #[test]
    fn accounts_keep_their_own_logins() {
        // Старый config.json: вход есть, списка аккаунтов ещё нет.
        let mut c = Config { token: Some("t-a".into()), refresh_token: Some("r-a".into()), ..Default::default() };
        c.name_account("a", "A");
        enter(&mut c, "b");
        assert_eq!(who(&c), (Some("t-b"), Some("r-b"), "b"));
        assert!(c.switch_account("a"));
        assert_eq!(who(&c), (Some("t-a"), Some("r-a"), "a"));
        // Вошли под тем же ещё раз: в списке он один, вход новый.
        enter(&mut c, "a");
        assert_eq!(c.accounts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        // Перезапуск: то, что записано на диск, читается обратно.
        let disk = serde_json::to_string(&c).unwrap();
        assert!(!disk.contains("t-a"), "вход текущего аккаунта пишется отдельно");
        let mut c = Config { token: c.token, uid: c.uid, ..Config::parse(&disk).unwrap() };
        assert!(c.switch_account("b"));
        assert_eq!(who(&c).0, Some("t-b"));
        // Вышли: играет следующий, потом никого.
        assert!(c.drop_account());
        assert_eq!(who(&c).0, Some("t-a"));
        assert!(!c.drop_account());
        assert_eq!((who(&c), c.accounts.len()), ((None, None, ""), 0));
        assert!(!c.switch_account("b"));
    }
}
