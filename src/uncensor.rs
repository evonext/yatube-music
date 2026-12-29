//! Подмена зацензуренных треков на оригинал. Карта «id трека → ссылки на оригинальное аудио»
//! собирается из двух баз: ym-liberty-db (gagayhhad-tech, mp3 на HuggingFace) и FckCensorData
//! (Hazzz895, хранилища по шаблону ссылки). Снимок вшит в приложение, а раз в сутки базы
//! перечитываются с GitHub: новые треки появляются без пересборки. Если трек есть в обеих
//! базах, вторая ссылка — запасная.

use crate::api::Track;
use crate::config::log;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

/// Снимок баз на момент сборки.
const DB: &str = include_str!("assets/uncensor_db.json");
const LIBERTY: &str = "https://raw.githubusercontent.com/gagayhhad-tech/ym-liberty-db/main/list.json";
const FCK: &str = "https://raw.githubusercontent.com/Hazzz895/FckCensorData/main/list_v2.json";
/// Как часто перечитывать базы.
const EVERY: Duration = Duration::from_secs(24 * 3600);
/// База весит сотни килобайт; больше — это уже не она.
const MAX_BYTES: usize = 8 << 20;

#[derive(Default, Clone, PartialEq, Debug)]
struct Db {
    urls: HashMap<String, Vec<String>>,
    /// Названия, которые в каталоге закрыты звёздочками.
    titles: HashMap<String, String>,
    /// Что за песня лежит под номером: название, артисты и длина в секундах из самих файлов.
    names: HashMap<String, (String, String, u32)>,
    /// Нормализованное название → номера в базе. Строится из `names`.
    index: HashMap<String, Vec<String>>,
}

/// Номер части: цифрой, римской цифрой или словом.
fn part_number(s: &str) -> Option<u32> {
    let words = [["i", "one"], ["ii", "two"], ["iii", "three"], ["iv", "four"], ["v", "five"], ["vi", "six"], ["vii", "seven"], ["viii", "eight"], ["ix", "nine"]];
    s.parse().ok().or_else(|| words.iter().position(|w| w.contains(&s)).map(|i| i as u32 + 1))
}

/// Название без регистра, кавычек, знаков и «feat. …»: в каталоге и в файле они пишутся по-разному.
/// «Part 2», «Pt. II» и «Часть 2» — одно и то же.
pub fn norm(s: &str) -> String {
    let s = s.to_lowercase().replace('ё', "е");
    let cut = ["(feat", "[feat", " feat.", " feat ", "(ft", " ft."].iter().filter_map(|m| s.find(m)).min().unwrap_or(s.len());
    let words: Vec<&str> = s[..cut].split(|c: char| !c.is_alphanumeric() && c != '*').filter(|w| !w.is_empty()).collect();
    let (mut out, mut i) = (String::with_capacity(cut), 0);
    while i < words.len() {
        let part = ["pt", "part", "часть", "ч"].contains(&words[i]);
        if let Some(n) = words.get(i + 1).filter(|_| part).and_then(|w| part_number(w)) {
            out += &format!("pt{n}");
            i += 2;
        } else {
            out += words[i];
            i += 1;
        }
    }
    out
}

fn artists(s: &str) -> Vec<String> {
    let s = s.to_lowercase().replace(" feat. ", ",").replace(" feat ", ",").replace(" ft. ", ",").replace(" & ", ",");
    s.split([',', ';', '/']).map(norm).filter(|a| !a.is_empty()).collect()
}

/// `*` в названии каталога стоит вместо одной закрытой буквы.
fn same_title(shown: &str, real: &str) -> bool {
    shown.chars().count() == real.chars().count() && shown.chars().zip(real.chars()).all(|(a, b)| a == '*' || a == b)
}

