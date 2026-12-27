//! The desktop window.

use std::fs::{self, File, TryLockError};
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rfd::FileDialog;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
use tao::window::{Icon, Window, WindowBuilder};
use tray_icon::TrayIcon;
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

use crate::browser;
use crate::closing::{self, Access, Closing, FromPage, OnClose, StopAnswer, StopStep, Stopping};
use crate::folders::{self, Picked};
use crate::monitor::{START_TIMEOUT, State, Step};
use crate::own::{self, OwnProgram};
use crate::pages::{Page, TITLE, page};
use crate::server::{self, Launched, Paths};
use crate::tray::{self, TrayCommand};

/// The number `winresource` gives the icon of the executable.
const ICON_RESOURCE: u16 = 1;
const DEFAULT_SIZE: (f64, f64) = (1200.0, 800.0);
const MIN_SIZE: (f64, f64) = (640.0, 480.0);
const PROBE_INTERVAL: Duration = Duration::from_secs(1);
/// The name the server gives the download too (apps/control/src/admin/join_file.rs).
const JOIN_FILE_NAME: &str = "Join Sanctuary.cmd";
/// Where the admin pages' tab remembers a changed choice, so that a reload still shows it.
const STORAGE_KEY: &str = "sanctuaryOnClose";
const SIZE_FILE: &str = "window.size";

#[derive(Debug)]
pub(crate) enum Message {
    /// Whether the server answered.
    Probe(bool),
    Page(FromPage),
    /// How the request to stop went.
    Stop(StopAnswer),
    /// The folder dialog was closed.
    Folder(Picked),
    /// The save dialog was closed: where the file went, or why it did not. `None`: cancelled.
    Saved(Option<io::Result<PathBuf>>),
    Tray(TrayCommand),
    /// The program was launched a second time.
    Focus,
    /// An update replaced this program, and the new server answers.
    Updated,
}

/// Returns only when there is no window to run: a second launch, or the browser stood in.
pub(crate) fn run(paths: &Paths) -> Result<(), String> {
    let folder = |error: io::Error| format!("cannot use {}: {error}", paths.state.display());
    fs::create_dir_all(&paths.state).map_err(folder)?;

    // One window: the lock says who is first, the port file how to reach it. Both are private
    // to the user, unlike a fixed port.
    let lock = File::create(paths.state.join("window.lock")).map_err(folder)?;
    let port_file = paths.state.join("window.port");
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return focus_first(&port_file).map_err(folder),
        Err(TryLockError::Error(error)) => return Err(folder(error)),
    }

    if wry::webview_version().is_err() {
        return use_browser(paths);
    }

    let event_loop = EventLoopBuilder::<Message>::with_user_event().build();
    let size_file = paths.state.join(SIZE_FILE);
    let (width, height) = read_size(&size_file).unwrap_or(DEFAULT_SIZE);
    let on_close_file = paths.state.join("window.onclose");
    let on_close = read_on_close(&on_close_file);
    let icon = Icon::from_resource(ICON_RESOURCE, None).ok();
    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(width, height))
        .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))
        .with_window_icon(icon.clone())
        .with_taskbar_icon(icon)
        // A window that restarts itself in the tray must not flash up first.
        .with_visible(!own::starts_hidden())
        .build(&event_loop)
        .map_err(|error| format!("cannot open a window: {error}"))?;
    let mut context = WebContext::new(Some(paths.state.clone()));
    let Ok(webview) = webview(&window, &mut context, on_close, event_loop.create_proxy()) else {
        drop(window);
        return use_browser(paths);
    };

    listen(&port_file, event_loop.create_proxy()).map_err(folder)?;
    let own = OwnProgram::find().map_err(folder)?;
    probe(event_loop.create_proxy(), own.clone());
    tray::watch(event_loop.create_proxy());

    let proxy = event_loop.create_proxy();
    let mut app = App {
        paths: paths.clone(),
        webview,
        window,
        proxy,
        state: State::Unknown,
        launched: None,
        on_close,
        on_close_file,
        tray: None,
        stopping: None,
        dialog_open: false,
        own,
        lock,
    };
    if own::starts_hidden() {
        app.hide();
    }
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let flow = match event {
            Event::UserEvent(message) => app.message(message),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                app.save_size(&size_file);
                app.close()
            }
            _ => ControlFlow::Wait,
        };
        *control_flow = flow;
    })
}

