//! The Android accessibility bridge's JNI entry points.
//!
//! Everything that decides WHAT to answer lives in [`crate::semantics::android`], which is host-
//! testable; this module only moves a string and two integers across the boundary. Actions are
//! queued (`semantics::request_action`) and drained by the frame loop, so no application code runs on
//! the accessibility thread.

use crate::semantics::android;
use jni::EnvUnowned;
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, jlong};

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_winia_WiniaAccessibility_nativeSnapshot<'caller>(
    mut env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
) -> JString<'caller> {
    let outcome = env.with_env(|env| -> Result<_, jni::errors::Error> {
        let json = crate::semantics::published_any()
            .map(|(_, window)| android::snapshot_json(&window))
            .unwrap_or_else(|| "{\"nodes\":[]}".to_owned());
        JString::from_str(env, json)
    });
    outcome.resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_winia_WiniaAccessibility_nativeAction(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    path: JString<'_>,
    action: jint,
    index: jint,
) -> jboolean {
    let outcome = env.with_env(|env| -> Result<_, jni::errors::Error> {
        let path: String = path.try_to_string(env)?;
        let queued = android::action_for(&path, action, index)
            .map(|(window_id, action)| crate::semantics::request_action(window_id, action));
        Ok(queued.is_some() as jboolean)
    });
    outcome.resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_winia_WiniaAccessibility_nativeFingerprint(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
) -> jlong {
    crate::semantics::published_any()
        .map(|(_, window)| android::fingerprint(&window) as jlong)
        .unwrap_or(0)
}
