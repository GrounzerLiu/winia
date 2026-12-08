package com.winia;

import android.os.Bundle;

import com.google.androidgamesdk.GameActivity;
import com.winia.back.WiniaBack;

/**
 * The Activity a winia app extends.
 *
 * Everything the framework needs from the Android side lives here, so an application's own
 * activity contains only what that application does:
 *
 * ```java
 * public class MainActivity extends com.winia.WiniaActivity {
 * }
 * ```
 *
 * What this class does on the app's behalf:
 *
 * - forwards `onStart` / `onResume` / `onPause` / `onStop` / `onDestroy` to the Rust lifecycle owner,
 *   so `lifecycle_effect` sees the same five states it sees on desktop;
 * - attaches and detaches the system back bridge;
 * - keeps the legacy `onBackPressed` path in front of the back dispatcher.
 *
 * The native library is loaded by GameActivity from the manifest's `android.app.lib_name` metadata,
 * which every winia app declares - nothing here needs the app's library name.
 *
 * Event codes match `winia::runtime::lifecycle::android::event_from_code`.
 */
public class WiniaActivity extends GameActivity {
    private static final int ON_CREATE = 1;
    private static final int ON_START = 2;
    private static final int ON_RESUME = 3;
    private static final int ON_PAUSE = 4;
    private static final int ON_STOP = 5;
    private static final int ON_DESTROY = 6;

    private static native void nativeOnLifecycle(int event);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        WiniaBack.attach(this);
        // Serve the semantics tree to accessibility services (TalkBack, uiautomator, Switch Access).
        WiniaAccessibility.attach(this);
        nativeOnLifecycle(ON_CREATE);
    }

    @Override
    protected void onStart() {
        super.onStart();
        nativeOnLifecycle(ON_START);
    }

    @Override
    protected void onResume() {
        super.onResume();
        nativeOnLifecycle(ON_RESUME);
    }

    // Descending callbacks report first, then chain: the native loop is still running when the event
    // is queued, so it lands on the next pass instead of waiting for a wake a suspended loop cannot
    // deliver.
    @Override
    protected void onPause() {
        nativeOnLifecycle(ON_PAUSE);
        super.onPause();
    }

    @Override
    protected void onStop() {
        nativeOnLifecycle(ON_STOP);
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        nativeOnLifecycle(ON_DESTROY);
        WiniaBack.detach();
        super.onDestroy();
    }

    @Override
    public void onBackPressed() {
        if (WiniaBack.dispatchLegacyBack()) {
            return;
        }
        super.onBackPressed();
    }
}
