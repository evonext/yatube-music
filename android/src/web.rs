//! Страница YouTube Music на Android. Сам WebView ведёт YouTubePage.java, а что ей говорить и как
//! понимать ответы, знает общий `ytmusic.rs`.

use crate::ytmusic::{closed, fail, on_message, Sink, HOME, SIGN_IN};
use jni::objects::{GlobalRef, JClass, JString, JValue};
use jni::{JNIEnv, NativeMethod};
use std::ffi::c_void;
use std::sync::OnceLock;

static CLASS: OnceLock<GlobalRef> = OnceLock::new();

pub fn open() -> Sink {
    if CLASS.get().is_none() && register().is_none() {
        // Не отсюда: вызвавший держит замок страницы.
        std::thread::spawn(|| fail("страница не загрузилась".into()));
    }
    call("script", include_str!("../../src/assets/ytmusic.js"));
    call("home", HOME);
    Box::new(|v| match v["c"].as_str().unwrap_or_default() {
        "show" => call("show", ""),
        "login" => call("show", SIGN_IN),
        "home" => call("home", HOME),
        "hide" => call("hide", ""),
        _ => call("run", &format!("window.__ya && window.__ya({v})")),
    })
}

fn call(what: &str, arg: &str) {
    let Some(class) = CLASS.get() else { return };
    crate::sys::with_env(|env, activity| {
        let (what, arg) = (env.new_string(what)?, env.new_string(arg)?);
        let class: &JClass = class.as_obj().into();
        let sig = "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;)V";
        env.call_static_method(class, "command", sig, &[JValue::Object(activity), JValue::Object(&what), JValue::Object(&arg)])?;
        Ok(())
    });
}

fn register() -> Option<()> {
    let class = crate::media::load_class("io.github.spolzermod.yamusicrs.YouTubePage", &[
        NativeMethod { name: "message".into(), sig: "(Ljava/lang/String;)V".into(), fn_ptr: message as *mut c_void },
        NativeMethod { name: "closed".into(), sig: "()V".into(), fn_ptr: on_closed as *mut c_void },
        NativeMethod { name: "failed".into(), sig: "(Ljava/lang/String;)V".into(), fn_ptr: failed as *mut c_void },
    ])?;
    let _ = CLASS.set(class);
    Some(())
}

extern "system" fn message(mut env: JNIEnv, _class: JClass, text: JString) {
    if let Ok(text) = env.get_string(&text) {
        on_message(&String::from(text));
    }
}

extern "system" fn on_closed(_env: JNIEnv, _class: JClass) {
    closed();
}

extern "system" fn failed(mut env: JNIEnv, _class: JClass, why: JString) {
    let why = env.get_string(&why).map(String::from).unwrap_or_default();
    fail(format!("Для YouTube Music нужен Android System WebView ({why})"));
}