impl Db {
    fn add(&mut self, id: &str, url: &str) {
        let url = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
        // Аудио берём только по https: список приходит из сети.
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) || !url.starts_with("https://") {
            return;
        }
        let list = self.urls.entry(id.to_string()).or_default();
        if !list.contains(&url) {
            list.push(url);
        }
    }

    /// Плоский список `{"tracks": {id: ссылка}}`: ym-liberty-db.
    fn add_flat(&mut self, v: &Value) {
        for (id, url) in v.get("tracks").and_then(Value::as_object).into_iter().flatten() {
            if let Some(url) = url.as_str() {
                self.add(id, url);
            }
        }
    }

    /// `list_v2.json` FckCensorData: хранилища с шаблоном ссылки и правки названий.
    fn add_v2(&mut self, v: &Value) {
        let text = |v: &Value| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string()));
        for source in v.get("sources").and_then(Value::as_array).into_iter().flatten() {
            for (id, t) in source.get("tracks").and_then(Value::as_object).into_iter().flatten() {
                if let Some(title) = t.get("title").and_then(Value::as_str).filter(|t| !t.trim().is_empty()) {
                    self.titles.insert(id.clone(), title.to_string());
                }
            }
            for st in source.get("tracksStorages").and_then(Value::as_array).into_iter().flatten() {
                let template = st.get("urlTemplate").and_then(Value::as_str);
                for (id, t) in st.get("tracks").and_then(Value::as_object).into_iter().flatten() {
                    let t = t.get("url").unwrap_or(t);
                    match (t.as_str(), t.as_u64(), template) {
                        (Some(url), _, _) => self.add(id, url),
                        (_, Some(n), Some(tpl)) => self.add(id, &tpl.replace("%%", &n.to_string())),
                        _ => {}
                    }
                }
                let Some(tpl) = template else { continue };
                for t in st.get("trackIds").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(id) = text(t.get("id").unwrap_or(t)) {
                        self.add(&id, &tpl.replace("%%", &id));
                    }
                }
            }
        }
    }

    /// Добавить из `other` то, чего нет: свои ссылки и названия остаются первыми.
    fn fill(&mut self, other: Db) {
        for (id, urls) in other.urls {
            for u in urls {
                self.add(&id, &u);
            }
        }
        for (id, t) in other.titles {
            self.titles.entry(id).or_insert(t);
        }
        for (id, n) in other.names {
            self.names.entry(id).or_insert(n);
        }
        self.build_index();
    }

    fn build_index(&mut self) {
        self.index.clear();
        for (id, (title, ..)) in &self.names {
            if self.urls.contains_key(id) {
                self.index.entry(norm(title)).or_default().push(id.clone());
            }
        }
    }

    /// Тот же трек под другим номером: одна песня бывает в каталоге в нескольких изданиях, а в
    /// базе только одно. Совпасть должны название, хотя бы один артист и длина.
    fn find(&self, title: &str, by: &str, seconds: f32) -> Option<&str> {
        let title = norm(title);
        if title.is_empty() || seconds <= 0.0 {
            return None;
        }
        let by = artists(by);
        let fits = |id: &&String| {
            self.names.get(*id).is_some_and(|(_, a, d)| {
                (*d as f32 - seconds).abs() <= 3.0 && artists(a).iter().any(|a| by.contains(a))
            })
        };
        if title.contains('*') {
            // Одни звёздочки ничего не говорят о песне.
            if title.chars().all(|c| c == '*') {
                return None;
            }
            return self.index.iter().filter(|(t, _)| same_title(&title, t)).flat_map(|(_, ids)| ids).find(fits).map(String::as_str);
        }
        self.index.get(&title)?.iter().find(fits).map(String::as_str)
    }

    fn to_json(&self) -> Value {
        serde_json::json!({ "urls": self.urls, "titles": self.titles, "names": self.names })
    }

    /// Файл, который сохранил `to_json`.
    fn add_saved(&mut self, v: &Value) {
        for (id, urls) in v.get("urls").and_then(Value::as_object).into_iter().flatten() {
            for url in urls.as_array().into_iter().flatten().filter_map(Value::as_str) {
                self.add(id, url);
            }
        }
        for (id, t) in v.get("titles").and_then(Value::as_object).into_iter().flatten() {
            if let Some(t) = t.as_str() {
                self.titles.insert(id.clone(), t.to_string());
            }
        }
        if let Some(n) = v.get("names").and_then(|n| serde_json::from_value(n.clone()).ok()) {
            self.names = n;
        }
        self.build_index();
    }
}

fn embedded() -> Db {
    let mut db = Db::default();
    match serde_json::from_str(DB) {
        Ok(v) => db.add_saved(&v),
        Err(e) => log(format!("оригиналы: вшитая база не разобралась: {e}")),
    }
    db
}

fn slot() -> &'static RwLock<Arc<Db>> {
    static SLOT: OnceLock<RwLock<Arc<Db>>> = OnceLock::new();
    SLOT.get_or_init(|| {
        // Свежие ссылки впереди, вшитые — запасные.
        let mut db = Db::default();
        if let Some(v) = std::fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str(&s).ok()) {
            db.add_saved(&v);
        }
        db.fill(embedded());
        RwLock::new(Arc::new(db))
    })
}

