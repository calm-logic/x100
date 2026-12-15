use std::cell::RefCell;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::rc::Rc;

use gtk::prelude::*;
use webkit2gtk::{
    CookieManagerExt, CookiePersistentStorage, DownloadExt, FileChooserRequestExt,
    NavigationPolicyDecision, NavigationPolicyDecisionExt, PermissionRequestExt, PolicyDecision,
    PolicyDecisionExt, PolicyDecisionType, ResponsePolicyDecision, ResponsePolicyDecisionExt,
    SettingsExt, URIRequestExt, WebContext, WebContextExt, WebView, WebViewExt, WebsiteDataManager,
    WebsiteDataManagerExt,
};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, InputFocus};
use x100_preview::{Answer, Command, Event, Page, Pages, Rect, Refusal, Rules};

fn emit(event: &Event) {
    if let Ok(line) = serde_json::to_string(event) {
        println!("{line}");
    }
}

fn page_of(view: &WebView) -> Event {
    Event::Page(Page {
        url: view.uri().map(|u| u.to_string()).unwrap_or_default(),
        title: view.title().map(|t| t.to_string()).unwrap_or_default(),
        can_go_back: view.can_go_back(),
        loading: view.is_loading(),
    })
}

fn refuse(what: Refusal) {
    emit(&Event::Refused { what });
}

fn own_folder() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(data.join("x100").join("webkit"))
}

fn kept(folder: &Path) -> WebContext {
    let path = |name: &str| folder.join(name).to_string_lossy().into_owned();
    let manager = WebsiteDataManager::builder()
        .base_data_directory(path("data"))
        .base_cache_directory(path("cache"))
        .build();
    if let Some(cookies) = manager.cookie_manager() {
        cookies.set_persistent_storage(&path("cookies.sqlite"), CookiePersistentStorage::Sqlite);
    }
    WebContext::with_website_data_manager(&manager)
}

fn context(pages: Pages) -> WebContext {
    let folder = own_folder().filter(|_| pages == Pages::Web);
    let context = match folder.filter(|f| std::fs::create_dir_all(f).is_ok()) {
        Some(folder) => kept(&folder),
        None => WebContext::new_ephemeral(),
    };
    if let Some(manager) = context.website_data_manager() {
        manager.set_persistent_credential_storage_enabled(false);
    }
    if pages == Pages::Web && can_sandbox() {
        context.set_sandbox_enabled(true);
    }
    context.connect_download_started(|_, download| {
        download.cancel();
        refuse(Refusal::Download);
    });
    context
}

