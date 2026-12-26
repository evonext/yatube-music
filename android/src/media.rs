//! Плеер в шторке уведомлений и на экране блокировки. Саму шторку ведёт MediaService.java.

use crate::config::log;
use crate::player::{Cmd, Player, Source};
use jni::objects::{GlobalRef, JClass, JObject, JValue};
use jni::sys::{jint, jlong};
use jni::{JNIEnv, NativeMethod};
use std::ffi::c_void;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const CLASS_NAME: &str = "io.github.spolzermod.yamusicrs.MediaService";

static PLAYER: OnceLock<Player> = OnceLock::new();
static WAKE: OnceLock<Sender<()>> = OnceLock::new();
static CLASS: OnceLock<GlobalRef> = OnceLock::new();

/// Что сейчас показано в шторке.
struct Shown {
    id: String,
    /// Музыка включена (в том числе пока трек грузится).
    playing: bool,
    /// Трек ещё грузится: время не идёт.
    waiting: bool,
    cover: bool,
    liked: bool,
    duration: f32,
    position: f32,
    at: Instant,
}

impl Shown {
    fn position_now(&self) -> f32 {
        if self.playing && !self.waiting {
            self.position + self.at.elapsed().as_secs_f32()
        } else {
            self.position
        }
    }
}

/// Плеер что-то поменял.
pub fn changed() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(());
    }
}

pub fn start(player: Player) {
    if !register() {
        log("шторка: MediaService не загрузился");
        return;
    }
    let _ = PLAYER.set(player.clone());
    let (tx, rx) = channel();
    let _ = WAKE.set(tx);
    std::thread::spawn(move || {
        let mut shown: Option<Shown> = None;
        let mut page = false;
        // Обложка качается отдельно: на плохой связи она держала бы и паузу, и смену трека.
        let cover: Arc<Mutex<(String, Option<Vec<u8>>)>> = Default::default();
        while rx.recv().is_ok() {
            // Плеер зовёт пачками, хватит одного обновления на пачку.
            std::thread::sleep(Duration::from_millis(150));
            while rx.try_recv().is_ok() {}
            let s = player.state();
            // Между треками `playing` на время гаснет. Для системы музыка при этом продолжается:
            // иначе служба уходила с переднего плана, отдавала фокус, и в фоне Android мог не дать
            // следующему треку включиться.
            let waiting = s.loading;
            let playing = s.playing || (waiting && !s.paused);
            let Some(t) = s.track else {
                if waiting && !s.paused {
                    continue;
                }
                if shown.take().is_some() {
                    hide();
                }
                continue;
            };
            // Шторку оригинал показывает, только когда музыку включили.
            if shown.is_none() && !playing {
                continue;
            }
            let liked = player.is_liked(&t.id);
            let same = shown.as_ref().is_some_and(|w| {
                w.id == t.id
                    && w.playing == playing
                    && w.waiting == waiting
                    && w.liked == liked
                    && w.duration == s.duration
                    && (w.position_now() - s.position).abs() < 2.0
            });
            let art = {
                let mut c = cover.lock().unwrap();
                if c.0 != t.id {
                    *c = (t.id.clone(), None);
                    if let Some(url) = t.cover_url(400) {
                        let (cover, id) = (cover.clone(), t.id.clone());
                        std::thread::spawn(move || {
                            let Some(img) = download(&url) else { return };
                            let mut c = cover.lock().unwrap();
                            if c.0 == id {
                                c.1 = Some(img);
                                drop(c);
                                changed();
                            }
                        });
                    }
                }
                c.1.clone()
            };
            // Пока грузится следующий трек, фокус звука остаётся у прежнего владельца.
            let was_page = page;
            if !waiting {
                page = s.format.starts_with("YouTube");
            }
            if same && page == was_page && shown.as_ref().is_some_and(|w| w.cover == art.is_some()) {
                continue;
            }
            update(&t.title, &t.artists, art.as_deref(), s.duration, s.position, playing, waiting, liked, page);
            shown = Some(Shown {
                id: t.id,
                playing,
                waiting,
                cover: art.is_some(),
                liked,
                duration: s.duration,
                position: s.position,
                at: Instant::now(),
            });
        }
    });
}

fn download(url: &str) -> Option<Vec<u8>> {
    let http = reqwest::blocking::Client::builder().timeout(Duration::from_secs(15)).build().ok()?;
    let resp = http.get(url).send().ok()?.error_for_status().ok()?;
    resp.bytes().ok().map(|b| b.to_vec())
}