fn db() -> Arc<Db> {
    slot().read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn file() -> PathBuf {
    crate::config::dir().join("originals.json")
}

/// Яндекс иногда передаёт id как `12345:67890` (трек:альбом), а ключ базы — голый номер.
fn key(track_id: &str) -> &str {
    track_id.split([':', '/']).next().unwrap_or(track_id).trim()
}

/// Номер трека в каталоге → номер той же песни в базе. Пополняется при разборе треков.
fn aliases() -> &'static RwLock<HashMap<String, String>> {
    static A: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    A.get_or_init(Default::default)
}

/// Под каким номером трек лежит в базе.
fn resolve(track_id: &str) -> String {
    let id = key(track_id);
    aliases().read().unwrap_or_else(|e| e.into_inner()).get(id).cloned().unwrap_or_else(|| id.to_string())
}

/// Пришёл трек из каталога: если его номера в базе нет, найти ту же песню по названию, артисту и
/// длине. Возвращает настоящее название, если в каталоге оно закрыто звёздочками.
pub fn recognize(track_id: &str, title: &str, by: &str, seconds: f32) -> Option<String> {
    own_file(track_id, title, by);
    let (id, db) = (key(track_id), db());
    if db.urls.contains_key(id) {
        return db.titles.get(id).cloned();
    }
    let found = db.find(title, by, seconds)?;
    aliases().write().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), found.to_string());
    title.contains('*').then(|| db.names[found].0.clone())
}

/// Папка со своими файлами: «Артист - Название.mp3». Они важнее обеих баз.
#[derive(Default)]
struct Own {
    dir: Option<PathBuf>,
    /// Когда папку меняли в последний раз: по этому времени видно, что её пора перечитать.
    seen: Option<std::time::SystemTime>,
    /// Название, артисты, файл.
    files: Vec<(String, Vec<String>, PathBuf)>,
    /// Треки каталога, для которых файл нашёлся.
    ids: HashSet<String>,
}

fn own() -> &'static Mutex<Own> {
    static OWN: OnceLock<Mutex<Own>> = OnceLock::new();
    OWN.get_or_init(Default::default)
}

/// Включить папку своих файлов или выключить (None).
pub fn set_own_dir(dir: Option<PathBuf>) {
    *own().lock().unwrap_or_else(|e| e.into_inner()) = Own { dir, ..Default::default() };
}

impl Own {
    fn refresh(&mut self) {
        let Some(dir) = &self.dir else { return };
        let changed = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
        if changed == self.seen && changed.is_some() {
            return;
        }
        self.seen = changed;
        self.files = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| parse_name(&e.path())).collect();
        self.ids.clear();
        log(format!("свои файлы: {}", self.files.len()));
    }
}

/// «Артист - Название.mp3», а без артиста — просто «Название.mp3».
fn parse_name(path: &Path) -> Option<(String, Vec<String>, PathBuf)> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    if !["mp3", "m4a"].contains(&ext.as_str()) {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let (by, title) = [" - ", " — ", " – "].iter().find_map(|d| stem.split_once(d)).unwrap_or(("", stem));
    let title = norm(title);
    (!title.is_empty()).then(|| (title, artists(by), path.to_path_buf()))
}

/// Свой файл для трека, если такая папка включена и файл в ней есть.
pub fn own_file(track_id: &str, title: &str, by: &str) -> Option<PathBuf> {
    let mut own = own().lock().unwrap_or_else(|e| e.into_inner());
    own.dir.as_ref()?;
    own.refresh();
    let (title, by) = (norm(title), artists(by));
    if title.chars().all(|c| c == '*') {
        return None;
    }
    let path = own.files.iter().find(|(t, a, _)| same_title(&title, t) && (a.is_empty() || a.iter().any(|a| by.contains(a))))?.2.clone();
    own.ids.insert(key(track_id).to_string());
    Some(path)
}

/// Есть ли у трека оригинал без цензуры.
pub fn has(track_id: &str) -> bool {
    if own().lock().unwrap_or_else(|e| e.into_inner()).ids.contains(key(track_id)) {
        return true;
    }
    db().urls.contains_key(&resolve(track_id))
}

/// Ссылки на оригинал: первая основная, остальные запасные.
pub fn originals(track_id: &str) -> Vec<String> {
    db().urls.get(&resolve(track_id)).cloned().unwrap_or_default()
}

