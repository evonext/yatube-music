//! Расширения для окна YouTube Music. Пользователь сам кладёт их в папку `extensions` рядом
//! с настройками: распакованными или архивом .zip/.crx. Выключенные лежат в `extensions-off`,
//! включённые отдаёт движку окно (см. `ytmusic::window`).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Extension {
    pub name: String,
    pub version: String,
    pub folder: String,
    pub on: bool,
    /// Страница настроек (или всплывающее окошко) внутри расширения; пусто — её нет.
    pub options: String,
}

pub fn dir() -> PathBuf {
    crate::config::dir().join("extensions")
}

fn off() -> PathBuf {
    crate::config::dir().join("extensions-off")
}

/// Разобрать новые архивы и перечислить расширения.
pub fn scan() -> Vec<Extension> {
    scan_in(&dir(), &off())
}

/// Включить или выключить: папка переезжает, окну об этом скажет `ytmusic::sync_extensions`.
pub fn toggle(folder: &str) -> std::io::Result<()> {
    let (on, off) = (dir().join(folder), off().join(folder));
    if on.exists() { std::fs::rename(on, off) } else { std::fs::rename(off, on) }
}

fn scan_in(on: &Path, off: &Path) -> Vec<Extension> {
    let _ = std::fs::create_dir_all(on);
    let _ = std::fs::create_dir_all(off);
    let entries = |d: &Path| -> Vec<PathBuf> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect() };
    for file in entries(on) {
        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
        if !file.is_file() || !["zip", "crx"].contains(&ext.as_str()) {
            continue;
        }
        let target = file.with_extension("");
        let res = std::fs::read(&file).map_err(|e| e.to_string()).and_then(|b| unzip(&b, &target));
        if let Err(e) = res {
            crate::config::log(format!("расширение {}: {e}", file.display()));
        }
        // Архив не удаляем: он пользователя. Но в папке расширений движок споткнулся бы о него.
        let _ = std::fs::rename(&file, off.join(file.file_name().unwrap_or_default()));
    }
    let mut out: Vec<Extension> = [(on, true), (off, false)]
        .iter()
        .flat_map(|(d, on)| entries(d).into_iter().filter_map(|p| read(&p, off, *on)))
        .collect();
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

/// Само расширение может лежать на папку глубже: так в архивах с GitHub и в папке Chrome
/// (`<код>/<версия>_0/manifest.json`). Движок ждёт его наверху, поэтому поднимаем.
fn lift(folder: &Path, off: &Path) -> Option<()> {
    let version = |p: &PathBuf| -> Vec<u32> {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        name.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
    };
    let mut inner = vec![folder.to_path_buf()];
    // Архив с папкой Chrome внутри — это уже два уровня.
    for _ in 0..3 {
        inner = inner.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        if inner.iter().any(|p| p.join("manifest.json").exists()) {
            break;
        }
    }
    // После обновления в папке Chrome бывает и старая версия: берём самую новую.
    let newest = inner.into_iter().filter(|p| p.join("manifest.json").exists()).max_by_key(version)?;
    let tmp = folder.with_extension("tmp");
    std::fs::rename(newest, &tmp).ok()?;
    // Остаток (старые версии, пустые папки) убираем с дороги, но не удаляем.
    let old = off.with_file_name("extensions-old");
    let _ = std::fs::create_dir_all(&old);
    std::fs::rename(folder, old.join(folder.file_name()?)).ok()?;
    std::fs::rename(&tmp, folder).ok()
}

fn read(folder: &Path, off: &Path, on: bool) -> Option<Extension> {
    if !folder.join("manifest.json").exists() {
        lift(folder, off)?;
    }
    // Подписи магазина Chrome: распакованному расширению они не нужны, движок с ними его не примет.
    // Без подписей там лежит то, что сложил сам движок, это не трогаем.
    let signed = folder.join("_metadata");
    if signed.join("verified_contents.json").exists() || signed.join("computed_hashes.json").exists() {
        let _ = std::fs::remove_dir_all(signed);
    }
    let json = |p: PathBuf| -> Option<serde_json::Value> {
        serde_json::from_str(std::fs::read_to_string(p).ok()?.trim_start_matches('\u{feff}')).ok()
    };
    let m = json(folder.join("manifest.json"))?;
    let mut name = m["name"].as_str()?.to_string();
    // Название может лежать в переводах: «__MSG_extName__».
    if let Some(key) = name.strip_prefix("__MSG_").and_then(|n| n.strip_suffix("__")) {
        let lang = m["default_locale"].as_str().unwrap_or("en");
        let texts = json(folder.join("_locales").join(lang).join("messages.json"));
        let text = texts.as_ref().and_then(|t| t.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))?.1["message"].as_str());
        name = text.unwrap_or(key).to_string();
    }
    let version = m["version"].as_str().unwrap_or_default().to_string();
    let page = [&m["options_ui"]["page"], &m["options_page"], &m["action"]["default_popup"], &m["browser_action"]["default_popup"]];
    let options = page.iter().find_map(|p| p.as_str()).unwrap_or_default().trim_start_matches('/').to_string();
    Some(Extension { name, version, folder: folder.file_name()?.to_str()?.to_string(), on, options })
}

