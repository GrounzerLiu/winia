//! UI integration tests (real window + stdin/stdout pipe driven).
//!
//! Prerequisite: the fixture is built with the debug-server feature (tests check for the exe):
//! ```sh
//! cargo test --features debug-server --no-run
//! cargo test --test ui_test --features debug-server
//! ```
//!
//! Mechanism: the test spawns the fixture process and holds its stdin/stdout pipes — writes commands
//! (c click / s scroll / k keyboard / t tree query) → reads the tree JSON with the `TREE:` prefix
//! response → asserts (with retries — waiting for asynchronous recomposition).
//!
//! Compared with WS: zero network / zero handshake / zero framing protocol / no port conflicts — requests and responses pair naturally,
//! each process has its own pipe (tests are naturally parallel and isolated).
//!
//! Note: UI tests require a graphics environment (real window).
use winia::layout::LayoutDirection;

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::Value;

/// First-frame deadline per launch attempt, and how many attempts a launch gets: a loaded machine can
/// need far longer than a fresh one for its first frame, and a retry is much cheaper than a red suite.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(20);
const LAUNCH_ATTEMPTS: u32 = 3;

/// Default deadline for public wait/assert helpers. Callers can override it globally with
/// `set_default_timeout` or use the explicit `_timeout` variant for one call.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(5);

/// Serial lock for the whole suite: `launch` clears leftover fixtures with `taskkill`, which would
/// kill a fixture another test had just started, and several fixture windows at once interfere
/// (focus, input). Serial execution is fine — 25 cases run in ~60 s.
static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Pipe wrapper around the demo process
pub struct UiTest {
    child: Child,
    child_stdin: std::process::ChildStdin,
    /// stdout reader thread (mpsc — tree responses/log lines)
    stdout_rx: Receiver<String>,
    /// Serial lock guard (held for the whole test lifetime — prevents mutual kills/window interference)
    _serial: std::sync::MutexGuard<'static, ()>,
    tree: Value,
    /// Deadline used by the no-timeout wait/assert helpers.
    default_timeout: Duration,
    /// Window size (root node size)
    pub width: f32,
    pub height: f32,
}

/// What the `fp` command reports: how many frames the app rendered since the last `fpc`, how many of
/// them needed more than one compose+layout round, and the rounds of each frame (oldest first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramePasses {
    pub frames: u64,
    pub multi: u64,
    pub passes: Vec<u8>,
}

impl FramePasses {
    fn parse(s: &str) -> Option<Self> {
        let mut frames = None;
        let mut multi = None;
        let mut passes = Vec::new();
        for field in s.split_whitespace() {
            if let Some(v) = field.strip_prefix("frames=") {
                frames = v.parse().ok();
            } else if let Some(v) = field.strip_prefix("multi=") {
                multi = v.parse().ok();
            } else if let Some(v) = field.strip_prefix("passes=") {
                passes = v
                    .split(',')
                    .filter(|p| !p.is_empty())
                    .map(|p| p.parse().ok())
                    .collect::<Option<Vec<u8>>>()?;
            }
        }
        Some(Self {
            frames: frames?,
            multi: multi?,
            passes,
        })
    }
}