/// Треки, которые пользователь отметил сам: «Тут цензура». Новые впереди.
fn marks() -> &'static Mutex<Vec<String>> {
    static M: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(read_marks(&marks_file())))
}

fn marks_file() -> PathBuf {
    crate::config::dir().join("censored.json")
}

fn read_marks(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Добавить номер в список или убрать. Возвращает, стоит ли отметка теперь.
fn flip(list: &mut Vec<String>, id: &str) -> bool {
    let n = list.len();
    list.retain(|x| x != id);
    let on = list.len() == n;
    if on {
        list.insert(0, id.to_string());
    }
    on
}

pub fn marked(track_id: &str) -> bool {
    marks().lock().unwrap_or_else(|e| e.into_inner()).iter().any(|x| x == key(track_id))
}

pub fn toggle_mark(track_id: &str) -> bool {
    let mut list = marks().lock().unwrap_or_else(|e| e.into_inner());
    let on = flip(&mut list, key(track_id));
    let path = marks_file();
    let tmp = path.with_extension("tmp");
    let text = serde_json::to_string(&*list).unwrap_or_default();
    if let Err(e) = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)) {
        log(format!("список цензуры: {e}"));
    }
    on
}

/// Каким трекам нужен оригинал: отмеченные вручную и те, у кого файл по ссылке из базы пропал.
pub fn wanted() -> (Vec<String>, Vec<String>) {
    let mine = marks().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let dead: Vec<String> = serde_json::from_str::<Value>(DB)
        .ok()
        .and_then(|v| serde_json::from_value(v.get("dead")?.clone()).ok())
        .unwrap_or_default();
    let dead = dead.into_iter().filter(|id| !mine.contains(id)).collect();
    (mine, dead)
}

/// Треки, которым нужен оригинал: отмеченные вручную и те, у кого файл из базы пропал.
/// Трек уходит из списка, когда оригинал появился в базе или в своей папке.
pub fn holes(load: &dyn Fn(&[String]) -> crate::api::Res<Vec<Track>>) -> crate::api::Res<(Vec<Track>, Vec<Track>)> {
    let (mine, dead) = wanted();
    let get = |ids: &[String]| if ids.is_empty() { Ok(Vec::new()) } else { load(ids) };
    let own = |t: &Track| own_file(&t.id, format!("{} {}", t.title, t.version).trim(), &t.artists).is_some();
    let mine = get(&mine)?.into_iter().filter(|t| !own(t) && !has(&t.id)).collect();
    let dead = get(&dead)?.into_iter().filter(|t| !own(t)).collect();
    Ok((mine, dead))
}

/// Раз в сутки перечитать базы в фоне. Нет сети — остаётся то, что есть.
pub fn start_updates() {
    std::thread::spawn(|| loop {
        let age = std::fs::metadata(file()).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if let Some(left) = age.and_then(|a| EVERY.checked_sub(a)) {
            std::thread::sleep(left.max(Duration::from_secs(60)));
            continue;
        }
        if let Err(e) = update() {
            log(format!("оригиналы: {e}"));
            std::thread::sleep(Duration::from_secs(15 * 60));
        }
    });
}

fn fetch(http: &reqwest::blocking::Client, url: &str) -> Result<Value, String> {
    let r = http.get(url).send().and_then(|r| r.error_for_status()).map_err(|e| crate::config::chain(&e))?;
    let body = r.bytes().map_err(|e| crate::config::chain(&e))?;
    if body.len() > MAX_BYTES {
        return Err(format!("{url}: слишком большой ответ"));
    }
    serde_json::from_slice(&body).map_err(|e| format!("{url}: {e}"))
}

