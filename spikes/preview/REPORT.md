# Preview spike report

Whether the desktop app's Preview tab can show the project's development build as a live web view inside the panel under WSLg, with the web view in a process of its own, or whether x100 needs a native Windows build for that. Read this rather than the spike's code, which is not built on.

Run on 2026-11-14 under Linux on WSL2 only (Ubuntu 22.04, WSLg with Xwayland vendor release 12010000, one 2560x1440 display at 100% scale), Rust 1.99.1, release build. GPUI at the revision the app pins (`3e23a0c48201a9cc34ad4a3a4225910247de41f4`), forced to X11. WebKitGTK 2.50.4 (the `webkit2gtk-4.0` ABI, the only one installed). Written by the subagent that ran the spike. The orchestrator has not re-run it.

## Verdict

1. **Embedding works under WSLg when the helper's window is a child of the app's X window.** The helper reparents its GTK window into the GPUI window at the panel's rectangle. The X server then moves, clips and hides the web view with its parent, and WSLg sends both to Windows as one surface. On the real screen it is in the right place, takes clicks, typing and scrolling, follows moves and resizes, hides on another tab, minimises with the window, and sits below other windows. The app sends one line per layout change: `show X Y W H` in the window's pixels, `hide`, or `blur`.
2. **It fails the memory bar.** The helper and WebKit's two processes add about 160 MiB of private memory and 260 MiB proportional set size (PSS), against a bar of about 100 MiB. With `about:blank` they still add 140 MiB private. The engine sets this floor, not the page or the embedding. A cache setting and disabling compositing did not move it.
3. **An override-redirect window kept over the panel in root coordinates fails.** Under WSLg the X root coordinates are not where the window is on screen once Windows moves it. The web view stayed at the old place when the window moved, and stayed visible when the window was minimised.
4. **Keyboard focus needs handling.** The window manager focuses the app's toplevel. X sends keys to the web view only while the pointer is over it, so typing stops when the pointer leaves the page. The spike fixes it two ways. A click on the page makes the helper call `SetInputFocus` on its own window. A click anywhere in the app makes the app send `blur`, and the helper gives focus back to the app's window.
5. **Recommendation: embed under WSLg with a reparented helper, started when the Preview tab opens and stopped after it has been closed for a while, if the owner accepts about 250 MiB while it runs.** A native Windows build costs more and does not avoid the browser engine's memory, because Windows would show the page in WebView2, which is also a multi-process browser engine. If no live engine's memory is acceptable, keep the v1 link to the builder's browser. Streaming screenshots from a headless browser also runs a browser engine, so it does not save memory either. That option was not tried.

## Approaches

| Approach | Visible, right place | Clicks, typing, scroll | Follows move | Follows resize | Hides | Memory | Result |
|---|---|---|---|---|---|---|---|
| 1. Helper's GTK window reparented into the GPUI window | yes | yes, with the focus fix | yes | yes, with a brief uncovered strip | yes | about 260 MiB PSS | **pass** on behaviour, **fail** on memory |
| 2. Override-redirect window in root coordinates | yes, at start | not tried | **no** | not tried | **no** on minimise | same engine | **fail** |

XEmbed was not needed. GPUI does not speak it, and a plain `gdk_window_reparent` onto the GPUI window (found by `gdkx11::X11Window::foreign_new_for_display`) was enough. The GPUI revision exposes its X11 window id through `raw_window_handle::HasWindowHandle` on `Window` (`RawWindowHandle::Xcb`). `Window` has an inherent `window_handle()` that shadows it, so call the trait method by its full path.

## Observed

Screenshots come from the Windows desktop through `System.Drawing` `CopyFromScreen` in PowerShell, so they show what the owner's screen showed, cropped to the app window's client area. `GetImage` on the X root fails with `BadMatch` because Xwayland is rootless, so an X screenshot is only possible per window.

`reparent.png`, approach 1, left to right:
1. After three clicks on the button, typing in the field and scrolling. The page counted three clicks and got every character.
2. The Chat tab. The helper's window is unmapped (`IsUnMapped`) and nothing shows.
3. Another X client's window (`xlogo`) placed over the panel is drawn above the web view.
4. After the window was moved from the Windows side. The web view moved with it.

`override.png`, approach 2: placed correctly at start, left behind after the move (the red is the panel), and still on screen with the app minimised.

