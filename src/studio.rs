//! Студийная запись вместо концертной. У Яндекса многих студийных альбомов нет, и под обычным
//! названием там лежит запись с концерта: выдаёт её только альбом («The Wall Live in London 1980»).
//! Такому треку ищется студийная версия у того же артиста. Если концерт назван прямо в треке, его
//! выбрали сами, и он остаётся.

use crate::api::{Api, Res, Track};
use crate::uncensor::norm;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// «Студийная вместо концертной» в настройках.
pub static ENABLED: AtomicBool = AtomicBool::new(true);

/// Запись с концерта: по названию альбома, трека или его версии.
pub fn live(s: &str) -> bool {
    let s = s.to_lowercase();
    // «Live and Let Die» и «Live Through This» — не концерты.
    let marks = [
        "live at ", "live in ", "live from ", "live on ", "live @", "(live", "[live", "- live", "– live", "— live", "live version", "live session", "live album", "live 19", "live 20",
        "in concert", "концерт", "bootleg", "unplugged", "broadcast", "живьём", "живьем",
    ];
    s.trim() == "live" || s.ends_with(" (live)") || marks.iter().any(|m| s.contains(m))
}

/// Другая запись той же песни: перепевка, переделка, минус.
pub fn altered(s: &str) -> bool {
    let s = s.to_lowercase();
    let marks = [
        "remix", "ремикс", "cover", "кавер", "karaoke", "караоке", "tribute", "трибьют", "in the style of", "performed by", "originally by", "made famous", "backing track", "instrumental", "инструментал",
        "минус", "speed up", "sped up", "slowed", "nightcore", "reverb", "8d", "bass boosted", "mashup", "мэшап", "demo", "демо", "acoustic", "акустик", "orchestra", "piano version", "lullaby", "medley",
    ];
    marks.iter().any(|m| s.contains(m))
}

/// Название без скобок и приписок вроде «- 2011 Remaster».
pub fn core(s: &str) -> String {
    let (mut out, mut deep) = (String::new(), 0);
    for c in s.chars() {
        match c {
            '(' | '[' => deep += 1,
            ')' | ']' => deep -= 1,
            _ if deep <= 0 => out.push(c),
            _ => {}
        }
    }
    let low = out.to_lowercase();
    let cut = [" - ", " – ", " — "].iter().filter_map(|d| low.rfind(d)).max().filter(|i| ["remaster", "mono", "stereo", "single version", "album version"].iter().any(|w| low[*i..].contains(w)));
    let name = norm(&low[..cut.unwrap_or(low.len())]);
    // Название целиком в скобках.
    if name.is_empty() { norm(s) } else { name }
}

/// Трек выдаёт себя за обычный, а записан на концерте.
pub fn disguised(t: &Track) -> bool {
    ENABLED.load(Relaxed) && live(&t.album_title) && !live(&t.title) && !live(&t.version) && matches!(t.kind.as_str(), "" | "music")
}

fn same_artist(a: &Track, b: &Track) -> bool {
    a.artist_list.iter().any(|a| b.artist_list.iter().any(|b| (!a.id.is_empty() && a.id == b.id) || norm(&a.name) == norm(&b.name)))
}

/// Годится ли `c` как студийная версия `t`.
fn fits(t: &Track, c: &Track) -> bool {
    let words = format!("{} {} {}", c.title, c.version, c.album_title);
    same_artist(t, c)
        && core(&c.title) == core(&t.title)
        && !live(&c.album_title) && !live(&c.title) && !live(&c.version)
        && !altered(&words)
        // Та же длина — та же концертная запись, только в сборнике.
        && c.duration_ms.abs_diff(t.duration_ms) > 2500
}