fn webview(
    window: &Window,
    context: &mut WebContext,
    on_close: OnClose,
    proxy: EventLoopProxy<Message>,
) -> wry::Result<WebView> {
    WebViewBuilder::new_with_web_context(context)
        .with_html(page(Page::Starting))
        .with_initialization_script(setting_script(&server::admin_url(), on_close))
        .with_devtools(cfg!(debug_assertions))
        .with_default_context_menus(cfg!(debug_assertions))
        .with_navigation_handler(|url| {
            let ours = stays_in_window(&url, &server::admin_url());
            if !ours {
                open_outside(&url);
            }
            ours
        })
        .with_new_window_req_handler(|url, _| {
            open_outside(&url);
            NewWindowResponse::Deny
        })
        .with_ipc_handler(move |request| {
            let from = request.uri().to_string();
            let admin_url = server::admin_url();
            if !stays_in_window(&from, &admin_url) {
                return;
            }
            let Some(message) = FromPage::parse(request.body()) else {
                return;
            };
            // Only the server's pages have folder fields and files: the built-in ones may not ask.
            if matches!(
                message,
                FromPage::ChooseFolder(..) | FromPage::SaveJoinFile(_)
            ) && !from.starts_with(&admin_url)
            {
                return;
            }
            // Fails only while the program is ending.
            let _ = proxy.send_event(Message::Page(message));
        })
        .build(window)
}

/// Gives the admin pages the current choice, on every load of them.
fn setting_script(admin_url: &str, choice: OnClose) -> String {
    let name = choice.name();
    on_admin_pages(
        admin_url,
        &format!(
            "window.sanctuaryWindow = \
             {{ onClose: sessionStorage.getItem('{STORAGE_KEY}') ?? '{name}' }}"
        ),
    )
}

/// A script that does nothing anywhere but on the admin pages.
fn on_admin_pages(admin_url: &str, script: &str) -> String {
    let origin = admin_url.trim_end_matches('/');
    format!("if (location.origin === '{origin}') {script}")
}

/// The admin pages and the built-in ones, which arrive as `data:` addresses.
fn stays_in_window(url: &str, admin_url: &str) -> bool {
    url.starts_with(admin_url) || url.starts_with("data:") || url == "about:blank"
}

fn open_outside(url: &str) {
    // The address comes from page content: never hand Windows a file or a program's protocol.
    let web = ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| url.starts_with(scheme));
    if web && let Err(error) = server::open(url) {
        crate::complain(&format!("cannot open a browser: {error}"));
    }
}

struct App {
    paths: Paths,
    // Before `window`, which it draws into, so that it is dropped first.
    webview: WebView,
    window: Window,
    proxy: EventLoopProxy<Message>,
    state: State,
    launched: Option<Launched>,
    on_close: OnClose,
    on_close_file: PathBuf,
    /// Present exactly while the window is hidden.
    tray: Option<TrayIcon>,
    /// Present from the moment this window tries to stop Sanctuary.
    stopping: Option<Stopping>,
    dialog_open: bool,
    own: OwnProgram,
    /// Held for as long as this is the one window.
    lock: File,
}

impl App {
    fn message(&mut self, message: Message) -> ControlFlow {
        match message {
            Message::Probe(up) => return self.probed(up),
            Message::Page(message) => return self.page_said(message),
            Message::Stop(answer) => {
                let starting = self.may_still_start();
                let step = self
                    .stopping
                    .as_mut()
                    .and_then(|stop| stop.answered(answer, starting, Instant::now()));
                return self.stop_step(step);
            }
            Message::Folder(picked) => self.folder_chosen(&picked),
            Message::Saved(saved) => self.join_file_saved(saved),
            Message::Tray(TrayCommand::Open) | Message::Focus => self.reveal(),
            Message::Tray(TrayCommand::Stop) => return self.begin_stop(),
            Message::Tray(TrayCommand::Close) => return ControlFlow::Exit,
            Message::Updated => return self.restart(),
        }
        ControlFlow::Wait
    }