**Input.** Driven through XTEST (`drive`), with the page reporting each event to a local server on 127.0.0.1:47311.
- Three clicks gave `click` events counted 1 to 3.
- Typing `hello x100` gave ten `input` events.
- With the focus fix, ` out` typed with the pointer over the app's sidebar also reached the field. After a click on the app, typing `zz` did not reach the page.
- Five wheel steps scrolled the page to 304 px, and ten back up to 41 px.
- A right click opened WebKit's context menu at the pointer.
- Xwayland handles a fake event on a later pass of its loop. Until `drive` added a round trip after each fake event, the last event of a click waited for the next input.

**Resize.**
- Five resizes 400 ms apart, from the app's log. The app sends `show` when GPUI lays out the panel. The helper's window is configured 1 to 3 ms later. In the last run the page's `resize` event fired 2 to 4 ms after the send; one earlier run had one at 26 ms.
- A 40-step resize at about 60 Hz, sampled 700 times through `GetImage` on the app window. No sample showed any of the panel's red.
- The same resize sampled on the Windows side, 25 frames 35 ms apart. Two consecutive frames showed an uncovered strip below the web view, so the screen can show the panel for roughly one or two frames while the window grows. Giving the panel the page's background colour would hide it.

**Move and minimise.** Driven from the Windows side with `SetWindowPos` and `ShowWindow` on the WSLg window (`winwin.ps1`).
- With approach 1 the web view is part of the app's surface, so it cannot lag a move.
- X kept reporting the window at its old root position after the move. On restore, WSLg put the window back where X thought it was.
- Minimising did not change `WM_STATE` in X.

**Memory**, 5 s after load (`memory.sh`), in MiB:

| Run | Helper PSS | Network PSS | Web PSS | Together PSS | Together private |
|---|---|---|---|---|---|
| Default | 103 | 40 | 121 | 264 | 162 |
| Cache model `DocumentViewer` | 107 | 35 | 124 | 267 | 165 |
| `WEBKIT_DISABLE_COMPOSITING_MODE=1` | 103 | 38 | 118 | 259 | 156 |
| `about:blank` | 104 | 29 | 106 | 240 | 139 |

- RSS is higher, about 470 MiB together, because each process maps the same 120 MiB of WebKit and JavaScriptCore. The GPUI test window alone is 190 MiB RSS.
- The largest private parts are anonymous memory (13 to 18 MiB per process), the heap, and relocated pages of `libwebkit2gtk` (26 MiB in the web process). Mesa's `libLLVM` adds 8 MiB in each of two processes.
- Mesa loads although GL then fails: `/dev/dri/renderD128` is not accessible here, so WebKit falls back to software rendering.
- Each configuration ran once. The spread between them, about 10 MiB, is within noise, except `about:blank`.

**CPU.** Idle over 5 s, the helper and the web process each used about 1% of one core. While scrolling for 6.6 s: helper 6%, web process 7%, network process 1.5%, app under 1%.

**Weight.** The helper binary is 0.7 MB stripped, with 96 crates (`gtk`, `gdk`, `gdkx11` and `glib` 0.15, `webkit2gtk` 0.18, `x11rb`). The system libraries are the real cost:
- `libwebkit2gtk-4.0-37`: 88 MB installed.
- `libjavascriptcoregtk-4.0-18`: 33 MB.
- GStreamer: about 6 MB.
- `libwebkit2gtk` links 131 shared libraries.

**Build on this machine.** `libwebkit2gtk-4.0-37` and `libgtk-3-dev` are installed, but the WebKit `-dev` packages are not. The bindings need only the `.so`, not headers. So `pc/` holds pkg-config files that name the runtime libraries, and `.cargo/config.toml` points `PKG_CONFIG_PATH` at it, as spike S1 did for `libxkbcommon-x11`. `webkit2gtk` 0.19 and later, and current `wry`, need the 4.1 ABI with libsoup 3, which is not installed. For the real build the owner should run `sudo apt install libwebkit2gtk-4.1-dev`, and x100 should use the 4.1 ABI.

## What the feature needs

- A helper binary that owns the web view. The app starts it with the app window's X id. It reads `show`, `hide` and `blur` on stdin and quits at end of input. When the app exits, the X server destroys the child window and the helper sees end of input.
- The app sends the panel rectangle in device pixels from its layout, and `hide` when the tab is not shown. Window moves need nothing.
- Focus: the helper takes focus on a click on the page, and the app sends `blur` on a click elsewhere.
- WebKit's own popups (context menu, `<select>` lists) are override-redirect windows placed in root coordinates. They appear in the right place while X's idea of the window's position is right. After a Windows-side `SetWindowPos` it was wrong. Whether a user's drag of the title bar updates it was not checked.
- This approach is X11 only. On a native Linux Wayland session one client cannot place a window inside another's, so Linux under Wayland would need another design or X11 (GPUI can choose X11 in code). macOS would use WKWebView, which already runs web content in separate processes.
- The web content always runs outside the app's process, in WebKit's web and network processes. The constraint that no browser engine renders the app's own interface holds in every option.