/// Распаковать zip (или crx: это тот же zip с подписью впереди) в папку `to`.
fn unzip(b: &[u8], to: &Path) -> Result<(), String> {
    const BAD: &str = "архив повреждён";
    let u16_ = |i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]) as usize).ok_or(BAD);
    let u32_ = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize).ok_or(BAD);
    let end = b.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or("это не zip")?;
    let (count, size, offset) = (u16_(end + 10)?, u32_(end + 12)?, u32_(end + 16)?);
    let mut at = end.checked_sub(size).ok_or(BAD)?;
    // У crx перед архивом подпись, и все смещения сдвинуты на её длину.
    let base = at.checked_sub(offset).ok_or(BAD)?;
    let mut total = 0;
    for _ in 0..count {
        if b.get(at..at + 4) != Some(b"PK\x01\x02") {
            return Err(BAD.into());
        }
        let (method, packed, full) = (u16_(at + 10)?, u32_(at + 20)?, u32_(at + 24)?);
        let (n, extra, comment) = (u16_(at + 28)?, u16_(at + 30)?, u16_(at + 32)?);
        let local = base + u32_(at + 42)?;
        let name = String::from_utf8_lossy(b.get(at + 46..at + 46 + n).ok_or(BAD)?).replace('\\', "/");
        at += 46 + n + extra + comment;
        // Путь не должен выходить из своей папки.
        if name.starts_with('/') || name.contains(':') || name.split('/').any(|p| p == "..") {
            return Err(format!("подозрительный путь {name}"));
        }
        let path = to.join(&name);
        if name.ends_with('/') {
            std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        total += full;
        if total > 300 << 20 {
            return Err("слишком большое".into());
        }
        let data = local + 30 + u16_(local + 26)? + u16_(local + 28)?;
        let data = b.get(data..data + packed).ok_or(BAD)?;
        let bytes = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, full).map_err(|_| BAD)?,
            _ => return Err("незнакомое сжатие".into()),
        };
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Архив из файлов `(путь, содержимое)`; содержимое сжато, кроме пустого.
    fn zip(files: &[(&str, &str)]) -> Vec<u8> {
        let (mut b, mut dir) = (Vec::new(), Vec::new());
        for (name, text) in files {
            let data = miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6);
            let at = b.len() as u32;
            let mut head = vec![20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            head.extend((data.len() as u32).to_le_bytes());
            head.extend((text.len() as u32).to_le_bytes());
            head.extend((name.len() as u16).to_le_bytes());
            head.extend([0, 0]);
            b.extend(b"PK\x03\x04");
            b.extend(&head);
            b.extend(name.as_bytes());
            b.extend(&data);
            dir.extend(b"PK\x01\x02\x14\x00");
            dir.extend(&head);
            dir.extend([0; 10]);
            dir.extend(at.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let at = b.len() as u32;
        b.extend(&dir);
        b.extend(b"PK\x05\x06\0\0\0\0");
        b.extend([(files.len() as u16).to_le_bytes(), (files.len() as u16).to_le_bytes()].concat());
        b.extend((dir.len() as u32).to_le_bytes());
        b.extend(at.to_le_bytes());
        b.extend([0, 0]);
        b
    }

    #[test]
    fn archives_become_extensions() {
        let root = std::env::temp_dir().join(format!("yam-ext-{}", std::process::id()));
        let (on, off) = (root.join("on"), root.join("off"));
        std::fs::create_dir_all(&on).unwrap();
        std::fs::write(on.join("one.zip"), zip(&[("manifest.json", r#"{"name":"Один","version":"1.2"}"#), ("js/a.js", "1;")])).unwrap();
        let mut crx = b"Cr24\x03\0\0\0\x05\0\0\0hello".to_vec();
        crx.extend(zip(&[
            ("inner/3_0/manifest.json", r#"{"name":"__MSG_extName__","version":"3","default_locale":"ru"}"#),
            ("inner/3_0/_locales/ru/messages.json", r#"{"extname":{"message":"Два"}}"#),
        ]));
        std::fs::write(on.join("two.crx"), crx).unwrap();
        // Папка прямо из профиля Chrome: код, внутри версии, в версии подписи магазина.
        for (v, name) in [("9.1_0", "Старое"), ("2026.1223.54_0", "Три")] {
            let d = on.join("ddkj").join(v);
            std::fs::create_dir_all(d.join("_metadata")).unwrap();
            std::fs::write(d.join("_metadata/verified_contents.json"), "[]").unwrap();
            std::fs::write(d.join("manifest.json"), format!(r#"{{"name":"{name}","version":"{v}"}}"#)).unwrap();
        }
        std::fs::write(on.join("evil.zip"), zip(&[("../../evil.txt", "x")])).unwrap();
        std::fs::write(on.join("broken.zip"), b"nope").unwrap();
        let ext = |name: &str, version: &str, folder: &str| Extension { name: name.into(), version: version.into(), folder: folder.into(), on: true, options: String::new() };
        let want = [ext("Два", "3", "two"), ext("Один", "1.2", "one"), ext("Три", "2026.1223.54_0", "ddkj")];
        assert_eq!(scan_in(&on, &off), want);
        assert_eq!(std::fs::read_to_string(on.join("one/js/a.js")).unwrap(), "1;");
        assert!(!root.join("evil.txt").exists() && !root.parent().unwrap().join("evil.txt").exists());
        // В папке для движка остались только расширения, архивы целы.
        assert!(std::fs::read_dir(&on).unwrap().flatten().all(|e| e.path().is_dir()));
        assert!(!on.join("ddkj/_metadata").exists());
        assert!(off.join("one.zip").exists() && off.join("two.crx").exists());
        // Правила, которые движок сложил рядом сам, остаются.
        std::fs::create_dir_all(on.join("ddkj/_metadata/generated_indexed_rulesets")).unwrap();
        assert_eq!(scan_in(&on, &off), want, "второй раз то же самое");
        assert!(on.join("ddkj/_metadata/generated_indexed_rulesets").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Настоящее расширение: `EXT=папка cargo test real_extension -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_extension() {
        let on = PathBuf::from(std::env::var("EXT").unwrap());
        println!("{:?}", scan_in(&on, &on.with_extension("off")));
    }
}