fn update() -> Result<(), String> {
    let http = reqwest::blocking::Client::builder().timeout(Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
    let (liberty, fck) = (fetch(&http, LIBERTY), fetch(&http, FCK));
    let mut new = Db::default();
    if let Ok(v) = &liberty {
        new.add_flat(v);
    }
    if let Ok(v) = &fck {
        new.add_v2(v);
    }
    if new.urls.is_empty() {
        return Err(liberty.err().or(fck.err()).unwrap_or_else(|| "базы пустые".into()));
    }
    // Ответила только одна база: треки второй не теряем.
    let old = db();
    new.fill((*old).clone());
    let added = new.urls.keys().filter(|id| !old.urls.contains_key(*id)).count();
    let path = file();
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, new.to_json().to_string()).and_then(|()| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
    log(format!("оригиналы: треков {}, новых {added}", new.urls.len()));
    *slot().write().unwrap_or_else(|e| e.into_inner()) = Arc::new(new);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_song_under_another_number_is_found() {
        let by = "Jillzay, Скриптонит, Cheenah, 104, Magg '98, Kolyaolya";
        assert!(has("48591809"));
        assert!(!db().urls.contains_key("34187636"), "второе издание появилось в базе: пример устарел");
        // Чужая длина или чужой артист — другая запись.
        recognize("34187636", "Бар «2 лесбухи»", by, 150.0);
        recognize("34187636", "Бар «2 лесбухи»", "Кто-то", 237.0);
        recognize("34187636", "Бар «2 лесбухи» Remix", by, 237.0);
        assert!(!has("34187636"));
        assert_eq!(recognize("34187636", "Бар «2 лесбухи»", by, 237.4), None);
        assert_eq!(originals("34187636:4197021"), originals("48591809"));
        assert_eq!(recognize("1", "Бар «2 ле***хи»", "Jillzay", 237.0).as_deref(), Some("Бар \"2 лесбухи\""));
        assert_eq!(norm("Ёлка (feat. X)"), "елка");
    }

    #[test]
    fn marks_toggle_and_dead_links_are_listed() {
        let mut list = vec!["1".to_string()];
        assert!(flip(&mut list, "2"));
        assert_eq!(list, ["2", "1"]);
        assert!(!flip(&mut list, "2"));
        assert_eq!(list, ["1"]);
        assert_eq!(wanted().1.len(), 20);
        assert!(read_marks(Path::new("/нет/такого")).is_empty());
    }

    #[test]
    fn own_files_match_by_file_name() {
        let dir = std::env::temp_dir().join(format!("own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["Артист - Ёлка.mp3", "Соло.m4a", "Артист - Список.txt"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        assert_eq!(own_file("901", "Ёлка", "Артист"), None);
        set_own_dir(Some(dir.clone()));
        assert_eq!(own_file("901", "Елка", "Другой, Артист"), Some(dir.join("Артист - Ёлка.mp3")));
        assert_eq!(own_file("902", "Ёлка", "Чужой"), None);
        assert_eq!(own_file("903", "Соло", "Кто угодно"), Some(dir.join("Соло.m4a")));
        assert_eq!(own_file("904", "Список", "Артист"), None);
        assert!(has("901") && !has("902"));
        set_own_dir(None);
        assert!(!has("901"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v2_list_expands_templates_and_keeps_titles() {
        let mut db = Db::default();
        db.add_flat(&serde_json::json!({"tracks": {"5": "https://a/5.mp3", "x": "https://a/x", "6": "http://a/6"}}));
        db.add_v2(&serde_json::json!({"sources": [
            {"tracks": {"7": {"title": "Имя"}, "8": {"coverUri": "c"}}},
            {"tracksStorages": [{"urlTemplate": "b/%%", "trackIds": [5, {"id": 7, "durationMs": 1}],
                "tracks": {"9": 7, "10": "https://c/10", "11": {"url": "c/11"}}}]},
        ]}));
        assert_eq!(db.urls["5"], ["https://a/5.mp3", "https://b/5"]);
        assert_eq!(db.urls["7"], ["https://b/7"]);
        assert_eq!(db.urls["9"], ["https://b/7"]);
        assert_eq!(db.urls["10"], ["https://c/10"]);
        assert_eq!(db.urls["11"], ["https://c/11"]);
        assert!(!db.urls.contains_key("x") && !db.urls.contains_key("6"));
        assert_eq!(db.titles.len(), 1);
        let mut saved = Db::default();
        saved.add_saved(&db.to_json());
        assert_eq!(saved, db);
    }

    /// Сетевой тест: настоящие базы читаются и не меньше вшитой.
    #[test]
    #[ignore]
    fn real_lists_parse() {
        let http = reqwest::blocking::Client::new();
        let mut db = Db::default();
        db.add_flat(&fetch(&http, LIBERTY).unwrap());
        let liberty = db.urls.len();
        db.add_v2(&fetch(&http, FCK).unwrap());
        let old = embedded();
        let new = db.urls.keys().filter(|k| !old.urls.contains_key(*k)).count();
        let two = db.urls.values().filter(|u| u.len() > 1).count();
        println!("liberty {liberty}, вместе {}, новых против вшитой {new}, с запасной ссылкой {two}, названий {}", db.urls.len(), db.titles.len());
        assert!(db.urls.len() > 1400);
    }
}