    fn page_said(&mut self, message: FromPage) -> ControlFlow {
        match message {
            FromPage::Start if self.stopping.is_none() && self.state.can_start() => self.start(),
            FromPage::Start => {}
            FromPage::OnClose(choice) => self.choose(choice),
            FromPage::ChooseFolder(access, start) => {
                self.choose_folder(access, Path::new(&start));
            }
            FromPage::SaveJoinFile(content) => self.save_join_file(content),
            FromPage::RetryStop if self.stopping == Some(Stopping::Failed) => {
                return self.begin_stop();
            }
            FromPage::CloseWindow if self.stopping == Some(Stopping::Failed) => {
                return ControlFlow::Exit;
            }
            FromPage::RetryStop | FromPage::CloseWindow => {}
        }
        ControlFlow::Wait
    }

    fn probed(&mut self, up: bool) -> ControlFlow {
        // While stopping, a server that is gone is the goal, not something to start.
        if let Some(stopping) = &mut self.stopping {
            let step = stopping.probe(up, Instant::now());
            return self.stop_step(step);
        }
        match self.state.probe(up, Instant::now()) {
            Some(Step::ShowPages) => self.load_pages(),
            Some(Step::Start) => self.start(),
            Some(Step::ShowStopped) if self.own.replaced() => self.show(Page::Updating),
            Some(Step::ShowStopped) => self.show(Page::Stopped),
            Some(Step::ShowTimeout) => self.failed(&format!(
                "The server did not answer within {} seconds.",
                START_TIMEOUT.as_secs()
            )),
            None => {}
        }
        if up || !matches!(self.state, State::Starting { .. }) {
            return ControlFlow::Wait;
        }
        if let Some(reason) = self.launched.as_mut().and_then(Launched::exit_reason) {
            self.failed(&format!(
                "The server stopped right after starting: {reason}"
            ));
        }
        ControlFlow::Wait
    }

    fn close(&mut self) -> ControlFlow {
        match closing::close_button(self.on_close, self.stopping.is_some()) {
            Closing::Exit => ControlFlow::Exit,
            Closing::Stop => self.begin_stop(),
            Closing::Hide => {
                self.hide();
                ControlFlow::Wait
            }
        }
    }

    /// Hands over to the program that an update put in this one's place, as it was: open, or in
    /// the tray.
    fn restart(&mut self) -> ControlFlow {
        // Not while the user is in the middle of something.
        if self.stopping.is_some() || self.dialog_open {
            return ControlFlow::Wait;
        }
        self.save_size(&self.paths.state.join(SIZE_FILE));
        // The new one would take a locked file for a window that is open, and leave.
        if let Err(error) = self.lock.unlock() {
            crate::complain(&format!("cannot give up the window's lock: {error}"));
        }
        if let Err(error) = self.own.start_again(self.tray.is_some()) {
            crate::complain(&format!("cannot start the updated program: {error}"));
            return ControlFlow::Wait;
        }
        // Dropped here: the loop ends the process without dropping, which would leave the icon.
        self.tray = None;
        ControlFlow::Exit
    }

    fn hide(&mut self) {
        match tray::show(ICON_RESOURCE) {
            Ok(icon) => {
                self.tray = Some(icon);
                self.window.set_visible(false);
            }
            // Without the icon a hidden window could not be found again.
            Err(error) => {
                crate::complain(&format!("cannot show the tray icon: {error}"));
                self.window.set_minimized(true);
            }
        }
    }

    fn reveal(&mut self) {
        self.tray = None;
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
    }

    fn begin_stop(&mut self) -> ControlFlow {
        // A second click in the tray menu must not restart a stop under way.
        if self.stopping.is_some_and(|stop| stop != Stopping::Failed) {
            return ControlFlow::Wait;
        }
        self.reveal();
        let (stopping, step) = Stopping::begin(Instant::now());
        self.stopping = Some(stopping);
        self.stop_step(Some(step))
    }