impl Drop for UiTest {
    fn drop(&mut self) {
        // Graceful shutdown: send q (force_shutdown → event loop exits) → bounded wait → kill on timeout
        let _ = self.child_stdin.write_all(b"q\n");
        let _ = self.child_stdin.flush();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if self.child.try_wait().ok().flatten().is_some() {
                break;
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl UiTest {
    /// Starts the test fixture (`tests/ui_fixtures/`, an exe built from a single `[[bin]]` — does not depend
    /// on examples; cargo test does not run the bin, it only builds it). The exe path is fixed:
    /// `target/debug/fixture_all.exe`, with the scenario name as argv[1] (`fixture_all.rs` dispatches to
    /// the corresponding module — each scenario is still an independent process, isolation unchanged; but the whole suite links skia only once,
    /// instead of one exe + one PDB per scenario).
    /// Note: holds the global serial lock (prevents taskkill mutual kills + window interference) — released on UiTest drop.
    pub fn launch(fixture: &str) -> Self {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        // Locate the fixture exe (workspace-shared target — one level above the crate directory)
        let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crate 不在 workspace 根下一级");
        let exe = workspace_root.join("target/debug").join("fixture_all.exe");
        if !exe.exists() {
            panic!(
                "fixture 未构建：请先 `cargo build --bin fixture_all --features debug-server`（exe: {}）",
                exe.display()
            );
        }
        let exe_name = "fixture_all.exe".to_string();

        // Launch, and RETRY the whole thing when the first frame does not arrive in time. A loaded
        // machine can take far longer than a fresh one to produce the first frame (measured: the app
        // ran 2.4-6x slower under 40 CPU-burning processes, and the first-frame deadline was the first
        // thing to fail in a loaded suite run), and a retry costs one process spawn instead of a red
        // suite.
        let mut last_failure = String::new();
        for attempt in 1..=LAUNCH_ATTEMPTS {
            // Clear leftovers (an interrupted or failed run can leave an orphan fixture behind, and
            // windows would pile up). Only safe while holding the serial lock — in parallel this would
            // kill each other's fixtures — and a leftover holding the exe's file lock needs a moment
            // to exit before the spawn. With one binary the kill is by image name: inside the suite the
            // serial lock guarantees a single fixture process, at the cost that a HAND-STARTED
            // `fixture_all` (or one from a second, concurrent `cargo test`) is killed too.
            let _ = Command::new("taskkill")
                .args(["/f", "/im", &exe_name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            std::thread::sleep(Duration::from_millis(500));

            let mut child = Command::new(&exe)
                .arg(fixture)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()) // logs go to stderr — consumed by the reader thread (prevents blocking)
                .spawn()
                .expect("spawn demo 失败");

            // stdout reader thread (lines → mpsc)
            let stdout = child.stdout.take().expect("stdout piped");
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                use std::io::BufRead;
                let mut reader = std::io::BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            if tx.send(line.trim_end().to_string()).is_err() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            });

            // stderr reader thread (consume to prevent blocking — logs optionally forwarded to the test stdout)
            if let Some(mut stderr) = child.stderr.take() {
                std::thread::spawn(move || {
                    use std::io::Read;
                    let mut buf = [0u8; 2048];
                    loop {
                        match stderr.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let s = String::from_utf8_lossy(&buf[..n]);
                                if std::env::var("UI_TEST_STDERR").is_ok() {
                                    eprintln!("[demo] {s}");
                                }
                            }
                        }
                    }
                });
            }

            let mut child_stdin = child.stdin.take().expect("stdin piped");

            match Self::wait_for_first_frame(&mut child, &mut child_stdin, &rx, FIRST_FRAME_TIMEOUT)
            {
                Ok(tree) => {
                    // Parse the window size (root node size)
                    let (width, height) = tree_size(&tree);
                    return Self {
                        child,
                        child_stdin,
                        stdout_rx: rx,
                        _serial,
                        tree,
                        default_timeout: DEFAULT_WAIT,
                        width,
                        height,
                    };
                }
                Err(why) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    last_failure = why;
                    if attempt < LAUNCH_ATTEMPTS {
                        eprintln!(
                            "[ui-test] fixture `{fixture}` attempt {attempt}/{LAUNCH_ATTEMPTS} failed: {last_failure} — retrying"
                        );
                    }
                }
            }
        }
        panic!(
            "fixture `{fixture}` produced no first frame in {LAUNCH_ATTEMPTS} attempts: {last_failure}"
        );
    }

    /// Wait for the first frame tree (`t` only answers once the fixture has rendered a frame).
    ///
    /// The failure reason comes back as `Err` so `launch` can retry: a loaded machine needs far longer
    /// than a fresh one for its first frame (measured 2.4-6x slower under load), and one extra process
    /// spawn is much cheaper than a red suite.
    /// Change the deadline used by every no-timeout wait helper in this test.
    pub fn set_default_timeout(&mut self, timeout: Duration) {
        self.default_timeout = timeout;
    }

    /// Builder form of [`Self::set_default_timeout`].
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.default_timeout = timeout;
        self
    }

    fn wait_for_first_frame(
        child: &mut Child,
        child_stdin: &mut std::process::ChildStdin,
        rx: &Receiver<String>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let started = Instant::now();
        let deadline = started + timeout;
        let mut tree_responses = 0u32;
        loop {
            if let Some(status) = child.try_wait().ok().flatten() {
                return Err(format!(
                    "process exited early ({status}) — check the fixture build/window env"
                ));
            }
            let (t, received) = query_tree(child_stdin, rx, Duration::from_millis(300));
            if received {
                tree_responses += 1;
            }
            if let Some(t) = t {
                // Ready = a tree with at least one window (an empty array `[]` means DEBUG_STATE has
                // not rendered yet — keep waiting).
                let has_window = t
                    .as_array()
                    .map(|arr| arr.iter().any(|w| w.get("root").is_some()))
                    .unwrap_or(false);
                if has_window {
                    // A first frame this slow means the machine is saturated; the interaction-level
                    // expectations in the suite (drags, typing, animations) may then fail on their own
                    // timing even though `launch` retried. Say so, so a red suite is readable.
                    let took = started.elapsed();
                    if took > Duration::from_secs(3) {
                        eprintln!(
                            "[ui-test] warning: the first frame took {took:?} — this machine looks loaded, timing-sensitive cases may fail"
                        );
                    }
                    return Ok(t);
                }
            }
            if Instant::now() > deadline {
                let mut buf = String::new();
                while let Ok(line) = rx.try_recv() {
                    buf.push_str(&line);
                    buf.push('\n');
                }
                let alive = child.try_wait().ok().flatten().is_none();
                return Err(format!(
                    "no first frame within {timeout:?}. alive={alive}, TREE responses={tree_responses}, stdout so far: {}",
                    if buf.is_empty() {
                        "(empty)"
                    } else {
                        &buf[..buf.len().min(300)]
                    }
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Sends one command (stdin write — no response; commands are processed asynchronously, assertions rely on expect_* polling)
    pub fn send(&mut self, cmd: &str) {
        let _ = self.child_stdin.write_all(cmd.as_bytes());
        let _ = self.child_stdin.write_all(b"\n");
        let _ = self.child_stdin.flush();
    }

    /// Click coordinates (scene coordinates)
    pub fn click(&mut self, x: f32, y: f32) {
        self.send(&format!("c {} {}", x as i32, y as i32));
        std::thread::sleep(Duration::from_millis(150));
    }

    /// Real pointer click: down + up in place, i.e. the path a physical click takes (`tap_pointer_down` → `gesture_down`),
    /// **not** the synthetic debug `c` command. The two have one observable difference: any test where "this click should not steal focus" must
    /// use this one: the debug click by design focuses the deepest focusable node on the hit path (so that a following `k <char>`
    /// has a target), while the real path leaves focusing to the component itself.
    pub fn tap(&mut self, x: f32, y: f32) {
        self.send(&format!("d {} {}", x as i32, y as i32));
        std::thread::sleep(Duration::from_millis(40));
        self.send(&format!("u {} {}", x as i32, y as i32));
        std::thread::sleep(Duration::from_millis(150));
    }

    /// Press/move/release (drag selection)
    pub fn drag(&mut self, x1: f32, y1: f32, x2: f32, y2: f32) {
        self.send(&format!("d {} {}", x1 as i32, y1 as i32));
        let steps = 8;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let x = x1 + (x2 - x1) * t;
            let y = y1 + (y2 - y1) * t;
            self.send(&format!("m {} {}", x as i32, y as i32));
            std::thread::sleep(Duration::from_millis(20));
        }
        self.send(&format!("u {} {}", x2 as i32, y2 as i32));
        std::thread::sleep(Duration::from_millis(100));
    }

    /// A fast vertical drag: pointer down at `(x, y_from)`, steps of a few px with a 2ms pause each, then
    /// release — a gesture that ends with real velocity, so the app follows it with a FLING.
    ///
    /// [`Self::drag`] sleeps 20ms per step, which can be slow enough that the release flings nothing at
    /// all; a test about momentum has to use this one or it passes without exercising anything.
    pub fn fling_inside(&mut self, x: f32, y_from: f32, y_to: f32) {
        let steps = 16;
        self.send(&format!("d {} {}", x as i32, y_from as i32));
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let y = y_from + (y_to - y_from) * t;
            self.send(&format!("m {} {}", x as i32, y as i32));
            std::thread::sleep(Duration::from_millis(2));
        }
        self.send(&format!("u {} {}", x as i32, y_to as i32));
    }

    /// Keyboard input (Key name — winit naming)
    pub fn key(&mut self, key: &str) {
        self.send(&format!("k {key}"));
        std::thread::sleep(Duration::from_millis(80));
    }

    /// Scroll (dy; use scroll_delta for horizontal)
    pub fn scroll(&mut self, dy: f32) {
        self.send(&format!("s {}", dy as i32));
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Scroll (two-axis: dx dy)
    pub fn scroll_delta(&mut self, dx: f32, dy: f32) {
        self.send(&format!("s {} {}", dx as i32, dy as i32));
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Simulates a window resize (w <width> <height> command — logical pixels, goes through the real
    /// request_surface_size → SurfaceResized event path)
    pub fn resize(&mut self, w: f32, h: f32) {
        self.send(&format!("w {} {}", w as i32, h as i32));
        let deadline = Instant::now() + self.default_timeout;
        loop {
            self.refresh();
            if (self.width - w).abs() < 1.0 && (self.height - h).abs() < 1.0 {
                return;
            }
            if Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Compose+layout rounds of each frame the app rendered since the last [`Self::clear_frame_passes`],
    /// oldest first (`fp`). This is the only observable that separates "one frame that caught up with its
    /// own measurement" (a 2) from "two frames of one round each" (the one-frame lag): a tree query is
    /// answered after those frames have passed, so it cannot tell the two apart.
    pub fn frame_passes(&mut self) -> Option<FramePasses> {
        if self.child_stdin.write_all(b"fp\n").is_err() || self.child_stdin.flush().is_err() {
            return None;
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match self.stdout_rx.recv_timeout(remaining) {
                Ok(line) => {
                    if let Some(rest) = line.strip_prefix("FRAME_PASSES:") {
                        return FramePasses::parse(rest);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    /// The running animations right now (`al`): one `ANIM:` line per motion, whose `state=`, `spec=` and
    /// `value=a->b` fields say which value is moving and between what. Read synchronously like
    /// [`Self::frame_passes`], and with no motions running the answer is just the `ANIMATIONS:0` header.
    pub fn animations(&mut self) -> Vec<String> {
        self.send("al");
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut expected: Option<usize> = None;
        let mut out = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return out;
            }
            match self.stdout_rx.recv_timeout(remaining) {
                Ok(line) => {
                    if let Some(rest) = line.strip_prefix("ANIMATIONS:") {
                        expected = rest.trim().parse::<usize>().ok();
                        if expected == Some(0) {
                            return out;
                        }
                    } else if let Some(rest) = line.strip_prefix("ANIM:") {
                        out.push(rest.trim().to_string());
                        if expected.is_some_and(|n| out.len() >= n) {
                            return out;
                        }
                    }
                }
                Err(_) => return out,
            }
        }
    }

    /// `fpc` — forget the recorded frames, so the next reading starts at the input under test (the first
    /// frame renders too, and it converges as well).
    pub fn clear_frame_passes(&mut self) {
        self.send("fpc");
    }

    /// Queries the latest tree JSON (write t → read the TREE: response; returns None on timeout/no window)
    pub fn tree(&mut self) -> Option<Value> {
        let (t, _) = query_tree(
            &mut self.child_stdin,
            &self.stdout_rx,
            Duration::from_secs(2),
        );
        if let Some(t) = t {
            // Only a tree with at least one window counts as valid (empty array `[]` = not rendered)
            let has_window = t
                .as_array()
                .map(|arr| arr.iter().any(|w| w.get("root").is_some()))
                .unwrap_or(false);
            if has_window {
                self.tree = t.clone();
                let (w, h) = tree_size(&t);
                self.width = w;
                self.height = h;
                return Some(t);
            }
        }
        None
    }

    /// Refreshes the tree (recorded into self.tree)
    pub fn refresh(&mut self) {
        if let Some(t) = self.tree() {
            self.tree = t;
        }
    }

    /// One pixel of the CURRENT frame — `(frame_w, frame_h, r, g, b, a)` — in FRAME (physical)
    /// coordinates; `None` when no frame could be captured or the point is outside it.
    ///
    /// A frame is captured only on request (`r`), and the capture lands on the next rendered frame, so
    /// this asks and waits rather than reading whatever the last capture happened to be. The binary `p`
    /// frame only travels over the WebSocket; `px` is its text form, which is what this line-based
    /// channel can carry — and the only way a UI test can see something the layout tree cannot name
    /// (a theme-derived color is resolved at build time, and every `bg(...)` in the tree is `<dynamic>`).
    pub fn pixel(&mut self, x: u32, y: u32) -> Option<(u32, u32, u8, u8, u8, u8)> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            self.send("r");
            std::thread::sleep(Duration::from_millis(120)); // let the next frame render and be captured
            self.send(&format!("px {x} {y}"));
            if let Some(line) = self.read_prefixed_line("PIXEL:", Duration::from_millis(800))
                && let Some((w, h, rx, ry, rgba)) =
                    line.strip_prefix("PIXEL:").and_then(parse_pixel_line)
            {
                // The reply names the point it answered; a read that timed out leaves its line in the
                // channel, and the next call would otherwise take that answer for its own.
                if (rx, ry) == (x, y) {
                    return Some((w, h, rgba.0, rgba.1, rgba.2, rgba.3));
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
        }
    }

    /// The pixel at the CENTRE of the current frame — `(r, g, b, a)`. The one point whose frame
    /// coordinates need no scale-factor arithmetic: a frame pixel is physical, and a test's other
    /// coordinates are logical.
    pub fn centre_pixel(&mut self) -> Option<(u8, u8, u8, u8)> {
        let (w, h) = self.frame_size()?;
        self.pixel(w / 2, h / 2)
            .map(|(_, _, r, g, b, a)| (r, g, b, a))
    }

    /// The semantics snapshot of the last rendered frame — the same JSON the `sem` command answers
    /// with: `{"main":[…] ,"overlays":[{"id":N,"tree":[…]}]}`, where each element carries its role,
    /// name, state and bounds.
    ///
    /// This is what a screen reader would be told. It is published once per frame (like the tree
    /// JSON), so a read right after a click can land before the frame that reflects it: requests are
    /// retried until `wait` accepts the snapshot or `timeout` expires, and the last one is returned
    /// either way for the caller to assert on.
    pub fn semantics_until(
        &mut self,
        timeout: Duration,
        mut wait: impl FnMut(&serde_json::Value) -> bool,
    ) -> Option<serde_json::Value> {
        let deadline = Instant::now() + timeout;
        let mut last = None;
        loop {
            self.send("sem");
            if let Some(line) = self.read_prefixed_line("SEMANTICS:", Duration::from_millis(800))
                && let Ok(value) =
                    serde_json::from_str::<serde_json::Value>(line.trim_start_matches("SEMANTICS:"))
            {
                if wait(&value) {
                    return Some(value);
                }
                last = Some(value);
            }
            if Instant::now() >= deadline {
                return last;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }

    /// The semantics snapshot as it stands now.
    pub fn semantics(&mut self) -> Option<serde_json::Value> {
        self.semantics_until(Duration::from_millis(600), |_| true)
    }

    /// Frame (physical) size of the current frame. Asked for as an OUT-OF-FRAME point, whose reply carries
    /// the size without a second request answering a different question than `centre_pixel` asked.
    pub fn frame_size(&mut self) -> Option<(u32, u32)> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            self.send("r");
            std::thread::sleep(Duration::from_millis(120));
            self.send(&format!("px {OUT_OF_FRAME} {OUT_OF_FRAME}"));
            if let Some(line) = self.read_prefixed_line("PIXEL:", Duration::from_millis(800))
                && let Some(size) = line.strip_prefix("PIXEL:").and_then(parse_frame_size)
            {
                return Some(size);
            }
            if Instant::now() >= deadline {
                return None;
            }
        }
    }

    /// The centre pixel's luma (0 = black, 255 = white), re-read until it satisfies `pred` or `timeout`
    /// expires — a theme change lands on a later frame than the click that caused it.
    ///
    /// `None` means NO pixel could be read at all (an unreachable or broken capture path): a caller must
    /// not read that as "the pixel is black", which is what a sentinel like `-1.0` invited. `Some` carries
    /// the luma that satisfied `pred`, or the last one seen when it never did.
    pub fn wait_centre_luma(&mut self, pred: impl Fn(f32) -> bool) -> Option<f32> {
        self.wait_centre_luma_timeout(self.default_timeout, pred)
    }

    pub fn wait_centre_luma_timeout(
        &mut self,
        timeout: Duration,
        pred: impl Fn(f32) -> bool,
    ) -> Option<f32> {
        let deadline = Instant::now() + timeout;
        let mut last: Option<f32> = None;
        loop {
            if let Some((r, g, b, _)) = self.centre_pixel() {
                let l = luma(r, g, b);
                last = Some(l);
                if pred(l) {
                    return last;
                }
            }
            if Instant::now() >= deadline {
                return last;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The pixel at a LOGICAL point — the coordinates the tree and the click helpers use. A frame pixel is
    /// physical, so the point is scaled by the frame-to-window ratio (a popup's rect, for instance, only
    /// exists in window coordinates).
    pub fn pixel_at_logical(&mut self, x: f32, y: f32) -> Option<(u8, u8, u8, u8)> {
        let (fw, fh) = self.frame_size()?;
        if self.width <= 0.0 || self.height <= 0.0 {
            return None;
        }
        let sx = fw as f32 / self.width;
        let sy = fh as f32 / self.height;
        self.pixel((x * sx) as u32, (y * sy) as u32)
            .map(|(_, _, r, g, b, a)| (r, g, b, a))
    }

    /// Several logical points from ONE captured frame: `r` once, then one `px` read per point, which
    /// returns pixels of the SAME frame (a capture is only replaced by the next `r`).
    ///
    /// That is what makes an animation observable: [`Self::pixel_at_logical`] — and `pixel` under it —
    /// captures and sleeps 120ms PER CALL, so two points read through it land in different frames, and a
    /// 200ms scale animation is over by the second read.
    pub fn pixels_at_logical(&mut self, points: &[(f32, f32)]) -> Vec<Option<(u8, u8, u8, u8)>> {
        let Some((fw, fh)) = self.frame_size() else {
            return vec![None; points.len()];
        };
        if self.width <= 0.0 || self.height <= 0.0 {
            return vec![None; points.len()];
        }
        self.pixels_at_logical_scaled(points, fw as f32 / self.width, fh as f32 / self.height)
    }

    /// [`Self::pixels_at_logical`] with the frame scale supplied by the caller.
    ///
    /// A capture that has to land in a specific moment needs this: `frame_size` captures and sleeps 120ms
    /// of its own, which for a 200ms animation is most of it. Read the scale once, then measure.
    pub fn pixels_at_logical_scaled(
        &mut self,
        points: &[(f32, f32)],
        sx: f32,
        sy: f32,
    ) -> Vec<Option<(u8, u8, u8, u8)>> {
        let phys: Vec<(u32, u32)> = points
            .iter()
            .map(|(x, y)| ((x * sx) as u32, (y * sy) as u32))
            .collect();
        // Ask for the capture, then WAIT for the frame it captures to have been rendered — the frame
        // counters are the only synchronisation available. A fixed sleep here is what made a held-press
        // ripple read the previous (unpressed) frame under parallel test load.
        self.send("fpc");
        self.send("r");
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match self.frame_passes() {
                Some(p) if p.frames >= 1 => break,
                Some(_) => std::thread::sleep(Duration::from_millis(5)),
                None => break,
            }
        }
        phys.iter()
            .map(|(x, y)| {
                self.send(&format!("px {x} {y}"));
                self.read_prefixed_line("PIXEL:", Duration::from_millis(800))
                    .and_then(|line| line.strip_prefix("PIXEL:").and_then(parse_pixel_line))
                    .filter(|(_, _, rx, ry, _)| (*rx, *ry) == (*x, *y))
                    .map(|(_, _, _, _, (r, g, b, a))| (r, g, b, a))
            })
            .collect()
    }

    /// Like [`UiTest::pixel_at_logical`], at a logical point: `None` means no pixel could be read at all,
    /// `Some` carries the luma that satisfied `pred` or the last one seen.
    pub fn wait_pixel_luma(&mut self, x: f32, y: f32, pred: impl Fn(f32) -> bool) -> Option<f32> {
        self.wait_pixel_luma_timeout(x, y, self.default_timeout, pred)
    }

    pub fn wait_pixel_luma_timeout(
        &mut self,
        x: f32,
        y: f32,
        timeout: Duration,
        pred: impl Fn(f32) -> bool,
    ) -> Option<f32> {
        let deadline = Instant::now() + timeout;
        let mut last: Option<f32> = None;
        loop {
            if let Some((r, g, b, _)) = self.pixel_at_logical(x, y) {
                let l = luma(r, g, b);
                last = Some(l);
                if pred(l) {
                    return last;
                }
            }
            if Instant::now() >= deadline {
                return last;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Read one line from the fixture's stdout, skipping lines that do not carry `prefix` (device logs
    /// share the pipe) until `timeout`. A line that arrives after the timeout is left for the next call,
    /// which is why [`UiTest::pixel`] checks the point a reply names.
    fn read_prefixed_line(&mut self, prefix: &str, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match self.stdout_rx.recv_timeout(remaining) {
                Ok(line) => {
                    if line.starts_with(prefix) {
                        return Some(line);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    /// Walks the tree depth-first and collects all mod description texts
    pub fn all_texts(&self) -> Vec<String> {
        let mut out = Vec::new();
        collect_texts(&self.tree, &mut out);
        out
    }

    /// The `mod` strings of the POPUP entries only. `all_texts` covers the main tree, so popup content
    /// (a dialog's message, an expanded panel's rows) needs its own accessor to be asserted on.
    pub fn overlay_texts(&self) -> Vec<String> {
        let mut out = Vec::new();
        for_each_window_scoped(&self.tree, true, |_id, _ox, _oy, root| {
            collect_texts_of(root, &mut out)
        });
        out
    }

    /// Asserts that `text` appears among popup entries (with retries)
    pub fn expect_overlay_text(&mut self, text: &str) {
        self.expect_overlay_text_timeout(text, self.default_timeout);
    }

    /// Asserts that `text` appears among popup entries (with timeout) — same semantics as `expect_text_timeout`, but only looks at popup layers.
    pub fn expect_overlay_text_timeout(&mut self, text: &str, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            self.refresh();
            let all = self.overlay_texts();
            if all.iter().any(|t| t.contains(text)) {
                return;
            }
            if Instant::now() > deadline {
                panic!(
                    "popup entries never showed `{text}` ({timeout:?}). Popup texts: {}",
                    all.join(" | ")
                );
            }
            std::thread::sleep(Duration::from_millis(120));
        }
    }

    /// Extracts all mod texts from the tree (for use in click_until closures)
    pub fn tree_texts(tree: &serde_json::Value) -> Vec<String> {
        let mut out = Vec::new();
        collect_texts(tree, &mut out);
        out
    }

    /// Number of windows in the current tree (multi-window tree; main window only — overlay entries not counted,
    /// use overlay_count for popup assertions)
    pub fn window_count(&self) -> usize {
        self.tree
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|w| w.get("root").is_some() && w.get("overlay").is_none())
                    .count()
            })
            .unwrap_or(0)
    }

    /// Number of top-level popup layers currently open (accumulated across all windows; 0 = no Popup/Dialog left)
    pub fn overlay_count(&self) -> usize {
        self.tree
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|w| w.get("root").is_some() && w.get("overlay").is_some())
                    .count()
            })
            .unwrap_or(0)
    }

    /// Finds the first window node via the stable `Modifier::test_tag` and returns (abs_x, abs_y, width, height).
    pub fn find_tag(&self, tag: &str) -> Option<(f32, f32, f32, f32)> {
        find_node_tag(&self.tree, tag)
    }

    /// Clicks the stable tag node. Focus and input results are verified by the caller's scenario assertions.
    /// Size `(w, h)` of the node carrying `tag`, if the tree has it.
    ///
    /// `find_tag` gives the origin and size of a clickable box; a test that asserts on a
    /// component's own measured size (rather than clicking it) needs just the size.
    pub fn find_tag_size(&self, tag: &str) -> Option<(f32, f32)> {
        find_node_tag(&self.tree, tag).map(|(_, _, w, h)| (w, h))
    }

    pub fn click_tag(&mut self, tag: &str) {
        let (x, y, w, h) = self
            .find_tag(tag)
            .unwrap_or_else(|| panic!("找不到 tag `{tag}`"));
        self.click(x + w / 2.0, y + h / 2.0);
        std::thread::sleep(Duration::from_millis(120));
    }

    /// Queries the focus state of the tag node in the main window.
    pub fn tag_is_focused(&mut self, tag: &str) -> bool {
        self.refresh();
        node_tag_is_focused(&self.tree, tag)
    }

    /// Tags of every node the tree shows as focused, across the main tree and every overlay entry.
    ///
    /// The framework keeps ONE visible focus: a layer that is not the keyboard owner remembers where
    /// its focus was in a slot key, not in the tree, so a test can assert this list has exactly one
    /// entry whenever something is focused — two entries mean a layer is drawing a ring it should
    /// not be showing (or the single-owner rule broke).
    pub fn focused_tags(&mut self) -> Vec<String> {
        self.refresh();
        let mut out = Vec::new();
        // Both sides of the split: `for_each_window_scoped` visits either the main-tree entries or
        // the popup entries, and this assertion is about every layer at once.
        for overlay_only in [false, true] {
            for_each_window_scoped(&self.tree, overlay_only, |_, _, _, root| {
                collect_focused_tags(root, &mut out);
            });
        }
        out
    }

    /// Find a tag inside the POPUP entries, in WINDOW coordinates. Main-tree lookups skip
    /// popups on purpose, so popup content needs its own entry point; a popup node's tree
    /// coordinates are layer-local, and this adds that layer's screen origin.
    pub fn find_tag_in_overlay(&self, tag: &str) -> Option<(f32, f32, f32, f32)> {
        find_node_tag_in_overlay(&self.tree, tag)
    }

    /// The vertical scroll offset of a tagged scroll container in a popup entry (see
    /// [`overlay_scroll_offset`]). Callers must `refresh()`/`tree()` first.
    pub fn overlay_scroll_offset(&self, tag: &str) -> Option<f32> {
        overlay_scroll_offset(&self.tree, tag)
    }

    /// The rect of a node in a popup entry by its text (see [`overlay_text_rect`]). Callers must
    /// `refresh()`/`tree()` first.
    pub fn overlay_text_rect(&self, text: &str) -> Option<(f32, f32, f32, f32)> {
        overlay_text_rect(&self.tree, text)
    }

    /// Wait until a tag in the MAIN tree holds focus, refreshing until it does or the timeout runs out.
    ///
    /// A key event is processed on the app's next frame, so checking immediately after `key(...)` races it —
    /// which is how a focus test passed alone and failed under the full suite's parallel load.
    pub fn wait_until_focus(&mut self, tag: &str) -> bool {
        self.wait_until_focus_timeout(tag, self.default_timeout)
    }

    pub fn wait_until_focus_timeout(&mut self, tag: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.tag_is_focused(tag) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// [`Self::wait_until_focus`] for a tag inside the popup entries.
    pub fn wait_until_overlay_focus(&mut self, tag: &str) -> bool {
        self.wait_until_overlay_focus_timeout(tag, self.default_timeout)
    }

    pub fn wait_until_overlay_focus_timeout(&mut self, tag: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.overlay_tag_is_focused(tag) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Click a tag inside the popup entries.
    pub fn click_overlay_tag(&mut self, tag: &str) {
        let (x, y, w, h) = self
            .find_tag_in_overlay(tag)
            .unwrap_or_else(|| panic!("no popup entry carries the tag `{tag}`"));
        self.click(x + w / 2.0, y + h / 2.0);
        std::thread::sleep(Duration::from_millis(120));
    }

    /// Whether the tag inside the popup entries is focused.
    pub fn overlay_tag_is_focused(&mut self, tag: &str) -> bool {
        self.refresh();
        node_tag_is_focused_in_overlay(&self.tree, tag)
    }

    /// Finds the first node in the tree whose mod contains `label` and returns (abs_x, abs_y, width, height).
    /// ⚠ Reliable only for the main window (debug-injected events only affect the main window) — use `find_in_window` for multi-window.
    pub fn find(&self, label: &str) -> Option<(f32, f32, f32, f32)> {
        find_node(&self.tree, label)
    }

    /// Finds a node within the specified window (precise multi-window targeting)
    pub fn find_in_window(&self, window_id: u64, label: &str) -> Option<(f32, f32, f32, f32)> {
        find_node_in_window(&self.tree, window_id, label)
    }

    /// Asserts that `text` appears in the tree (with retries — waiting for async recomposition/animation)
    pub fn expect_text(&mut self, text: &str) {
        self.expect_text_timeout(text, self.default_timeout);
    }

    pub fn expect_text_timeout(&mut self, text: &str, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            self.refresh();
            if self.all_texts().iter().any(|t| t.contains(text)) {
                return;
            }
            if Instant::now() > deadline {
                let all = self.all_texts();
                panic!(
                    "超时未见文本 `{text}`（{timeout:?}）。当前文本: {}",
                    all.join(" | ")
                );
            }
            std::thread::sleep(Duration::from_millis(120));
        }
    }

    /// Clicks and polls `until` (latest tree state) within timeout; when the click is lost (debug render break —
    /// RedrawRequested occasionally never arrives and the tree does not refresh), the click is retried automatically, up to 3 times.
    pub fn click_until(&mut self, x: f32, y: f32, until: impl FnMut(&serde_json::Value) -> bool) {
        let timeout = self.default_timeout;
        self.click_until_timeout(x, y, timeout, until);
    }

    pub fn click_until_timeout(
        &mut self,
        x: f32,
        y: f32,
        timeout: Duration,
        mut until: impl FnMut(&serde_json::Value) -> bool,
    ) {
        for attempt in 0..3 {
            self.click(x, y);
            let deadline = Instant::now() + timeout;
            loop {
                let tree = self.tree().expect("树查询失败（进程退出或树为空）");
                if until(&tree) {
                    return;
                }
                if Instant::now() > deadline {
                    break; // did not take effect this round — retry the click
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            if attempt == 2 {
                panic!("点击 3 次均未满足条件（渲染断持续）");
            }
            eprintln!("[ui-test] 点击未生效（第 {} 次）——重试", attempt + 1);
        }
    }

    /// Send a named key and wait for `expect` to show up, retrying the key itself.
    ///
    /// A loaded machine drops key events the way it drops clicks (see `click_until`), and a focus
    /// hand-off lands on a LATER frame than the value change that triggered it — so a test that sends
    /// an arrow right after a press can be talking to a window that has nothing focused yet.
    pub fn key_until(&mut self, key: &str, expect: &str) {
        let timeout = self.default_timeout;
        self.key_until_timeout(key, expect, timeout);
    }

    pub fn key_until_timeout(&mut self, key: &str, expect: &str, timeout: Duration) {
        for attempt in 0..3 {
            self.send(&format!("k {key}"));
            let deadline = Instant::now() + timeout;
            loop {
                self.refresh();
                if self.all_texts().iter().any(|t| t.contains(expect)) {
                    return;
                }
                if Instant::now() > deadline {
                    break; // this attempt did not take — send the key again
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if attempt == 2 {
                panic!("`k {key}` did not produce `{expect}` in 3 attempts (rendering stalled)");
            }
            eprintln!(
                "[ui-test] `k {key}` did not take (attempt {}) — retrying",
                attempt + 1
            );
        }
    }

    /// Asserts that `text` does not appear in the tree
    pub fn expect_no_text(&mut self, text: &str) {
        self.refresh();
        let all = self.all_texts();
        assert!(
            !all.iter().any(|t| t.contains(text)),
            "不应出现文本 `{text}`。当前文本: {}",
            all.join(" | ")
        );
    }

    /// Asserts the total number of tree nodes (exact)
    pub fn expect_node_count(&mut self, count: usize) {
        self.refresh();
        let n = count_nodes(&self.tree);
        assert_eq!(n, count, "节点数不符");
    }

    /// Select the window that subsequent injected input targets ('target <id>'). The default is 0,
    /// the main window. This changes input routing only; tree queries still return every window.
    pub fn select_window(&mut self, window_id: u64) {
        self.send(&format!("target {window_id}"));
    }

    /// Override the ambient layout direction for the next composition (debug-server only).
    pub fn set_layout_direction(&mut self, direction: LayoutDirection) {
        let value = match direction {
            LayoutDirection::Ltr => "ltr",
            LayoutDirection::Rtl => "rtl",
        };
        self.send(&format!("dir {value}"));
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Restore the direction provided by the theme/composition locals.
    pub fn clear_layout_direction(&mut self) {
        self.send("dir auto");
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Type a text value through the debug Text event (not one 'k' per character).
    pub fn type_text(&mut self, text: &str) {
        self.send(&format!("text {text}"));
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Move focus to the next focusable node through the real Tab traversal rule.
    pub fn focus_next(&mut self) {
        self.send("focus_next");
        std::thread::sleep(Duration::from_millis(100));
    }

    /// Focus a node by its tree id.
    pub fn request_focus(&mut self, node_id: u64) {
        self.send(&format!("request_focus {node_id}"));
        std::thread::sleep(Duration::from_millis(100));
    }

    /// The tree id of the first node carrying 'tag', if it is currently in the tree.
    pub fn tag_node_id(&mut self, tag: &str) -> Option<u64> {
        self.refresh();
        find_node_tag_id(&self.tree, tag)
    }

    /// Hover (pointer move with no button) at scene coordinates.
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.send(&format!("m {} {}", x as i32, y as i32));
        std::thread::sleep(Duration::from_millis(50));
    }

    pub fn hover(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
    }

    pub fn press(&mut self, x: f32, y: f32) {
        self.send(&format!("d {} {}", x as i32, y as i32));
        std::thread::sleep(Duration::from_millis(40));
    }

    pub fn release(&mut self, x: f32, y: f32) {
        self.send(&format!("u {} {}", x as i32, y as i32));
        std::thread::sleep(Duration::from_millis(80));
    }

    /// Press, hold without moving, then release.
    pub fn long_press(&mut self, x: f32, y: f32, hold: Duration) {
        self.press(x, y);
        std::thread::sleep(hold);
        self.release(x, y);
    }

    /// Two taps inside the framework's 300 ms double-tap window.
    pub fn double_tap(&mut self, x: f32, y: f32) {
        self.tap(x, y);
        std::thread::sleep(Duration::from_millis(60));
        self.tap(x, y);
    }

    /// The stdin 'swipe' command: down, evenly spaced moves, up. The stdin form queues all moves
    /// synchronously; use drag/fling_inside when the gesture needs timing.
    pub fn swipe(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, steps: usize) {
        self.send(&format!(
            "swipe {} {} {} {} {}",
            x1 as i32, y1 as i32, x2 as i32, y2 as i32, steps
        ));
        std::thread::sleep(Duration::from_millis(150));
    }

    pub fn tap_tag(&mut self, tag: &str) {
        let (x, y, w, h) = self.expect_tag(tag);
        self.tap(x + w / 2.0, y + h / 2.0);
    }

    pub fn drag_tag(&mut self, tag: &str, dx: f32, dy: f32) {
        let (x, y, w, h) = self.expect_tag(tag);
        let cx = x + w / 2.0;
        let cy = y + h / 2.0;
        self.drag(cx, cy, cx + dx, cy + dy);
    }

    /// Wait until 'tag' exists in the main tree, returning its current rect.
    pub fn wait_for_tag(&mut self, tag: &str) -> Option<(f32, f32, f32, f32)> {
        self.wait_for_tag_timeout(tag, self.default_timeout)
    }

    pub fn wait_for_tag_timeout(
        &mut self,
        tag: &str,
        timeout: Duration,
    ) -> Option<(f32, f32, f32, f32)> {
        let deadline = Instant::now() + timeout;
        loop {
            self.refresh();
            if let Some(rect) = self.find_tag(tag) {
                return Some(rect);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Assert that a tag exists now; returns its rect.
    pub fn expect_tag(&mut self, tag: &str) -> (f32, f32, f32, f32) {
        self.wait_for_tag(tag)
            .unwrap_or_else(|| panic!("tag {tag} never appeared; texts: {:?}", self.all_texts()))
    }

    pub fn expect_no_tag(&mut self, tag: &str) {
        self.refresh();
        assert!(
            self.find_tag(tag).is_none(),
            "tag {tag} should be absent, rect: {:?}",
            self.find_tag(tag)
        );
    }

    /// Assert a tag's rect with a per-component tolerance.
    pub fn expect_tag_rect(&mut self, tag: &str, expected: (f32, f32, f32, f32), tolerance: f32) {
        let actual = self.expect_tag(tag);
        let fields = [
            ("x", actual.0, expected.0),
            ("y", actual.1, expected.1),
            ("w", actual.2, expected.2),
            ("h", actual.3, expected.3),
        ];
        for (name, got, want) in fields {
            assert!(
                (got - want).abs() <= tolerance,
                "tag {tag} {name}: expected {want} +/-{tolerance}, got {got} (rect {actual:?})"
            );
        }
    }

    pub fn expect_tag_size(&mut self, tag: &str, expected: (f32, f32), tolerance: f32) {
        let actual = self.expect_tag(tag);
        assert!(
            (actual.2 - expected.0).abs() <= tolerance
                && (actual.3 - expected.1).abs() <= tolerance,
            "tag {tag} size: expected {expected:?} +/-{tolerance}, got ({}, {})",
            actual.2,
            actual.3
        );
    }

    pub fn expect_tag_position(&mut self, tag: &str, expected: (f32, f32), tolerance: f32) {
        let actual = self.expect_tag(tag);
        assert!(
            (actual.0 - expected.0).abs() <= tolerance
                && (actual.1 - expected.1).abs() <= tolerance,
            "tag {tag} position: expected {expected:?} +/-{tolerance}, got ({}, {})",
            actual.0,
            actual.1
        );
    }

    /// Exact text match on the text(...) modifier, rather than expect_text's substring test.
    pub fn expect_text_exact(&mut self, text: &str) {
        self.refresh();
        let needle = format!("text({text})");
        let all = self.all_texts();
        assert!(
            all.iter()
                .any(|m| m.split('|').any(|part| part.trim() == needle)),
            "exact text {text} not found; current modifiers: {}",
            all.join(" | ")
        );
    }

    pub fn expect_text_count(&mut self, text: &str, count: usize) {
        self.refresh();
        let needle = format!("text({text})");
        let actual = self
            .all_texts()
            .iter()
            .flat_map(|m| m.split('|'))
            .filter(|part| part.trim() == needle)
            .count();
        assert_eq!(actual, count, "text {text} count");
    }

    pub fn expect_no_overlay_text(&mut self, text: &str) {
        self.refresh();
        let all = self.overlay_texts();
        assert!(
            !all.iter().any(|t| t.contains(text)),
            "popup entries should not show {text}; got: {}",
            all.join(" | ")
        );
    }

    pub fn expect_focused(&mut self, tag: &str) {
        let focused = self.focused_tags();
        assert!(
            focused.iter().any(|t| t == tag),
            "expected {tag} focused, focused: {focused:?}"
        );
    }

    pub fn expect_only_focused(&mut self, tag: &str) {
        let focused = self.focused_tags();
        assert_eq!(
            focused,
            vec![tag.to_string()],
            "expected only {tag} focused, focused: {focused:?}"
        );
    }

    pub fn expect_window_count(&mut self, count: usize) {
        self.refresh();
        assert_eq!(self.window_count(), count);
    }

    pub fn expect_overlay_count(&mut self, count: usize) {
        self.refresh();
        assert_eq!(self.overlay_count(), count);
    }

    /// Typed view of the semantics snapshot (main tree plus every overlay entry).
    pub fn semantics_entries(&mut self) -> Vec<SemanticsEntry> {
        let Some(snapshot) = self.semantics() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(main) = snapshot.get("main") {
            collect_semantics(main, &mut out);
        }
        if let Some(overlays) = snapshot.get("overlays").and_then(|v| v.as_array()) {
            for overlay in overlays {
                if let Some(tree) = overlay.get("tree") {
                    collect_semantics(tree, &mut out);
                }
            }
        }
        out
    }

    pub fn find_semantics(&mut self, name: &str) -> Option<SemanticsEntry> {
        self.semantics_entries()
            .into_iter()
            .find(|n| n.name.as_deref() == Some(name))
    }

    pub fn expect_semantics_name(&mut self, name: &str) {
        let entries = self.semantics_entries();
        assert!(
            entries.iter().any(|n| n.name.as_deref() == Some(name)),
            "semantics name {name} not found; names: {:?}",
            entries
                .iter()
                .filter_map(|n| n.name.clone())
                .collect::<Vec<_>>()
        );
    }

    pub fn expect_semantics_role(&mut self, name: &str, role: &str) {
        let entries = self.semantics_entries();
        assert!(
            entries
                .iter()
                .any(|n| n.name.as_deref() == Some(name) && n.role.as_deref() == Some(role)),
            "semantics {name} does not have role {role}; entries: {:?}",
            entries
                .iter()
                .map(|n| (&n.name, &n.role))
                .collect::<Vec<_>>()
        );
    }

    pub fn expect_no_animations(&mut self) {
        let animations = self.animations();
        assert!(
            animations.is_empty(),
            "expected no animations, got: {animations:?}"
        );
    }

    pub fn wait_animations_idle(&mut self) -> bool {
        self.wait_animations_idle_timeout(self.default_timeout)
    }

    pub fn wait_animations_idle_timeout(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.animations().is_empty() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Assert one logical pixel's colour with a per-channel tolerance.
    pub fn expect_pixel_at_logical(
        &mut self,
        x: f32,
        y: f32,
        expected: (u8, u8, u8),
        tolerance: u8,
    ) {
        let actual = self
            .pixel_at_logical(x, y)
            .unwrap_or_else(|| panic!("no pixel at logical ({x}, {y})"));
        let close = |a: u8, b: u8| a.abs_diff(b) <= tolerance;
        assert!(
            close(actual.0, expected.0)
                && close(actual.1, expected.1)
                && close(actual.2, expected.2),
            "pixel at ({x}, {y}): expected {expected:?} +/-{tolerance}, got {actual:?}"
        );
    }

    /// Capture the current frame to a PNG and return its physical size.
    pub fn save_png(&mut self, path: &str) -> Option<(u32, u32)> {
        self.send("r");
        std::thread::sleep(Duration::from_millis(150));
        self.send(&format!("save {path}"));
        let line = self.read_prefixed_line("SAVED:", Duration::from_secs(3))?;
        let body = line.strip_prefix("SAVED:")?.trim();
        if body.starts_with("error") {
            return None;
        }
        let size = body.split_whitespace().last()?;
        let (w, h) = size.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    }

    /// The last n animation-trace records as parsed JSON objects (trj).
    pub fn trace(&mut self, n: usize) -> Vec<Value> {
        self.send(&format!("trj {n}"));
        let Some(line) = self.read_prefixed_line("TRACE_JSON:", Duration::from_secs(2)) else {
            return Vec::new();
        };
        line.strip_prefix("TRACE_JSON:")
            .and_then(|body| serde_json::from_str::<Value>(body).ok())
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
    }

    /// Poll a caller condition until it holds or the timeout expires.
    pub fn wait_until<F>(&mut self, condition: F) -> bool
    where
        F: FnMut(&mut Self) -> bool,
    {
        self.wait_until_timeout(self.default_timeout, condition)
    }

    pub fn wait_until_timeout<F>(&mut self, timeout: Duration, mut condition: F) -> bool
    where
        F: FnMut(&mut Self) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            if condition(self) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// wait_until with a panic carrying the description on timeout.
    pub fn expect_eventually<F>(&mut self, description: &str, condition: F)
    where
        F: FnMut(&mut Self) -> bool,
    {
        self.expect_eventually_timeout(description, self.default_timeout, condition);
    }

    pub fn expect_eventually_timeout<F>(
        &mut self,
        description: &str,
        timeout: Duration,
        condition: F,
    ) where
        F: FnMut(&mut Self) -> bool,
    {
        assert!(
            self.wait_until_timeout(timeout, condition),
            "timed out waiting for {description}"
        );
    }
}

/// One semantics node, flattened from the debug semantics JSON.
#[derive(Debug, Clone)]
pub struct SemanticsEntry {
    pub id: u64,
    pub role: Option<String>,
    pub name: Option<String>,
    pub state: Value,
    pub bounds: (f32, f32, f32, f32),
    pub focused: bool,
    pub clickable: bool,
    pub actions: Vec<String>,
}

fn collect_semantics(value: &Value, out: &mut Vec<SemanticsEntry>) {
    if let Some(arr) = value.as_array() {
        for child in arr {
            collect_semantics(child, out);
        }
        return;
    }
    let bounds = value.get("bounds").and_then(|v| v.as_array());
    let (x, y, w, h) = match bounds {
        Some(v) if v.len() >= 4 => (
            v[0].as_f64().unwrap_or(0.0) as f32,
            v[1].as_f64().unwrap_or(0.0) as f32,
            v[2].as_f64().unwrap_or(0.0) as f32,
            v[3].as_f64().unwrap_or(0.0) as f32,
        ),
        _ => (0.0, 0.0, 0.0, 0.0),
    };
    out.push(SemanticsEntry {
        id: value.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
        role: value
            .get("role")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        name: value
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        state: value.get("state").cloned().unwrap_or(Value::Null),
        bounds: (x, y, w, h),
        focused: value
            .get("focused")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        clickable: value
            .get("clickable")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        actions: value
            .get("actions")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    });
    if let Some(children) = value.get("children") {
        collect_semantics(children, out);
    }
}

fn find_node_tag_id(tree: &Value, tag: &str) -> Option<u64> {
    fn walk(n: &Value, tag: &str) -> Option<u64> {
        if let Some(arr) = n.as_array() {
            return arr.iter().find_map(|child| walk(child, tag));
        }
        if n.get("tag").and_then(|v| v.as_str()) == Some(tag) {
            return n.get("id").and_then(|v| v.as_u64());
        }
        n.get("children")
            .and_then(|v| v.as_array())
            .and_then(|children| children.iter().find_map(|child| walk(child, tag)))
    }
    let mut found = None;
    for_each_window(tree, |_, root| {
        if found.is_none() {
            found = walk(root, tag);
        }
    });
    found
}

/// Writes the `t` command and reads the TREE: response (skips polluted lines — the demo may print logs to stdout).
/// Returns (tree JSON, whether a TREE-prefixed response was received) — empty JSON means DEBUG_STATE is not ready.
fn query_tree(
    stdin: &mut std::process::ChildStdin,
    rx: &Receiver<String>,
    timeout: Duration,
) -> (Option<Value>, bool) {
    if stdin.write_all(b"t\n").is_err() || stdin.flush().is_err() {
        // A write fails when the child died between the caller's liveness probe and this write.
        // Report "no response" instead of panicking: `wait_for_first_frame` then sees the exit on
        // its next probe and hands the reason back to `launch`, which retries.
        return (None, false);
    }
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return (None, false);
        }
        match rx.recv_timeout(remaining) {
            Ok(line) => {
                if let Some(json) = line.strip_prefix("TREE:") {
                    return (serde_json::from_str(json).ok(), true);
                }
                // Ignore other lines (demo logs)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return (None, false),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return (None, false),
        }
    }
}

// ── Tree JSON helpers ──

/// Multi-window tree format: `[{"window":<id>,"root":{...}}, ...]` (debug.rs sorts by window id).
/// Iterates the roots of all windows, calling `f(window_id, root)` for each.
fn for_each_window(tree: &Value, mut f: impl FnMut(u64, &Value)) {
    for_each_window_scoped(tree, false, |id, _, _, root| f(id, root));
}

/// Same iteration, but `overlay_only` selects the POPUP entries instead of skipping them:
/// main-tree assertions deliberately ignore popup content (`expect_no_text` is about the main
/// window), while a test OF popup content needs the other side of that split.
fn for_each_window_scoped(
    tree: &Value,
    overlay_only: bool,
    mut f: impl FnMut(u64, f32, f32, &Value),
) {
    if let Some(arr) = tree.as_array() {
        for w in arr {
            // Popup entries carry an "overlay" field; main-tree entries do not.
            if w.get("overlay").is_some() != overlay_only {
                continue;
            }
            if let Some(root) = w.get("root") {
                let id = w.get("window").and_then(|v| v.as_u64()).unwrap_or(0);
                // A popup's node coordinates are layer-local (the layer is translated to
                // `screen`); main-tree entries have no such field.
                let (ox, oy) = match w.get("screen").and_then(|v| v.as_array()) {
                    Some(v) if v.len() >= 2 => (
                        v[0].as_f64().unwrap_or(0.0) as f32,
                        v[1].as_f64().unwrap_or(0.0) as f32,
                    ),
                    _ => (0.0, 0.0),
                };
                f(id, ox, oy, root);
            }
        }
    }
}

/// Root node of the first window (root may be an array — take the first element; fallback for the single-window case)
fn root_of(tree: &Value) -> &Value {
    if let Some(arr) = tree.as_array()
        && let Some(first) = arr.first()
        && let Some(root) = first.get("root")
    {
        // The root value may be an array of root nodes — take the first node
        if let Some(rarr) = root.as_array()
            && let Some(node) = rarr.first()
        {
            return node;
        }
        return root;
    }
    tree
}

fn tree_size(tree: &Value) -> (f32, f32) {
    let root = root_of(tree);
    let size = root.get("size").and_then(|s| s.as_array());
    match size {
        Some(v) if v.len() >= 2 => (
            v[0].as_f64().unwrap_or(0.0) as f32,
            v[1].as_f64().unwrap_or(0.0) as f32,
        ),
        _ => (0.0, 0.0),
    }
}

fn collect_texts(tree: &Value, out: &mut Vec<String>) {
    for_each_window(tree, |_, root| collect_texts_of(root, out));
}

/// Collect the `mod` strings of one root node (a window's tree, or a popup entry's).
fn collect_texts_of(root: &Value, out: &mut Vec<String>) {
    fn walk(n: &Value, out: &mut Vec<String>) {
        // root may be an array (list of root nodes)
        if let Some(arr) = n.as_array() {
            for el in arr {
                walk(el, out);
            }
            return;
        }
        if let Some(m) = n.get("mod").and_then(|m| m.as_str()) {
            out.push(m.to_string());
        }
        if let Some(children) = n.get("children").and_then(|c| c.as_array()) {
            for c in children {
                walk(c, out);
            }
        }
    }
    walk(root, out);
}

/// Finds the node whose tag matches exactly and returns its absolute position and size.
fn find_node_tag(tree: &Value, tag: &str) -> Option<(f32, f32, f32, f32)> {
    find_node_tag_scoped(tree, tag, false)
}

/// As above, but only within the POPUP entries (the entry point for popup content).
fn find_node_tag_in_overlay(tree: &Value, tag: &str) -> Option<(f32, f32, f32, f32)> {
    find_node_tag_scoped(tree, tag, true)
}

fn find_node_tag_scoped(
    tree: &Value,
    tag: &str,
    overlay_only: bool,
) -> Option<(f32, f32, f32, f32)> {
    fn walk(n: &Value, ax: f32, ay: f32, tag: &str) -> Option<(f32, f32, f32, f32)> {
        if let Some(arr) = n.as_array() {
            return arr.iter().find_map(|child| walk(child, ax, ay, tag));
        }
        let pos = n.get("pos").and_then(|value| value.as_array());
        let (x, y) = match pos {
            Some(value) if value.len() >= 2 => (
                ax + value[0].as_f64().unwrap_or(0.0) as f32,
                ay + value[1].as_f64().unwrap_or(0.0) as f32,
            ),
            _ => (ax, ay),
        };
        if n.get("tag").and_then(|value| value.as_str()) == Some(tag) {
            let size = n.get("size").and_then(|value| value.as_array());
            let (width, height) = match size {
                Some(value) if value.len() >= 2 => (
                    value[0].as_f64().unwrap_or(0.0) as f32,
                    value[1].as_f64().unwrap_or(0.0) as f32,
                ),
                _ => (0.0, 0.0),
            };
            return Some((x, y, width, height));
        }
        n.get("children")
            .and_then(|value| value.as_array())
            .and_then(|children| children.iter().find_map(|child| walk(child, x, y, tag)))
    }

    let mut found = None;
    for_each_window_scoped(tree, overlay_only, |_, ox, oy, root| {
        if found.is_none() {
            found = walk(root, ox, oy, tag);
        }
    });
    found
}

fn collect_focused_tags(n: &Value, out: &mut Vec<String>) {
    if let Some(arr) = n.as_array() {
        for child in arr {
            collect_focused_tags(child, out);
        }
        return;
    }
    if n.get("focused")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
    {
        out.push(
            n.get("tag")
                .and_then(|value| value.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("<untagged>")
                .to_string(),
        );
    }
    for key in ["children", "content", "root"] {
        if let Some(child) = n.get(key) {
            collect_focused_tags(child, out);
        }
    }
}

fn node_tag_is_focused(tree: &Value, tag: &str) -> bool {
    node_tag_is_focused_scoped(tree, tag, false)
}

/// As above, but only within the POPUP entries.
fn node_tag_is_focused_in_overlay(tree: &Value, tag: &str) -> bool {
    node_tag_is_focused_scoped(tree, tag, true)
}

fn node_tag_is_focused_scoped(tree: &Value, tag: &str, overlay_only: bool) -> bool {
    fn subtree_is_focused(n: &Value) -> bool {
        if let Some(arr) = n.as_array() {
            return arr.iter().any(subtree_is_focused);
        }
        n.get("focused")
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
            || n.get("children")
                .and_then(|value| value.as_array())
                .is_some_and(|children| children.iter().any(subtree_is_focused))
    }

    fn walk(n: &Value, tag: &str) -> Option<bool> {
        if let Some(arr) = n.as_array() {
            return arr.iter().find_map(|child| walk(child, tag));
        }
        if n.get("tag").and_then(|value| value.as_str()) == Some(tag) {
            return Some(subtree_is_focused(n));
        }
        n.get("children")
            .and_then(|value| value.as_array())
            .and_then(|children| children.iter().find_map(|child| walk(child, tag)))
    }

    let mut found = None;
    for_each_window_scoped(tree, overlay_only, |_, _, _, root| {
        if found.is_none() {
            found = walk(root, tag);
        }
    });
    found.unwrap_or(false)
}

/// `OUT_OF_FRAME` — an x/y no frame can contain, so `px` answers with the frame size and no color.
const OUT_OF_FRAME: u32 = u32::MAX;

/// Perceived brightness of a frame pixel (Rec. 709) — enough for a test to tell a light surface from a
/// dark one without knowing either palette.
fn luma(r: u8, g: u8, b: u8) -> f32 {
    0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32
}

/// `WxH:…` (the debug server's `px` reply, prefix stripped) → `(W, H)`. Works for every reply shape,
/// including `WxH:out-of-frame`.
fn parse_frame_size(body: &str) -> Option<(u32, u32)> {
    let (size, _) = body.split_once(':')?;
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// `WxH:<x> <y> <r> <g> <b> <a>` (the `px` reply, prefix stripped) → the size, the point it answered, and
/// the color. `None` for the two miss forms and for a malformed line.
///
/// The point is FRAME (physical) coordinates even though the r/g/b/a are bytes — parsing all six as `u8`
/// silently rejected every frame whose point sat past 255, i.e. every window whose physical centre is
/// beyond 255 on either axis (a 175% or 200% scaled display, a large window), which is exactly the case a
/// pixel helper has to survive.
fn parse_pixel_line(body: &str) -> Option<(u32, u32, u32, u32, (u8, u8, u8, u8))> {
    let (w, h) = parse_frame_size(body)?;
    let (_, rest) = body.split_once(':')?;
    let v: Vec<&str> = rest.split_whitespace().collect();
    match v.as_slice() {
        [x, y, r, g, b, a] => Some((
            w,
            h,
            x.parse().ok()?,
            y.parse().ok()?,
            (
                r.parse().ok()?,
                g.parse().ok()?,
                b.parse().ok()?,
                a.parse().ok()?,
            ),
        )),
        _ => None,
    }
}

fn count_nodes(tree: &Value) -> usize {
    fn walk(n: &Value) -> usize {
        if let Some(arr) = n.as_array() {
            return arr.iter().map(walk).sum();
        }
        1 + n
            .get("children")
            .and_then(|c| c.as_array())
            .map(|cs| cs.iter().map(walk).sum())
            .unwrap_or(0)
    }
    let mut total = 0;
    for_each_window(tree, |_, root| total += walk(root));
    total
}

/// Finds the node whose mod contains label → (abs_x, abs_y, w, h).
/// ⚠ Valid only for the main window: iterates all windows (in window id order) and returns the first match; the coordinates are absolute
/// within that window — but debug-injected events only affect the main window. For multi-window scenarios use
/// `find_in_window` for precise targeting.
fn find_node(tree: &Value, label: &str) -> Option<(f32, f32, f32, f32)> {
    fn walk(n: &Value, ax: f32, ay: f32, label: &str) -> Option<(f32, f32, f32, f32)> {
        // root may be an array (list of root nodes)
        if let Some(arr) = n.as_array() {
            for el in arr {
                if let Some(r) = walk(el, ax, ay, label) {
                    return Some(r);
                }
            }
            return None;
        }
        let pos = n.get("pos").and_then(|p| p.as_array());
        let (x, y) = match pos {
            Some(v) if v.len() >= 2 => (
                ax + v[0].as_f64().unwrap_or(0.0) as f32,
                ay + v[1].as_f64().unwrap_or(0.0) as f32,
            ),
            _ => (ax, ay),
        };
        let m = n.get("mod").and_then(|m| m.as_str()).unwrap_or("");
        if m.contains(label) {
            let size = n.get("size").and_then(|s| s.as_array());
            let (w, h) = match size {
                Some(v) if v.len() >= 2 => (
                    v[0].as_f64().unwrap_or(0.0) as f32,
                    v[1].as_f64().unwrap_or(0.0) as f32,
                ),
                _ => (0.0, 0.0),
            };
            return Some((x, y, w, h));
        }
        if let Some(children) = n.get("children").and_then(|c| c.as_array()) {
            for c in children {
                if let Some(r) = walk(c, x, y, label) {
                    return Some(r);
                }
            }
        }
        None
    }
    let mut found = None;
    for_each_window(tree, |_, root| {
        if found.is_none() {
            found = walk(root, 0.0, 0.0, label);
        }
    });
    found
}

/// Finds a node within the specified window (precise multi-window targeting — coordinates are absolute within that window;
/// note that debug-injected events still only affect the main window; coordinates are for assertions/logging)
fn find_node_in_window(tree: &Value, window_id: u64, label: &str) -> Option<(f32, f32, f32, f32)> {
    fn walk(n: &Value, ax: f32, ay: f32, label: &str) -> Option<(f32, f32, f32, f32)> {
        if let Some(arr) = n.as_array() {
            for el in arr {
                if let Some(r) = walk(el, ax, ay, label) {
                    return Some(r);
                }
            }
            return None;
        }
        let pos = n.get("pos").and_then(|p| p.as_array());
        let (x, y) = match pos {
            Some(v) if v.len() >= 2 => (
                ax + v[0].as_f64().unwrap_or(0.0) as f32,
                ay + v[1].as_f64().unwrap_or(0.0) as f32,
            ),
            _ => (ax, ay),
        };
        let m = n.get("mod").and_then(|m| m.as_str()).unwrap_or("");
        if m.contains(label) {
            let size = n.get("size").and_then(|s| s.as_array());
            let (w, h) = match size {
                Some(v) if v.len() >= 2 => (
                    v[0].as_f64().unwrap_or(0.0) as f32,
                    v[1].as_f64().unwrap_or(0.0) as f32,
                ),
                _ => (0.0, 0.0),
            };
            return Some((x, y, w, h));
        }
        if let Some(children) = n.get("children").and_then(|c| c.as_array()) {
            for c in children {
                if let Some(r) = walk(c, x, y, label) {
                    return Some(r);
                }
            }
        }
        None
    }
    let mut found = None;
    for_each_window(tree, |id, root| {
        if found.is_none() && id == window_id {
            found = walk(root, 0.0, 0.0, label);
        }
    });
    found
}

/// `vscroll(<offset>)` of the tagged node (its `mod` string), for a tagged SCROLL CONTAINER in a popup
/// entry.
///
/// Scrolling moves the render translation, not the children's layout rects, so a node's reported
/// position never changes when a container scrolls — the offset is the only observable, and the debug
/// tree prints it (`debug::describe_modifier`).
fn overlay_scroll_offset(tree: &Value, tag: &str) -> Option<f32> {
    fn walk(n: &Value, tag: &str) -> Option<f32> {
        if let Some(arr) = n.as_array() {
            return arr.iter().find_map(|child| walk(child, tag));
        }
        if n.get("tag").and_then(|value| value.as_str()) == Some(tag) {
            let mods = n.get("mod").and_then(|value| value.as_str()).unwrap_or("");
            let start = mods.find("vscroll(")? + "vscroll(".len();
            let end = mods[start..].find(')')? + start;
            return mods[start..end].parse::<f32>().ok();
        }
        n.get("children")
            .and_then(|value| value.as_array())
            .and_then(|children| children.iter().find_map(|child| walk(child, tag)))
    }
    let mut found = None;
    for_each_window_scoped(tree, true, |_, _, _, root| {
        if found.is_none() {
            found = walk(root, tag);
        }
    });
    found
}

/// The rect (absolute, layer-local + the entry's screen origin) of the first node in a popup entry whose
/// modifier is `text(<text>)`.
///
/// Menu labels carry no `test_tag` — they are content, not chrome — so this is how a test reaches one,
/// e.g. to check that a 48dp item centres its 20px label (`Arrangement::Center`, material3's
/// `verticalAlignment = CenterVertically`).
fn overlay_text_rect(tree: &Value, text: &str) -> Option<(f32, f32, f32, f32)> {
    let want = format!("text({text})");
    fn walk(n: &Value, ax: f32, ay: f32, want: &str) -> Option<(f32, f32, f32, f32)> {
        if let Some(arr) = n.as_array() {
            return arr.iter().find_map(|child| walk(child, ax, ay, want));
        }
        let (x, y) = match n.get("pos").and_then(|value| value.as_array()) {
            Some(p) if p.len() >= 2 => (
                ax + p[0].as_f64().unwrap_or(0.0) as f32,
                ay + p[1].as_f64().unwrap_or(0.0) as f32,
            ),
            _ => (ax, ay),
        };
        if n.get("mod").and_then(|value| value.as_str()) == Some(want) {
            let (w, h) = match n.get("size").and_then(|value| value.as_array()) {
                Some(s) if s.len() >= 2 => (
                    s[0].as_f64().unwrap_or(0.0) as f32,
                    s[1].as_f64().unwrap_or(0.0) as f32,
                ),
                _ => (0.0, 0.0),
            };
            return Some((x, y, w, h));
        }
        n.get("children")
            .and_then(|value| value.as_array())
            .and_then(|children| children.iter().find_map(|child| walk(child, x, y, want)))
    }
    let mut found = None;
    for_each_window_scoped(tree, true, |_, ox, oy, root| {
        if found.is_none() {
            found = walk(root, ox, oy, &want);
        }
    });
    found
}

#[cfg(test)]
mod pixel_line_parsing {
    use super::*;

    /// The reply's point is in FRAME (physical) pixels, so it can be far past 255 — parsing it as a byte
    /// rejected every frame whose centre sat beyond 255 on either axis (a 175%/200% scaled display, a large
    /// window), which the centre-pixel helper then reported as "no pixel at all".
    #[test]
    fn frame_coordinates_are_not_bytes() {
        assert_eq!(
            parse_pixel_line("480x330:240 165 20 18 24 255"),
            Some((480, 330, 240, 165, (20, 18, 24, 255)))
        );
        assert_eq!(
            parse_pixel_line("1920x1080:960 540 253 247 255 255"),
            Some((1920, 1080, 960, 540, (253, 247, 255, 255)))
        );
    }

    /// Both miss forms are "no color"; the size is readable from either of them.
    #[test]
    fn misses_are_not_pixels_but_still_name_the_frame() {
        assert_eq!(parse_pixel_line("none"), None);
        assert_eq!(parse_pixel_line("480x330:out-of-frame"), None);
        assert_eq!(parse_pixel_line("480x330:42"), None);
        assert_eq!(parse_frame_size("480x330:out-of-frame"), Some((480, 330)));
        assert_eq!(
            parse_frame_size("480x330:240 165 20 18 24 255"),
            Some((480, 330))
        );
        assert_eq!(parse_frame_size("none"), None);
    }
}
