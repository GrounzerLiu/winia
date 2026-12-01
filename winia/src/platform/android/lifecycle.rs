//! The JNI entry `com.winia.WiniaActivity` calls for every Activity callback.
//!
//! This is the only Android-specific line of the lifecycle bridge: it decodes the integer and hands
//! the event to [`crate::runtime::lifecycle::notify`], which queues it for the event loop. Nothing here
//! touches state.

use jni::sys::jint;

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_winia_WiniaActivity_nativeOnLifecycle(
    _env: jni::EnvUnowned<'_>,
    _class: jni::objects::JClass<'_>,
    code: jint,
) {
    if let Some(event) = crate::runtime::lifecycle::android::event_from_code(code) {
        crate::runtime::lifecycle::notify(event);
    }
}