## The Windows fallback, on paper

Not built and not cross-compiled.

**GPUI on Windows.** The pinned revision has a Windows backend, `crates/gpui_windows` (DirectX 11 renderer, DirectWrite text, DirectComposition). `gpui_platform::current_platform` chooses it for `target_os = "windows"`.
- It needs no feature flag. `gpui_platform/Cargo.toml` adds `gpui_windows` as a Windows-only dependency and turns on `gpui`'s `windows-manifest`.
- Zed's own CI at that revision runs `clippy_windows` and `run_tests_windows` on Windows Server 2022 (`.github/workflows/run_tests.yml`). That is evidence it builds there, not a build seen here.
- A release build compiles HLSL shaders with `fxc.exe` from the Windows SDK (`crates/gpui_windows/build.rs`).
- x100's CI runs Linux and macOS only.

**What in `x100-app` and the crates it uses is Unix-only.** This is a snapshot; another agent is changing `crates/`.
- `crates/x100-app/build.rs:19` calls `std::os::unix::fs::symlink` unguarded, so the build script does not compile on Windows.
- `crates/x100-client/src/manager.rs:10-11,96`: the connection is a `tokio::net::UnixStream`, which tokio provides only on Unix.
- `crates/x100-client/src/manager.rs:112`: starting the daemon uses `process_group(0)`, which is Unix only. From Windows the daemon would be started through `wsl.exe`.
- `crates/x100-client/src/lib.rs:108-119`: the default socket path comes from `HOME` or `XDG_DATA_HOME`.
- `crates/x100-app/src/platform.rs:34`: `~` expansion reads `HOME`. The same file already has a `cfg!(windows)` branch for reduced motion and a non-Linux `application()`.
- The app runs no PTY of its own and no bubblewrap. Terminals arrive as bytes from the daemon. `portable-pty` and bubblewrap are in the daemon's crates (`x100-drivers`, `x100-sandbox`), which would stay in WSL.

**What the daemon would need.** It listens on `x100d.sock` in its data directory (`crates/x100d/src/config.rs:162`, bound with `UnixListener` at `crates/x100d/src/lib.rs:204`). A Windows process cannot connect to a Unix socket inside the WSL2 virtual machine. There are two ways in:
- **A loopback TCP listener.** WSL2 forwards it to Windows' `localhost` by default (not checked here). Any local process could then connect, where today only the socket file's permissions guard it. The `Hello` would need a secret the client reads from the data directory.
- **A relay.** The Windows app starts `wsl.exe -- x100d relay` (a mode that does not exist yet) and speaks the protocol over its stdin and stdout, which the relay copies to the socket. The protocol is one JSON message per line, so this needs no protocol change and no network listener.

Either way, paths differ. The Files tab and the file chooser would see Windows paths, while the daemon sees `/mnt/c/...` or its own Linux paths. The development build's address must also be reachable from Windows. The Preview tab would still need a web view (WebView2 as a child window), so the memory question remains.

## Files

- `shell/` is a GPUI window with a tab strip and a Preview panel that starts the helper.
- `webview/` is the helper.
- `drive/` sends XTEST input, takes per-window X screenshots and samples frames.
- `page/` is the test page and its event-logging server.
- `run.sh` starts the server and the shell, `probe.sh` runs the checks, and `memory.sh` measures memory.
- `wincap.ps1` and `winwin.ps1` capture and move the window from the Windows side.
- `redcount.py` counts uncovered panel pixels in Windows-side frames.

## Not verified

- A real user's drag of the title bar or window edge. Moves and resizes were driven from code on the Windows side or through GPUI. XTEST drags on the title bar did nothing under WSLg.
- Alt-Tab and stacking against native Windows applications. Only another WSLg window was placed on top.
- Keys from the Windows keyboard. Input came through XTEST, which follows the same X focus rules.
- HiDPI and fractional scale. The display is at 100% and GPUI reported scale 1. GTK 3 takes only whole `GDK_SCALE` values, so a fractional scale would need WebKit's zoom level instead.
- A second monitor. Only one is attached.
- The 4.1 ABI and current `wry`. The libraries are not installed.
- GPU rendering in WebKit. `/dev/dri/renderD128` was not accessible, so WebKit rendered in software.
- Native Linux, macOS, and the Windows build.
- Long runs, heavy pages, video, clipboard, drag and drop, input methods.
