//! Автообновление ПК-версии. Что вышло, говорит `version.json` в репозитории: он общий для всех
//! версий. Новый exe скачивается в фоне, сверяется по SHA-256 и встаёт на место запущенного:
//! перезаписать работающий exe Windows не даёт, а переименовать даёт. Прав администратора не
//! нужно. Новая версия включится по кнопке «Перезапустить» или сама при следующем запуске.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const FEED: &str = "https://raw.githubusercontent.com/evonext/yatube-music/main/version.json";
pub const VERSION: &str = env!("CARGO_PKG_VERSION_MAJOR");
/// Как часто смотреть, не вышло ли новое.
pub const POLL: Duration = Duration::from_secs(6 * 3600);
/// Аргумент, с которым обновлённый exe ждёт, пока закроется старый.
pub const AFTER_UPDATE: &str = "--after-update";
/// «Обновляться самой» в настройках.
pub static ENABLED: AtomicBool = AtomicBool::new(true);

#[derive(serde::Deserialize)]
struct Feed {
    version: u32,
    files: std::collections::HashMap<String, Asset>,
}

#[derive(serde::Deserialize, Clone, Debug)]
struct Asset {
    /// Своя версия платформы: не всем в новой есть что ставить. Ноль — та же, что у всего списка.
    #[serde(default)]
    version: u32,
    url: String,
    size: usize,
    sha256: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: u32,
    file: Asset,
}

fn get(url: &str, limit: u64) -> Result<reqwest::blocking::Response, String> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("yatube-music/", env!("CARGO_PKG_VERSION_MAJOR")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(limit))
        .build()
        .and_then(|c| c.get(url).send())
        .and_then(|r| r.error_for_status())
        .map_err(|e| crate::config::chain(&e))
}

/// Новая версия, если она вышла.
pub fn check() -> Result<Option<Release>, String> {
    newer(get(FEED, 30)?.json().map_err(|e| e.to_string())?, VERSION.parse().unwrap_or(0))
}

fn newer(feed: Feed, now: u32) -> Result<Option<Release>, String> {
    let file = feed.files.get(if cfg!(windows) { "windows" } else { "linux" }).cloned();
    let version = |f: &Asset| if f.version > 0 { f.version } else { feed.version };
    Ok(file.filter(|f| version(f) > now && f.url.starts_with("https://")).map(|file| Release { version: version(&file), file }))
}

fn old_path(exe: &Path) -> PathBuf {
    exe.with_extension("old.exe")
}

/// Скачать новый exe, проверить и поставить на место запущенного. Долго: звать из фонового потока.
pub fn install(r: &Release) -> Result<(), String> {
    let bytes = get(&r.file.url, 900)?.bytes().map_err(|e| crate::config::chain(&e))?;
    swap(&std::env::current_exe().map_err(|e| e.to_string())?, &bytes, &r.file)
}

fn swap(exe: &Path, bytes: &[u8], want: &Asset) -> Result<(), String> {
    let sha: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    if bytes.len() != want.size || !sha.eq_ignore_ascii_case(&want.sha256) {
        return Err("файл скачался с ошибкой".into());
    }
    let (new, old) = (exe.with_extension("new.exe"), old_path(exe));
    let fail = |e: std::io::Error| {
        let _ = std::fs::remove_file(&new);
        format!("нет доступа к папке {}: {e}", exe.parent().unwrap_or(exe).display())
    };
    std::fs::write(&new, bytes).map_err(fail)?;
    // Права у нового те же: без них Linux его не запустит.
    std::fs::metadata(exe).and_then(|m| std::fs::set_permissions(&new, m.permissions())).map_err(fail)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(fail)?;
    std::fs::rename(&new, exe).map_err(|e| {
        let _ = std::fs::rename(&old, exe);
        fail(e)
    })
}

/// Запустить обновлённый exe. Он дождётся, пока этот процесс закроется.
pub fn relaunch() -> Result<(), String> {
    // Сам процесс уже из файла «….old.exe», но помнит имя, с которым запускался.
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = PathBuf::from(exe.to_string_lossy().replace(".old.exe", ".exe"));
    std::process::Command::new(exe).arg(AFTER_UPDATE).spawn().map(|_| ()).map_err(|e| format!("новая версия не запустилась: {e}"))
}

/// Убрать exe прошлой версии. Старый процесс может ещё завершаться и держать файл.
pub fn cleanup() {
    let Ok(old) = std::env::current_exe().map(|exe| old_path(&exe)) else { return };
    if old.exists() {
        std::thread::spawn(move || {
            for _ in 0..10 {
                if std::fs::remove_file(&old).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_offers_only_newer_versions() {
        let feed = |v: u32, url: &str| {
            let f = serde_json::json!({"url": url, "size": 1, "sha256": "00"});
            serde_json::from_value::<Feed>(serde_json::json!({"version": v, "notes": "…", "files": {"windows": f, "linux": f, "tv": f}})).unwrap()
        };
        assert_eq!(newer(feed(19, "https://a/b"), 18).unwrap().unwrap().version, 19);
        assert!(newer(feed(18, "https://a/b"), 18).unwrap().is_none());
        assert!(newer(feed(19, "http://a/b"), 18).unwrap().is_none(), "только https");
        let mut own = feed(21, "https://a/b");
        own.files.values_mut().for_each(|f| f.version = 20);
        assert!(newer(own, 20).unwrap().is_none(), "у платформы свой номер");
    }

    #[test]
    fn swaps_the_file_and_keeps_the_old_one_when_broken() {
        let dir = std::env::temp_dir().join(format!("yt-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("YaTube Music.exe");
        std::fs::write(&exe, "старый").unwrap();
        let mut want = Asset { version: 0, url: String::new(), size: "новый".len(), sha256: "00".into() };
        assert!(swap(&exe, "новый".as_bytes(), &want).is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "старый");
        want.sha256 = Sha256::digest("новый").iter().map(|b| format!("{b:02X}")).collect();
        swap(&exe, "новый".as_bytes(), &want).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "новый");
        assert_eq!(std::fs::read_to_string(dir.join("YaTube Music.old.exe")).unwrap(), "старый");
        let _ = std::fs::remove_dir_all(dir);
    }
}
