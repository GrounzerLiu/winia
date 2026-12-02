package com.winia;

import android.app.Activity;
import android.graphics.Rect;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityManager;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityNodeProvider;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * The Android side of winia's accessibility bridge.
 *
 * The framework tree lives in Rust; this class serves it to Android the way an
 * `AccessibilityNodeProvider` must: one `AccessibilityNodeInfo` per virtual view id, built from a flat
 * JSON snapshot (see `winia/src/platform/android/accessibility.rs`). A node's virtual id is a hash of
 * its semantic path, and the path is what an action sends back, so an action can never hit a node that
 * moved between the query and the click.
 *
 * Nothing here runs application code: actions go to the Rust queue and are applied by the frame loop.
 */
public final class WiniaAccessibility {
    /** Action codes shared with `platform/android/accessibility.rs`. */
    static final int ACTION_INVOKE = 1;
    static final int ACTION_FOCUS = 2;
    static final int ACTION_SCROLL_TO_INDEX = 3;

    static native String nativeSnapshot();
    static native boolean nativeAction(String path, int action, int index);
    static native long nativeFingerprint();

    private static Provider provider;

    private WiniaAccessibility() {
    }

    /** Run an action on a semantic path (the route an accessibility service takes). */
    public static boolean performAction(String path, int action) {
        return nativeAction(path, action, -1);
    }

    /** Install the provider on the surface that draws the app. Call once, from `onCreate`. */
    public static void attach(Activity activity) {
        if (provider != null) {
            return;
        }
        // The whole window is ours: the app draws every pixel of it, so the decor view is the node
        // a reader must descend into.
        View content = activity.getWindow().getDecorView();
        if (content == null) {
            return;
        }
        content.post(() -> {
            View host = content;
            provider = new Provider(host);
            host.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            host.setAccessibilityDelegate(new View.AccessibilityDelegate() {
                @Override
                public AccessibilityNodeProvider getAccessibilityNodeProvider(View view) {
                    return provider;
                }
            });
            provider.startWatching();
        });
    }
    /** The first SurfaceView under `view`, or `view` itself when there is none. */
    private static View findSurface(View view) {
        if (view instanceof android.view.SurfaceView) {
            return view;
        }
        if (view instanceof android.view.ViewGroup) {
            android.view.ViewGroup group = (android.view.ViewGroup) view;
            for (int i = 0; i < group.getChildCount(); i++) {
                View found = findSurface(group.getChildAt(i));
                if (found != group.getChildAt(i) || found instanceof android.view.SurfaceView) {
                    return found;
                }
            }
        }
        return view;
    }

    private static final class Provider extends AccessibilityNodeProvider {
        private final View host;
        private final Handler handler = new Handler(Looper.getMainLooper());
        private final Rect hostRect = new Rect();
        private final Map<Integer, JSONObject> nodes = new HashMap<>();
        private final Map<String, Integer> ids = new HashMap<>();
        private final List<Integer> roots = new ArrayList<>();
        private long fingerprint;

        Provider(View host) {
            this.host = host;
        }

        /** Poll the tree's fingerprint; an accessibility client is only connected when the manager says so. */
        void startWatching() {
            handler.postDelayed(new Runnable() {
                @Override
                public void run() {
                    AccessibilityManager manager =
                            (AccessibilityManager) host.getContext().getSystemService(Activity.ACCESSIBILITY_SERVICE);
                    if (manager != null && manager.isEnabled()) {
                        long current = nativeFingerprint();
                        if (current != fingerprint) {
                            fingerprint = current;
                            nodes.clear();
                            host.sendAccessibilityEvent(AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED);
                        }
                    }
                    handler.postDelayed(this, 250);
                }
            }, 500);
        }

        private void refresh() {
            long current = nativeFingerprint();
            if (current == fingerprint && !nodes.isEmpty()) {
                return;
            }
            fingerprint = current;
            nodes.clear();
            ids.clear();
            roots.clear();
            try {
                JSONObject snapshot = new JSONObject(nativeSnapshot());
                JSONArray list = snapshot.optJSONArray("nodes");
                if (list == null) {
                    return;
                }
                for (int i = 0; i < list.length(); i++) {
                    JSONObject node = list.getJSONObject(i);
                    int id = node.getInt("id");
                    nodes.put(id, node);
                    ids.put(node.getString("path"), id);
                }
                for (int i = 0; i < list.length(); i++) {
                    JSONObject node = list.getJSONObject(i);
                    String path = node.getString("path");
                    if (!path.contains(".")) {
                        roots.add(node.getInt("id"));
                    }
                }
            } catch (Exception ignored) {
                // A malformed snapshot answers an empty tree: a reader shows nothing rather than
                // crashing the app.
            }
        }