    fn stop_step(&mut self, step: Option<StopStep>) -> ControlFlow {
        match step {
            Some(StopStep::Ask) => ask_to_stop(self.proxy.clone()),
            Some(StopStep::ShowStopping) => self.show(Page::Stopping),
            Some(StopStep::End) => return ControlFlow::Exit,
            Some(StopStep::ShowFailure(failure)) => {
                self.reveal();
                self.show(Page::StillRunning(failure));
            }
            None => {}
        }
        ControlFlow::Wait
    }

    /// Whether a server that does not answer yet may still come up.
    fn may_still_start(&mut self) -> bool {
        matches!(self.state, State::Starting { since } if since.elapsed() < START_TIMEOUT)
            || self.launched.as_mut().is_some_and(Launched::running)
    }

    fn choose(&mut self, choice: OnClose) {
        self.on_close = choice;
        if let Err(error) = fs::write(&self.on_close_file, choice.name()) {
            crate::complain(&format!("cannot remember the choice for closing: {error}"));
        }
        let name = choice.name();
        self.run_script(&format!(
            "sessionStorage.setItem('{STORAGE_KEY}', '{name}'); \
             window.sanctuaryWindow = {{ onClose: '{name}' }}"
        ));
    }

    fn choose_folder(&mut self, access: Access, start: &Path) {
        if self.dialog_open {
            return;
        }
        self.dialog_open = true;
        let mut dialog = FileDialog::new()
            .set_title(access.dialog_title())
            .set_parent(&self.window);
        if start.is_absolute() && start.is_dir() {
            dialog = dialog.set_directory(start);
        }
        let scratch = self.paths.state.clone();
        let proxy = self.proxy.clone();
        // The dialog and the change of rights both block.
        thread::spawn(move || {
            // Fails only while the program is ending.
            let _ = proxy.send_event(Message::Folder(folders::choose(dialog, access, &scratch)));
        });
    }

    fn folder_chosen(&mut self, picked: &Picked) {
        self.dialog_open = false;
        self.tell_pages("sanctuary-folder", &picked.to_json());
    }

    fn save_join_file(&mut self, content: String) {
        if self.dialog_open {
            return;
        }
        self.dialog_open = true;
        let dialog = FileDialog::new()
            .set_title("Save the join file")
            .set_file_name(JOIN_FILE_NAME)
            .add_filter("Command file", &["cmd"])
            .set_parent(&self.window);
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            let saved = dialog
                .save_file()
                .map(|path| fs::write(&path, content).map(|()| path));
            // Fails only while the program is ending.
            let _ = proxy.send_event(Message::Saved(saved));
        });
    }

    fn join_file_saved(&mut self, saved: Option<io::Result<PathBuf>>) {
        self.dialog_open = false;
        let path = match saved {
            None => return,
            Some(Ok(path)) => Some(path),
            Some(Err(error)) => {
                crate::complain(&format!("cannot save the join file: {error}"));
                None
            }
        };
        let path = path.as_ref().map(|path| path.to_string_lossy());
        let detail = serde_json::json!({ "path": path }).to_string();
        self.tell_pages("sanctuary-download", &detail);
    }

    /// Sends the admin pages an event. As JSON, a path in `detail` cannot end the script's string
    /// and run as code.
    fn tell_pages(&self, event: &str, detail: &str) {
        let script = format!("dispatchEvent(new CustomEvent('{event}', {{ detail: {detail} }}))");
        self.run_script(&on_admin_pages(&server::admin_url(), &script));
    }

    fn save_size(&self, file: &Path) {
        if self.window.is_maximized() || self.window.is_minimized() {
            return;
        }
        let size: LogicalSize<f64> = self
            .window
            .inner_size()
            .to_logical(self.window.scale_factor());
        // Forgetting the size is harmless, and there is no one left to tell.
        let _ = fs::write(file, format!("{} {}", size.width, size.height));
    }

    fn start(&mut self) {
        self.state = State::Starting {
            since: Instant::now(),
        };
        self.show(Page::Starting);
        // A slow server of ours is waited for, not joined by a second one.
        if self.launched.as_mut().is_some_and(Launched::running) {
            return;
        }
        match server::start(&self.paths) {
            Ok(launched) => self.launched = Some(launched),
            Err(error) => self.failed(&error.to_string()),
        }
    }

    fn failed(&mut self, reason: &str) {
        self.state = State::Failed;
        let log = self.launched.as_ref().map(|launched| launched.log.as_str());
        self.show(Page::Failed { reason, log });
    }

    fn load_pages(&mut self) {
        if let Err(error) = self.webview.load_url(&server::admin_url()) {
            self.failed(&format!("The pages could not be loaded: {error}"));
        }
    }

    fn show(&self, shown: Page<'_>) {
        if let Err(error) = self.webview.load_html(&page(shown)) {
            crate::complain(&format!("cannot show a page: {error}"));
        }
    }

    fn run_script(&self, script: &str) {
        if let Err(error) = self.webview.evaluate_script(script) {
            crate::complain(&format!("cannot run a script on the page: {error}"));
        }
    }
}

