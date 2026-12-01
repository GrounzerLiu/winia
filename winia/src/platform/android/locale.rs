//! The application's locale, as Android reports it.
//!
//! Two sources, in order: `Configuration.getLocales().get(0).toLanguageTag()`, which carries the SCRIPT
//! subtag, and the NDK configuration, which carries two-character language and region codes only. The
//! first is right more often — `zh-Hans` and `zh-Hant` are different languages to a selector — and the
//! second is the fallback when the JNI call fails, which is why the caller never has to care.

use jni::objects::{JObject, JString};
use jni::{JValue, jni_sig, jni_str};
use winit::platform::android::activity::AndroidApp;

use crate::i18n::LanguageIdentifier;

/// The tag Android currently resolves for this app, if it reports one.
pub(crate) fn current(app: &AndroidApp) -> Option<LanguageIdentifier> {
    script_aware(app).or_else(|| from_ndk_config(app))
}

/// The first entry of the activity's resolved locale list.
///
/// `toLanguageTag` yields a full BCP-47 tag (`zh-Hans-CN`), which is exactly what the i18n layer wants.
/// Every failure — an old API level, a pending Java exception, a tag the parser rejects — returns `None`
/// so the caller falls back rather than losing the locale entirely.
fn script_aware(app: &AndroidApp) -> Option<LanguageIdentifier> {
    // SAFETY: AndroidApp owns the VM handle and the activity reference for as long as it is alive.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jni::sys::jobject;
    let tag = vm
        .attach_current_thread(|env| {
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            let resources = env
                .call_method(
                    &*activity,
                    jni_str!("getResources"),
                    jni_sig!("()Landroid/content/res/Resources;"),
                    &[],
                )?
                .l()?;
            let configuration = env
                .call_method(
                    &resources,
                    jni_str!("getConfiguration"),
                    jni_sig!("()Landroid/content/res/Configuration;"),
                    &[],
                )?
                .l()?;
            let locales = env
                .call_method(
                    &configuration,
                    jni_str!("getLocales"),
                    jni_sig!("()Landroid/os/LocaleList;"),
                    &[],
                )?
                .l()?;
            let first = env
                .call_method(
                    &locales,
                    jni_str!("get"),
                    jni_sig!("(I)Ljava/util/Locale;"),
                    &[JValue::Int(0)],
                )?
                .l()?;
            let tag = env
                .call_method(
                    &first,
                    jni_str!("toLanguageTag"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            // SAFETY: the object came straight out of `call_method` as a local reference on this
            // thread's frame, and nothing else owns it.
            let tag = unsafe { JString::from_raw(env, tag.into_raw()) };
            tag.try_to_string(env)
        })
        .ok()?;
    crate::i18n::parse_locale(&tag)
}

/// The NDK configuration: two-character language and country, no script.
fn from_ndk_config(app: &AndroidApp) -> Option<LanguageIdentifier> {
    let config = app.config();
    let language = config.language()?;
    let tag = match config.country() {
        Some(country) => format!("{language}-{country}"),
        None => language,
    };
    crate::i18n::parse_locale(&tag)
}