        /** The host view's screen rect (View has no getBoundsOnScreen). */
        private void hostBounds(Rect out) {
            int[] location = new int[2];
            host.getLocationOnScreen(location);
            out.set(location[0], location[1], location[0] + host.getWidth(), location[1] + host.getHeight());
        }

        private int parentOf(JSONObject node) {
            String path = node.optString("path", "");
            int cut = path.lastIndexOf('.');
            if (cut < 0) {
                return View.NO_ID;
            }
            Integer parent = ids.get(path.substring(0, cut));
            return parent == null ? View.NO_ID : parent;
        }

        @Override
        public AccessibilityNodeInfo createAccessibilityNodeInfo(int virtualViewId) {
            refresh();
            if (virtualViewId == HOST_VIEW_ID || virtualViewId == View.NO_ID) {
                AccessibilityNodeInfo root = AccessibilityNodeInfo.obtain(host);
                root.setPackageName(host.getContext().getPackageName());
                root.setClassName("android.view.ViewGroup");
                root.setSource(host);
                Rect bounds = new Rect();
                hostBounds(bounds);
                root.setBoundsInScreen(bounds);
                for (int id : roots) {
                    root.addChild(host, id);
                }
                return root;
            }
            JSONObject node = nodes.get(virtualViewId);
            if (node == null) {
                return null;
            }
            AccessibilityNodeInfo info = AccessibilityNodeInfo.obtain(host, virtualViewId);
            info.setPackageName(host.getContext().getPackageName());
            info.setClassName(node.optString("class", "android.view.View"));
            String name = node.optString("name", "");
            if (!name.isEmpty()) {
                info.setContentDescription(name);
            }
            JSONArray bounds = node.optJSONArray("bounds");
            if (bounds != null && bounds.length() == 4) {
                hostBounds(hostRect);
                int left = hostRect.left + Math.round((float) bounds.optDouble(0, 0));
                int top = hostRect.top + Math.round((float) bounds.optDouble(1, 0));
                int right = left + Math.round((float) bounds.optDouble(2, 0));
                int bottom = top + Math.round((float) bounds.optDouble(3, 0));
                info.setBoundsInScreen(new Rect(left, top, right, bottom));
            }
            info.setEnabled(node.optBoolean("enabled", true));
            info.setClickable(node.optBoolean("clickable", false));
            info.setFocusable(node.optBoolean("focusable", true));
            info.setFocused(node.optBoolean("focused", false));
            info.setSelected(node.optBoolean("selected", false));
            info.setScrollable(node.optBoolean("scrollable", false));
            if (node.optBoolean("checkable", false)) {
                info.setCheckable(true);
                info.setChecked(node.optBoolean("checked", false));
            }
            if (info.isClickable()) {
                info.addAction(AccessibilityNodeInfo.ACTION_CLICK);
            }
            info.addAction(AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS);
            info.addAction(AccessibilityNodeInfo.ACTION_FOCUS);
            int parent = parentOf(node);
            if (parent != View.NO_ID) {
                info.setParent(host, parent);
            }
            JSONArray children = node.optJSONArray("children");
            if (children != null) {
                for (int i = 0; i < children.length(); i++) {
                    info.addChild(host, children.optInt(i));
                }
            }
            info.setVisibleToUser(true);
            info.setImportantForAccessibility(true);
            return info;
        }

        @Override
        public boolean performAction(int virtualViewId, int action, Bundle arguments) {
            refresh();
            JSONObject node = nodes.get(virtualViewId);
            if (node == null) {
                return false;
            }
            String path = node.optString("path", "");
            if (action == AccessibilityNodeInfo.ACTION_CLICK) {
                return nativeAction(path, ACTION_INVOKE, -1);
            }
            if (action == AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS
                    || action == AccessibilityNodeInfo.ACTION_FOCUS) {
                return nativeAction(path, ACTION_FOCUS, -1);
            }
            return false;
        }

        @Override
        public List<AccessibilityNodeInfo> findAccessibilityNodeInfosByText(String text, int virtualViewId) {
            refresh();
            List<AccessibilityNodeInfo> found = new ArrayList<>();
            if (text == null || text.isEmpty()) {
                return found;
            }
            String needle = text.toLowerCase();
            for (Integer id : nodes.keySet()) {
                JSONObject node = nodes.get(id);
                String name = node == null ? "" : node.optString("name", "");
                if (name.toLowerCase().contains(needle)) {
                    AccessibilityNodeInfo info = createAccessibilityNodeInfo(id);
                    if (info != null) {
                        found.add(info);
                    }
                }
            }
            return found;
        }

        @Override
        public AccessibilityNodeInfo findFocus(int focus) {
            refresh();
            for (Integer id : nodes.keySet()) {
                JSONObject node = nodes.get(id);
                if (node != null && node.optBoolean("focused", false)) {
                    return createAccessibilityNodeInfo(id);
                }
            }
            return null;
        }
    }
}