/// The server records the request before it answers, which the window must not wait for.
fn ask_to_stop(proxy: EventLoopProxy<Message>) {
    thread::spawn(move || {
        // Fails only while the program is ending.
        let _ = proxy.send_event(Message::Stop(server::request_stop()));
    });
}

fn probe(proxy: EventLoopProxy<Message>, own: OwnProgram) {
    thread::spawn(move || {
        while proxy
            .send_event(Message::Probe(server::reachable()))
            .is_ok()
        {
            // Besides the probe, not instead of it: a restart can be put off.
            if own.outdated(server::health_address()) {
                // Fails only while the program is ending, which the next probe notices.
                let _ = proxy.send_event(Message::Updated);
            }
            thread::sleep(PROBE_INTERVAL);
        }
    });
}

/// Lets a second launch ask for the window.
fn listen(port_file: &Path, proxy: EventLoopProxy<Message>) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    fs::write(port_file, listener.local_addr()?.port().to_string())?;
    thread::spawn(move || {
        // A connection is the whole message.
        for _ in listener.incoming().flatten() {
            if proxy.send_event(Message::Focus).is_err() {
                return;
            }
        }
    });
    Ok(())
}

fn focus_first(port_file: &Path) -> io::Result<()> {
    let Ok(port) = fs::read_to_string(port_file)?.parse::<u16>() else {
        // The first launch is still writing it, so its window is about to appear.
        return Ok(());
    };
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map(drop)
}

/// For a PC without the WebView2 runtime.
fn use_browser(paths: &Paths) -> Result<(), String> {
    browser::run(paths).inspect_err(|problem| {
        // A windowed program has no terminal, so the browser has to say it.
        let file = paths.state.join("problem.html");
        let html = page(Page::Problem(problem));
        if fs::write(&file, html).is_ok() {
            open_file(&file);
        }
    })
}

fn open_file(file: &Path) {
    if let Some(file) = file.to_str()
        && let Err(error) = server::open(file)
    {
        crate::complain(&format!("cannot open a browser: {error}"));
    }
}

fn read_size(file: &Path) -> Option<(f64, f64)> {
    let text = fs::read_to_string(file).ok()?;
    let (width, height) = text.split_once(' ')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

/// A file that is missing, unreadable or says something else means the default.
fn read_on_close(file: &Path) -> OnClose {
    fs::read_to_string(file)
        .ok()
        .and_then(|name| OnClose::from_name(name.trim()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_admin_address_stays_in_the_window() {
        let admin = "http://127.0.0.1:8110/";
        assert!(stays_in_window("http://127.0.0.1:8110/games", admin));
        for outside in [
            "http://127.0.0.1:81100/",
            "http://127.0.0.1:8110@example.com/",
            "https://example.com/",
            "file:///C:/Windows/System32/calc.exe",
        ] {
            assert!(!stays_in_window(outside, admin), "{outside}");
        }
    }
}