fn register() -> bool {
    let Some(class) = load_class(CLASS_NAME, &[
        NativeMethod { name: "action".into(), sig: "(I)V".into(), fn_ptr: on_action as *mut c_void },
        NativeMethod { name: "seek".into(), sig: "(J)V".into(), fn_ptr: on_seek as *mut c_void },
    ]) else {
        return false;
    };
    let _ = CLASS.set(class);
    true
}

/// Класс приложения вместе с функциями, которые он зовёт отсюда.
pub fn load_class(name: &str, natives: &[NativeMethod]) -> Option<GlobalRef> {
    crate::sys::with_env(|env, activity| {
        let loader = env.call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
        let name = env.new_string(name)?;
        let class = env
            .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?
            .l()?;
        let class = JClass::from(class);
        env.register_native_methods(&class, natives)?;
        env.new_global_ref(&class)
    })
}

#[allow(clippy::too_many_arguments)]
fn update(title: &str, artists: &str, cover: Option<&[u8]>, duration: f32, position: f32, playing: bool, waiting: bool, liked: bool, page: bool) {
    let Some(class) = CLASS.get() else { return };
    let ok = crate::sys::with_env(|env, activity| {
        let title = env.new_string(title)?;
        let artists = env.new_string(artists)?;
        let cover = match cover {
            Some(b) => JObject::from(env.byte_array_from_slice(b)?),
            None => JObject::null(),
        };
        let class: &JClass = class.as_obj().into();
        env.call_static_method(
            class,
            "update",
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;[BJJZZZZ)V",
            &[
                JValue::Object(activity),
                JValue::Object(&title),
                JValue::Object(&artists),
                JValue::Object(&cover),
                JValue::Long((duration * 1000.0) as i64),
                JValue::Long((position * 1000.0) as i64),
                JValue::Bool(playing.into()),
                JValue::Bool(waiting.into()),
                JValue::Bool(liked.into()),
                JValue::Bool(page.into()),
            ],
        )?;
        Ok(())
    });
    if ok.is_none() {
        log("шторка: update не прошёл");
    }
}

fn hide() {
    let Some(class) = CLASS.get() else { return };
    crate::sys::with_env(|env, _| {
        let class: &JClass = class.as_obj().into();
        env.call_static_method(class, "hide", "()V", &[])?;
        Ok(())
    });
}

extern "system" fn on_action(_env: JNIEnv, _class: JClass, code: jint) {
    let Some(p) = PLAYER.get() else { return };
    let s = p.state();
    match code {
        // Без оглядки на `playing`: пауза от звонка могла прийти, пока трек грузится, и терялась.
        0 => p.send(Cmd::Resume),
        1 => p.send(Cmd::Pause),
        2 => p.send(Cmd::Next),
        3 => p.send(Cmd::Prev),
        4 => {
            if let Some(t) = s.track {
                p.send(Cmd::LikeTrack(t, None));
            }
        }
        5 => p.send(Cmd::Dislike(None)),
        6 => play_wave(p),
        _ => {}
    }
}

extern "system" fn on_seek(_env: JNIEnv, _class: JClass, ms: jlong) {
    if let Some(p) = PLAYER.get() {
        p.seek(ms as f32 / 1000.0);
    }
}

/// «Моя волна» с начала, как кнопка на главной.
fn play_wave(p: &Player) {
    p.send(Cmd::Wave(Source::Wave));
    p.send(Cmd::Resume);
}

/// Вошли в аккаунт: включить волну, если её просили, пока плеер запускался.
pub fn take_pending_wave(player: &Player) {
    let Some(class) = CLASS.get() else { return };
    let pending = crate::sys::with_env(|env, _| {
        let class: &JClass = class.as_obj().into();
        Ok(env.call_static_method(class, "takePendingWave", "()Z", &[])?.z()?)
    });
    if pending == Some(true) {
        log("«Моя волна» по внешнему запросу");
        play_wave(player);
        // Запрос пришёл извне (автозапуск): плеер открывался только чтобы подняться — уводим его в фон.
        crate::sys::with_env(|env, activity| {
            env.call_method(activity, "moveTaskToBack", "(Z)Z", &[jni::objects::JValue::Bool(1)])?;
            Ok(())
        });
    }
}