fn can_sandbox() -> bool {
    let runs = |program: &str, args: &[&str]| {
        Process::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    has_display_socket()
        && runs("xdg-dbus-proxy", &["--version"])
        && runs("bwrap", &["--unshare-user", "--ro-bind", "/", "/", "true"])
}

fn has_display_socket() -> bool {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let number = display.strip_prefix(':').unwrap_or_default();
    let number = number.split('.').next().unwrap_or_default();
    !number.is_empty() && Path::new(&format!("/tmp/.X11-unix/X{number}")).exists()
}

const MIDDLE: u32 = 2;

fn decide(rules: &Rules, decision: &PolicyDecision, kind: PolicyDecisionType) -> bool {
    if kind == PolicyDecisionType::Response {
        let response = decision.downcast_ref::<ResponsePolicyDecision>();
        if response.is_some_and(|r| !r.is_mime_type_supported()) {
            decision.ignore();
            refuse(Refusal::Download);
            return true;
        }
        return false;
    }
    let Some(action) = decision
        .downcast_ref::<NavigationPolicyDecision>()
        .and_then(|d| d.navigation_action())
    else {
        return false;
    };
    let address = action.request().and_then(|r| r.uri()).unwrap_or_default();
    let by_user = action.is_user_gesture();
    let is_new = kind == PolicyDecisionType::NewWindowAction || action.mouse_button() == MIDDLE;
    let answer = if is_new {
        rules.page_opens(&address, by_user)
    } else {
        rules.page_goes(&address, by_user)
    };
    match answer {
        Answer::Go => return false,
        Answer::Tab => emit(&Event::Open {
            url: address.to_string(),
        }),
        Answer::Refuse(what) => refuse(what),
    }
    decision.ignore();
    true
}

fn guarded_view(pages: Pages, rules: &Rc<RefCell<Rules>>) -> WebView {
    let view = WebView::with_context(&context(pages));
    if let Some(settings) = WebViewExt::settings(&view) {
        settings.set_allow_file_access_from_file_urls(false);
        settings.set_allow_universal_access_from_file_urls(false);
        settings.set_enable_developer_extras(false);
        settings.set_enable_media_stream(false);
        settings.set_enable_webrtc(false);
        settings.set_javascript_can_access_clipboard(false);
        settings.set_javascript_can_open_windows_automatically(false);
    }
    let rules = rules.clone();
    view.connect_decide_policy(move |_, decision, kind| decide(&rules.borrow(), decision, kind));
    view.connect_permission_request(|_, request| {
        request.deny();
        refuse(Refusal::Permission);
        true
    });
    view.connect_run_file_chooser(|_, request| {
        request.cancel();
        refuse(Refusal::File);
        true
    });
    view.connect_print(|_, _| true);
    view.connect_load_changed(|view, _| emit(&page_of(view)));
    view.connect_uri_notify(|view| emit(&page_of(view)));
    view.connect_title_notify(|view| emit(&page_of(view)));
    view
}

pub fn run(parent: u64, pages: Pages) -> Result<(), String> {
    gdk::set_allowed_backends("x11");
    if let Err(e) = gtk::init() {
        return Err(format!("GTK could not start: {e}"));
    }
    let display = gdk::Display::default().ok_or("no display")?;
    let x11_display = display
        .downcast::<gdkx11::X11Display>()
        .map_err(|_| "the preview needs X11")?;

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_decorated(false);
    let rules = Rc::new(RefCell::new(Rules::new(pages)));
    let view = guarded_view(pages, &rules);
    let failed = Rc::new(RefCell::new(None));
    view.connect_web_process_terminated({
        let failed = failed.clone();
        move |_, why| {
            *failed.borrow_mut() = Some(format!("the page's process ended: {why:?}"));
            gtk::main_quit();
        }
    });
    window.add(&view);
    window.realize();
    let own = window.window().ok_or("the window was not realized")?;
    let app: gdk::Window =
        gdkx11::X11Window::foreign_new_for_display(&x11_display, parent as _).upcast();
    own.reparent(&app, 0, 0);
    let own_id = own
        .downcast_ref::<gdkx11::X11Window>()
        .ok_or("not an X11 window")?
        .xid() as u32;

    let (x, _) = x11rb::connect(None).map_err(|e| format!("X11: {e}"))?;
    let x = Rc::new(x);
    let focus = {
        let x = x.clone();
        move |target: u32| {
            let _ = x.set_input_focus(InputFocus::PARENT, target, x11rb::CURRENT_TIME);
            let _ = x.flush();
        }
    };
    view.connect_button_press_event({
        let focus = focus.clone();
        move |_, _| {
            focus(own_id);
            emit(&Event::Focused);
            glib::Propagation::Proceed
        }
    });

    let (tx, rx) = async_channel::unbounded::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send_blocking(line).is_err() {
                return;
            }
        }
    });

    let scale = window.scale_factor().max(1);
    glib::MainContext::default().spawn_local(async move {
        let mut shown = false;
        while let Ok(line) = rx.recv().await {
            let command = match serde_json::from_str::<Command>(&line) {
                Ok(command) => command,
                Err(e) => {
                    eprintln!("x100-preview: not a command: {line:?}: {e}");
                    continue;
                }
            };
            match command {
                Command::Load { url } => {
                    let answer = rules.borrow_mut().app_loads(&url);
                    match answer {
                        Answer::Refuse(what) => refuse(what),
                        _ => view.load_uri(&url),
                    }
                }
                Command::Place(Rect {
                    x,
                    y,
                    width,
                    height,
                }) => {
                    let (w, h) = (
                        (width as i32 / scale).max(1),
                        (height as i32 / scale).max(1),
                    );
                    window.resize(w, h);
                    own.move_resize(x / scale, y / scale, w, h);
                    if !shown {
                        window.show_all();
                        shown = true;
                    }
                }
                Command::Hide => {
                    window.hide();
                    shown = false;
                }
                Command::Blur => focus(parent as u32),
                Command::Back => view.go_back(),
                Command::Reload => view.reload(),
            }
        }
        gtk::main_quit();
    });

    gtk::main();
    let ended = failed.borrow_mut().take();
    ended.map_or(Ok(()), Err)
}
