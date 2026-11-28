//! Windows preview helper: one Edge WebView2 view in a process of its own, hosted in a child HWND
//! inside the app's Win32 window.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
};
use webview2_com::{
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    FocusChangedEventHandler, HistoryChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, SourceChangedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_TOP, IsWindow, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_APP,
    WM_DESTROY, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
};
use windows_core::{BOOL, HSTRING, PCWSTR, PWSTR};
use x100_preview::{Command, Event, Page, Rect};

const WM_APP_CMD: u32 = WM_APP + 1;

fn emit(event: &Event) {
    if let Ok(line) = serde_json::to_string(event) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn page_of(webview: &ICoreWebView2, loading: bool) -> Event {
    let mut uri = PWSTR::null();
    let url = unsafe {
        if webview.Source(&mut uri).is_ok() {
            take_pwstr(uri)
        } else {
            String::new()
        }
    };
    let mut can_back = BOOL::default();
    let can_go_back = unsafe { webview.CanGoBack(&mut can_back).is_ok() && can_back.as_bool() };
    Event::Page(Page {
        url,
        can_go_back,
        loading,
    })
}

struct State {
    host: HWND,
    parent: HWND,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    /// Commands received before WebView2 finishes initializing are applied once ready.
    pending_url: Option<String>,
    pending_place: Option<Rect>,
    hidden: bool,
    loading: bool,
}

impl State {
    fn apply(&mut self, cmd: Command) {
        match cmd {
            Command::Load { url } => {
                if let Some(webview) = &self.webview {
                    let wide = HSTRING::from(url);
                    unsafe {
                        let _ = webview.Navigate(&wide);
                    }
                } else {
                    self.pending_url = Some(url);
                }
            }
            Command::Place(rect) => {
                self.hidden = false;
                self.pending_place = Some(rect);
                unsafe {
                    let w = (rect.width as i32).max(1);
                    let h = (rect.height as i32).max(1);
                    let _ = SetWindowPos(
                        self.host,
                        Some(HWND_TOP),
                        rect.x,
                        rect.y,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    let _ = ShowWindow(self.host, SW_SHOWNA);
                    if let Some(controller) = &self.controller {
                        let _ = controller.SetBounds(RECT {
                            left: 0,
                            top: 0,
                            right: w,
                            bottom: h,
                        });
                        let _ = controller.SetIsVisible(true);
                    }
                }
            }
            Command::Hide => {
                self.hidden = true;
                unsafe {
                    if let Some(controller) = &self.controller {
                        let _ = controller.SetIsVisible(false);
                    }
                    let _ = ShowWindow(self.host, SW_HIDE);
                }
            }
            Command::Blur => unsafe {
                if IsWindow(Some(self.parent)).as_bool() {
                    let _ = SetFocus(Some(self.parent));
                }
            },
            Command::Back => {
                if let Some(webview) = &self.webview {
                    unsafe {
                        let _ = webview.GoBack();
                    }
                }
            }
            Command::Reload => {
                if let Some(webview) = &self.webview {
                    unsafe {
                        let _ = webview.Reload();
                    }
                }
            }
        }
    }

    fn on_ready(&mut self, controller: ICoreWebView2Controller, webview: ICoreWebView2) {
        self.controller = Some(controller);
        self.webview = Some(webview);
        if let Some(rect) = self.pending_place {
            if !self.hidden {
                self.apply(Command::Place(rect));
            } else {
                self.apply(Command::Hide);
            }
        }
        if let Some(url) = self.pending_url.take() {
            self.apply(Command::Load { url });
        }
    }
}

struct WindowCtx {
    queue: Arc<Mutex<VecDeque<Option<Command>>>>,
    state: Rc<RefCell<State>>,
}

thread_local! {
    static CTX: RefCell<Option<WindowCtx>> = const { RefCell::new(None) };
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_CMD => {
            let mut should_quit = false;
            CTX.with(|cell| {
                if let Some(ctx) = cell.borrow().as_ref() {
                    let drained: Vec<Option<Command>> = {
                        let mut q = ctx.queue.lock().expect("queue lock");
                        q.drain(..).collect()
                    };
                    let mut state = ctx.state.borrow_mut();
                    for item in drained {
                        match item {
                            Some(cmd) => state.apply(cmd),
                            None => should_quit = true,
                        }
                    }
                }
            });
            if should_quit {
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn user_data_dir() -> Option<String> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let dir = std::path::PathBuf::from(base).join("x100").join("webview2");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.to_string_lossy().into_owned())
}

pub fn run(parent: u64) -> Result<(), String> {
    let parent_hwnd = HWND(parent as usize as *mut c_void);
    unsafe {
        // Match GPUI's physical device-pixel coordinates on high-DPI displays.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if !IsWindow(Some(parent_hwnd)).as_bool() {
            return Err(format!("parent window {parent} does not exist"));
        }
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| format!("CoInitializeEx failed: {e}"))?;
    }

    let result = run_com(parent_hwnd);
    unsafe { CoUninitialize() };
    result
}

fn run_com(parent: HWND) -> Result<(), String> {
    let class_name = HSTRING::from("x100_preview_host");
    let instance =
        unsafe { GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))? };

    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance.into(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        hbrBackground: HBRUSH::default(),
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let host = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &class_name,
            PCWSTR::null(),
            WS_CHILD | WS_CLIPCHILDREN,
            0,
            0,
            1,
            1,
            Some(parent),
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {e}"))?
    };

    let state = Rc::new(RefCell::new(State {
        host,
        parent,
        controller: None,
        webview: None,
        pending_url: None,
        pending_place: None,
        hidden: true,
        loading: false,
    }));
    let queue: Arc<Mutex<VecDeque<Option<Command>>>> = Arc::new(Mutex::new(VecDeque::new()));

    CTX.with(|cell| {
        *cell.borrow_mut() = Some(WindowCtx {
            queue: Arc::clone(&queue),
            state: Rc::clone(&state),
        });
    });

    // Read JSON-line commands from stdin and wake the Win32 message loop for each one.
    let host_raw = host.0 as usize;
    let queue_for_reader = Arc::clone(&queue);
    std::thread::spawn(move || {
        let host = HWND(host_raw as *mut c_void);
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            match serde_json::from_str::<Command>(&line) {
                Ok(cmd) => {
                    queue_for_reader
                        .lock()
                        .expect("queue lock")
                        .push_back(Some(cmd));
                    unsafe {
                        let _ = PostMessageW(Some(host), WM_APP_CMD, WPARAM(0), LPARAM(0));
                    }
                }
                Err(e) => eprintln!("x100-preview: not a command: {line:?}: {e}"),
            }
        }
        queue_for_reader.lock().expect("queue lock").push_back(None);
        unsafe {
            let _ = PostMessageW(Some(host), WM_APP_CMD, WPARAM(0), LPARAM(0));
        }
    });

    let state_for_env = Rc::clone(&state);
    let env_handler =
        CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |res, env| {
            if let Err(e) = res {
                eprintln!("x100-preview: WebView2 environment failed: {e}");
                unsafe { PostQuitMessage(1) };
                return Ok(());
            }
            let Some(env) = env else {
                eprintln!("x100-preview: WebView2 environment was null");
                unsafe { PostQuitMessage(1) };
                return Ok(());
            };
            let state_for_ctrl = Rc::clone(&state_for_env);
            let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |res, controller| {
                    if let Err(e) = res {
                        eprintln!("x100-preview: WebView2 controller failed: {e}");
                        unsafe { PostQuitMessage(1) };
                        return Ok(());
                    }
                    let Some(controller) = controller else {
                        eprintln!("x100-preview: WebView2 controller was null");
                        unsafe { PostQuitMessage(1) };
                        return Ok(());
                    };
                    let webview = match unsafe { controller.CoreWebView2() } {
                        Ok(w) => w,
                        Err(e) => {
                            eprintln!("x100-preview: CoreWebView2 failed: {e}");
                            unsafe { PostQuitMessage(1) };
                            return Ok(());
                        }
                    };

                    let mut token = 0i64;
                    let s_start = Rc::clone(&state_for_ctrl);
                    let _ = unsafe {
                        webview.add_NavigationStarting(
                            &NavigationStartingEventHandler::create(Box::new(move |wv, _| {
                                s_start.borrow_mut().loading = true;
                                if let Some(wv) = wv {
                                    emit(&page_of(&wv, true));
                                }
                                Ok(())
                            })),
                            &mut token,
                        )
                    };
                    let s_done = Rc::clone(&state_for_ctrl);
                    let _ = unsafe {
                        webview.add_NavigationCompleted(
                            &NavigationCompletedEventHandler::create(Box::new(move |wv, _| {
                                s_done.borrow_mut().loading = false;
                                if let Some(wv) = wv {
                                    emit(&page_of(&wv, false));
                                }
                                Ok(())
                            })),
                            &mut token,
                        )
                    };
                    let s_src = Rc::clone(&state_for_ctrl);
                    let _ = unsafe {
                        webview.add_SourceChanged(
                            &SourceChangedEventHandler::create(Box::new(move |wv, _| {
                                let loading = s_src.borrow().loading;
                                if let Some(wv) = wv {
                                    emit(&page_of(&wv, loading));
                                }
                                Ok(())
                            })),
                            &mut token,
                        )
                    };
                    let s_hist = Rc::clone(&state_for_ctrl);
                    let _ = unsafe {
                        webview.add_HistoryChanged(
                            &HistoryChangedEventHandler::create(Box::new(move |wv, _| {
                                let loading = s_hist.borrow().loading;
                                if let Some(wv) = wv {
                                    emit(&page_of(&wv, loading));
                                }
                                Ok(())
                            })),
                            &mut token,
                        )
                    };
                    let _ = unsafe {
                        controller.add_GotFocus(
                            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                                emit(&Event::Focused);
                                Ok(())
                            })),
                            &mut token,
                        )
                    };

                    state_for_ctrl.borrow_mut().on_ready(controller, webview);
                    Ok(())
                },
            ));
            if let Err(e) = unsafe { env.CreateCoreWebView2Controller(host, &ctrl_handler) } {
                eprintln!("x100-preview: CreateCoreWebView2Controller failed: {e}");
                unsafe { PostQuitMessage(1) };
            }
            Ok(())
        }));

    let data_dir = user_data_dir().map(HSTRING::from);
    let data_pcwstr = data_dir
        .as_ref()
        .map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), data_pcwstr, None, &env_handler)
            .map_err(|e| format!("CreateCoreWebView2EnvironmentWithOptions failed: {e}"))?;
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    CTX.with(|cell| {
        cell.borrow_mut().take();
    });
    Ok(())
}