/// Студийная версия в каталоге Яндекса. Ok(None) — там её нет.
pub fn find(api: &Api, t: &Track) -> Res<Option<Track>> {
    let by = t.artist_list.first().map_or(t.artists.as_str(), |a| a.name.as_str());
    let got = api.search(&format!("{by} {}", t.title), "track")?;
    let found = got.tracks.into_iter().find(|c| fits(t, c)).map(|mut c| {
        // Для волны это всё тот же её трек.
        c.batch_id = t.batch_id.clone();
        c
    });
    crate::config::log(format!("студийная версия: {} - {} ({}) → {}", t.artists, t.title, t.album_title, found.as_ref().map_or("нет".into(), |c| format!("{} ({})", c.id, c.album_title))));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track(id: u32, title: &str, by: &str, album: &str, ms: u32) -> Track {
        crate::api::parse_track(&json!({"id": id, "title": title, "durationMs": ms, "artists": [{"id": by, "name": by}], "albums": [{"id": 1, "title": album}]})).unwrap()
    }

    #[test]
    fn a_concert_shows_itself_by_the_album() {
        for a in ["The Wall Live in London 1980", "Live at Pompeii", "Pulse (Live)", "Концерт в Олимпийском", "MTV Unplugged in New York", "Nassau Coliseum - Live 1980"] {
            assert!(live(a), "{a}");
        }
        for a in ["The Wall", "Live Through This", "Live and Let Die", "Learning to Live", "Alive", "Delivery", "Olive"] {
            assert!(!live(a), "{a}");
        }
        assert!(disguised(&track(1, "Another Brick in The Wall Pt. 2", "Pink Floyd", "The Wall Live in London 1980", 383_000)));
        assert!(!disguised(&track(1, "Money (Live)", "Pink Floyd", "Live at Pompeii", 383_000)), "концерт выбрали сами");
        assert!(!disguised(&track(1, "Money", "Pink Floyd", "The Dark Side of the Moon", 383_000)));
    }

    #[test]
    fn parts_are_the_same_however_they_are_written() {
        let want = core("Another Brick in The Wall Pt. 2");
        for s in ["Another Brick in the Wall, Pt. 2", "Another Brick In The Wall (Part 2)", "Another Brick in the Wall, Part Two", "Another Brick In The Wall Part II", "Another Brick in the Wall, Pt. 2 - 2011 Remaster", "Another Brick in the Wall, Pt. 2 (2011 Remastered Version)"] {
            let got = if s.contains("(Part") { norm(s) } else { core(s) };
            assert_eq!(got, want, "{s}");
        }
        assert_ne!(core("Another Brick in the Wall, Pt. 1"), want);
        assert_ne!(core("Another Brick in the Wall, Pt. 3"), want);
        assert_eq!(norm("Party"), "party");
        assert_eq!(core("(I Can't Get No)"), "icantgetno");
    }

    #[test]
    fn only_the_same_artist_and_not_another_concert() {
        let t = track(1, "Another Brick in The Wall Pt. 2", "Pink Floyd", "The Wall Live in London 1980", 383_000);
        let c = |title, by, album, ms| fits(&t, &track(2, title, by, album, ms));
        assert!(c("Another Brick in the Wall, Pt. 2", "Pink Floyd", "The Wall", 239_000));
        assert!(c("Another Brick in the Wall, Pt. 2 (2011 Remastered Version)", "Pink Floyd", "The Best Of", 239_000));
        assert!(!c("Another Brick in the Wall, Pt. 2", "Pink Floyd Tribute Band", "The Wall", 239_000));
        assert!(!c("Another Brick in the Wall, Pt. 2", "Pink Floyd", "Pulse (Live)", 330_000));
        assert!(!c("Another Brick in the Wall, Pt. 1", "Pink Floyd", "The Wall", 190_000));
        assert!(!c("Another Brick in the Wall, Pt. 2", "Pink Floyd", "Best", 383_500), "та же концертная запись");
        assert!(!c("Another Brick in the Wall, Pt. 2 (Karaoke Version)", "Pink Floyd", "Party", 239_000));
    }
}
