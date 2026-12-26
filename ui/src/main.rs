//! A JARVIS-style heads-up display for `jarvis.py`, built with GPUI.
//!
//! This window is only a view: JARVIS keeps doing the thinking, listening and speaking.
//! The window polls JARVIS's local connection twice a second, shows the conversation and
//! the timers and alarms, and sends your typed requests and button presses back. It also
//! starts JARVIS for you when it opens, so the two run together.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    div, prelude::*, px, relative, rgb, rgba, size, Animation, AnimationExt as _, App,
    Application, Bounds, ClickEvent, ClipboardItem, Context, Div, ElementId, FocusHandle,
    FontWeight, KeyDownEvent, Rgba, ScrollHandle, SharedString, Stateful, TitlebarOptions,
    Window, WindowBounds, WindowOptions, ease_in_out,
};
use jarvis_client::{
    autostart, clock_parts, default_connection_path,
    field::TextField,
    format_remaining,
    settings::{self, Launch, Settings},
    status_label, Action, Client, ClientError, LogEntry, State, Timer, TimerRequest,
};

// ------------------------------------------------------------------ look and feel

const BG: u32 = 0x020a10;
const CYAN: u32 = 0x27e6ff;
const TEXT: u32 = 0xd6f6ff;
const REPLY: u32 = 0xa8efff;
const MUTED: u32 = 0x6b8f9e;
const AMBER: u32 = 0xffb02e;
const RED: u32 = 0xff4d5e;
const GREEN: u32 = 0x39ff9c;
const BLUE: u32 = 0x4da3ff;
const GREY: u32 = 0x56636b;
const MONO: &str = "Consolas";

/// How many characters of the command line are drawn at once.
const INPUT_COLUMNS: usize = 74;
/// JARVIS accepts at most this many characters per request. Longer pastes are cut at this point.
const MAX_INPUT: usize = 50_000;

/// A colour with transparency, e.g. a(CYAN, 0x40).
fn a(color: u32, alpha: u8) -> Rgba {
    rgba((color << 8) | alpha as u32)
}

/// Spaces that never collapse or get trimmed, so the caret always sits where the text ends.
fn nb(s: &str) -> String {
    // A line break in the command line is drawn as a return symbol.
    s.replace(' ', "\u{a0}").replace('\n', "\u{23ce}")
}

fn status_color(status: &str, online: bool) -> u32 {
    if !online {
        return GREY;
    }
    match status {
        "listening" => GREEN,
        "thinking" => AMBER,
        "speaking" => BLUE,
        "ringing" => RED,
        _ => CYAN,
    }
}

/// A HUD panel: thin cyan outline, dark glass, bracket corners and a small title.
fn panel(title: &str) -> Div {
    let corner = |top: bool, left: bool| {
        let mut d = div().absolute().size(px(12.)).border_color(rgb(CYAN));
        d = if top { d.top(px(-1.)).border_t_2() } else { d.bottom(px(-1.)).border_b_2() };
        if left { d.left(px(-1.)).border_l_2() } else { d.right(px(-1.)).border_r_2() }
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .border_1()
        .border_color(a(CYAN, 0x38))
        .bg(a(0x061822, 0xcc))
        .child(corner(true, true))
        .child(corner(true, false))
        .child(corner(false, true))
        .child(corner(false, false))
        .child(div().text_xs().text_color(rgb(CYAN)).child(title.to_uppercase()))
}

fn hud_button(id: impl Into<ElementId>, label: String, color: u32) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .border_1()
        .border_color(a(color, 0x99))
        .text_color(rgb(color))
        .text_xs()
        .cursor_pointer()
        .hover(move |s| s.bg(a(color, 0x22)))
        .child(label)
}

/// A clickable ON/OFF row for the Startup panel.
fn toggle_row(
    id: &'static str,
    label: &str,
    on: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let color = if on { GREEN } else { GREY };
    div()
        .id(id)
        .flex()
        .flex_row()
        .justify_between()
        .items_center()
        .px_2()
        .py_1()
        .border_1()
        .border_color(a(color, 0x55))
        .cursor_pointer()
        .hover(move |s| s.bg(a(color, 0x18)))
        .child(div().text_xs().text_color(rgb(TEXT)).child(label.to_string()))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(color))
                .child(if on { "ON" } else { "OFF" }),
        )
        .on_click(handler)
}

/// A small "LABEL   value" line whose value wraps instead of running off the panel.
fn info_line(label: &str, value: &str) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .gap_2()
        .text_xs()
        .child(div().w(px(56.)).flex_shrink_0().text_color(rgb(GREY)).child(label.to_string()))
        .child(div().flex_1().min_w_0().text_color(rgb(MUTED)).child(value.to_string()))
}

/// The "arc reactor": concentric rings around a pulsing core, coloured by what JARVIS is doing.
fn reactor(color: u32, active: bool) -> impl IntoElement {
    const BOX: f32 = 170.0;
    let ring = move |d: f32, alpha: u8| {
        let off = (BOX - d) / 2.0;
        div()
            .absolute()
            .top(px(off))
            .left(px(off))
            .size(px(d))
            .rounded_full()
            .border_2()
            .border_color(a(color, alpha))
    };
    let core_off = (BOX - 56.0) / 2.0;
    let period = if active { 1100 } else { 3200 };
    let core = div()
        .absolute()
        .top(px(core_off))
        .left(px(core_off))
        .size(px(56.))
        .rounded_full()
        .bg(a(color, 0xdd))
        .with_animation(
            SharedString::from(format!("core-{active}")),
            Animation::new(Duration::from_millis(period))
                .repeat()
                .with_easing(ease_in_out),
            |el, delta| el.opacity(0.45 + 0.55 * (delta * std::f32::consts::PI).sin()),
        );
    div()
        .relative()
        .size(px(BOX))
        .child(ring(166., 0x40))
        .child(ring(132., 0x88))
        .child(ring(98., 0x55))
        .child(core)
}

/// One line of the conversation. The text column shrinks and wraps; the time and name
/// columns keep their width, so long replies never push the layout around.
fn message_row(e: &LogEntry) -> Div {
    let user = e.role == "user";
    let (tag, tag_color) = if user { ("YOU", GREEN) } else { ("JARVIS", CYAN) };
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .gap_3()
        .child(div().w(px(64.)).flex_shrink_0().text_xs().text_color(rgb(MUTED)).child(e.t.clone()))
        .child(
            div()
                .w(px(56.))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(tag_color))
                .child(tag),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(rgb(if user { TEXT } else { REPLY }))
                .child(e.text.clone()),
        )
}

// ------------------------------------------------------------------ the view

struct JarvisUi {
    focus: FocusHandle,
    scroll: ScrollHandle,
    state: State,
    online: bool,
    error: Option<String>,
    client: Option<Client>,
    field: TextField,
    notice: Option<(String, Instant)>,
    quit_armed: Option<Instant>,
    settings: Settings,
    settings_path: PathBuf,
    /// Is "open this window at login" switched on in Windows?
    autostart: bool,
    /// JARVIS is only auto-started once per run of this window.
    launched_once: bool,
    /// A JARVIS this window started, while it is still coming up.
    launch: Option<Launch>,
    launch_started: Option<Instant>,
    /// Why starting JARVIS did not work, shown until JARVIS connects.
    launch_problem: Option<String>,
    jarvis_folder: Option<String>,
    python_in_use: String,
}

impl JarvisUi {
    fn new(cx: &mut Context<Self>) -> Self {
        let settings_path = settings::settings_path();
        let mut ui = JarvisUi {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            state: State::default(),
            online: false,
            error: None,
            client: None,
            field: TextField::new(MAX_INPUT),
            notice: None,
            quit_armed: None,
            settings: Settings::load(&settings_path),
            settings_path,
            autostart: autostart::is_enabled(),
            launched_once: false,
            launch: None,
            launch_started: None,
            launch_problem: None,
            jarvis_folder: None,
            python_in_use: String::new(),
        };
        ui.refresh_paths();
        ui.start_polling(cx);
        ui
    }

    /// Work out, for display, where JARVIS and its Python would be found.
    fn refresh_paths(&mut self) {
        let env_dir = std::env::var("JARVIS_DIR").ok();
        self.jarvis_folder =
            settings::find_jarvis_dir(&self.settings, settings::exe_dir().as_deref(), env_dir.as_deref())
                .ok()
                .map(|p| p.display().to_string());
        self.python_in_use = settings::find_python(&self.settings).display().to_string();
    }

    /// Ask JARVIS for its state twice a second, on a background thread so the window never
    /// freezes. If JARVIS restarts it writes a new token, so the connection file is re-read
    /// after any failure.
    fn start_polling(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let path = default_connection_path();
            let mut client: Option<Client> = None;
            loop {
                if client.is_none() {
                    client = Client::from_file(&path).ok();
                }
                let outcome = match client.clone() {
                    Some(c) => cx.background_executor().spawn(async move { c.state() }).await,
                    None => Err(ClientError::NoConnectionFile(path.display().to_string())),
                };
                if outcome.is_err() {
                    client = None;
                }
                let current = client.clone();
                let alive = this.update(cx, |this, cx| {
                    this.apply(outcome, current);
                    cx.notify();
                });
                if alive.is_err() {
                    break; // the window was closed
                }
                cx.background_executor().timer(Duration::from_millis(500)).await;
            }
        })
        .detach();
    }

    fn apply(&mut self, outcome: Result<State, ClientError>, client: Option<Client>) {
        match outcome {
            Ok(state) => {
                if state.log.len() != self.state.log.len() || state.log.last() != self.state.log.last() {
                    self.scroll.scroll_to_bottom();
                }
                // JARVIS says where it lives and which Python runs it. Remember that, so the
                // window can start it next time without being told.
                if let Some(next) =
                    settings::remember(&self.settings, &state.base_dir, &state.python, |p| p.is_file())
                {
                    if next.save(&self.settings_path).is_ok() {
                        self.settings = next;
                        self.refresh_paths();
                        self.set_notice("Remembered where JARVIS lives, so this window can start it next time.");
                    }
                }
                self.online = true;
                self.error = None;
                self.client = client;
                self.state = state;
                self.launch = None;
                self.launch_started = None;
                self.launch_problem = None;
            }
            Err(e) => {
                self.online = false;
                self.client = None;
                self.error = Some(e.to_string());
                self.check_launch();
                if !self.launched_once && self.settings.launch_jarvis_on_open {
                    self.launched_once = true;
                    self.start_jarvis();
                }
            }
        }
    }

    /// Did the JARVIS we started die straight away? If so, show why.
    fn check_launch(&mut self) {
        let Some(launch) = self.launch.as_mut() else { return };
        if let Ok(Some(status)) = launch.child.try_wait() {
            let tail = settings::log_tail(&launch.log_path, 6);
            self.launch_problem = Some(format!(
                "JARVIS stopped right after it was started ({status}).\n{tail}\nFull log: {}",
                launch.log_path.display()
            ));
            self.launch = None;
            self.launch_started = None;
        }
    }

    fn starting(&self) -> bool {
        !self.online
            && self.launch.is_some()
            && self.launch_started.map(|t| t.elapsed() < Duration::from_secs(180)).unwrap_or(false)
    }

    fn set_notice(&mut self, message: &str) {
        self.notice = Some((message.to_string(), Instant::now()));
    }

    /// Turn "open this window when I log in" on or off in Windows.
    fn toggle_login(&mut self) {
        let want = !self.autostart;
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| autostart::set_enabled(want, &exe));
        match result {
            Ok(()) => {
                self.autostart = want;
                self.set_notice(if want {
                    "This window will open when you log in."
                } else {
                    "This window will no longer open at login."
                });
            }
            Err(e) => self.set_notice(&e),
        }
    }

    fn toggle_launch(&mut self) {
        self.settings.launch_jarvis_on_open = !self.settings.launch_jarvis_on_open;
        let message = match self.settings.save(&self.settings_path) {
            Ok(()) if self.settings.launch_jarvis_on_open => {
                "JARVIS will start when this window opens.".to_string()
            }
            Ok(()) => "JARVIS will no longer start with this window.".to_string(),
            Err(e) => e,
        };
        self.set_notice(&message);
    }

    fn start_jarvis(&mut self) {
        match settings::start_jarvis(&self.settings) {
            Ok(launch) => {
                self.launch = Some(launch);
                self.launch_started = Some(Instant::now());
                self.launch_problem = None;
                self.set_notice("Starting JARVIS. Loading the speech model can take a minute.");
            }
            Err(e) => {
                self.launch_problem = Some(e.clone());
                self.set_notice("JARVIS could not be started. The reason is shown in the conversation panel.");
            }
        }
    }

    /// Send something to JARVIS without blocking the window.
    fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            self.set_notice("JARVIS is offline.");
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { client.perform(&action) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(Some(message)) => this.set_notice(&message),
                    Ok(None) => {}
                    Err(e) => this.set_notice(&e.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.field.text().trim().is_empty() {
            return;
        }
        if self.client.is_none() {
            // Keep what was typed, so nothing is lost while JARVIS is still starting.
            self.set_notice("JARVIS is offline. Your text is kept. Press Enter again once it is up.");
            return;
        }
        let text = self.field.take();
        self.dispatch(Action::Command(text.trim().to_string()), cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.field.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.field.cut() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Windows lets only one program open the clipboard at a time, so a paste can fail for a
    /// split second. Try a few times before giving up.
    fn paste(&mut self, cx: &mut Context<Self>) {
        let mut text = None;
        for attempt in 0..5 {
            if let Some(item) = cx.read_from_clipboard() {
                text = item.text();
                break;
            }
            if attempt < 4 {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        match text.filter(|t| !t.is_empty()) {
            Some(t) => {
                if !self.field.insert(&t) {
                    self.set_notice(&format!("Pasted text was cut to {MAX_INPUT} characters."));
                }
            }
            None => self.set_notice("The clipboard has no text to paste."),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;
        match ks.key.as_str() {
            "enter" if shift => {
                self.field.insert("\n");
            }
            "enter" => self.submit(cx),
            "escape" => self.field.clear(),
            "backspace" => self.field.backspace(ctrl),
            "delete" => self.field.delete(ctrl),
            "left" => self.field.left(shift, ctrl),
            "right" => self.field.right(shift, ctrl),
            "home" => self.field.home(shift),
            "end" => self.field.end(shift),
            // Space has a name but no typed character in GPUI, so it is handled here.
            "space" if !ctrl => {
                self.field.insert(" ");
            }
            "a" if ctrl => self.field.select_all(),
            "c" if ctrl => self.copy(cx),
            "x" if ctrl => self.cut(cx),
            "v" if ctrl => self.paste(cx),
            "insert" if shift => self.paste(cx),
            _ => {
                if !ctrl && !ks.modifiers.alt {
                    if let Some(ch) = &ks.key_char {
                        self.field.insert(ch);
                    }
                }
            }
        }
        cx.notify();
    }

    /// The command line: caret and selection are drawn exactly where they are in the text.
    fn input_line(&self) -> Div {
        let caret = || {
            div().w(px(2.)).h(px(16.)).flex_shrink_0().bg(rgb(CYAN)).with_animation(
                "caret",
                Animation::new(Duration::from_millis(1000)).repeat(),
                |el, delta| el.opacity(if delta < 0.5 { 1.0 } else { 0.0 }),
            )
        };
        let mut line = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_sm()
            .text_color(rgb(TEXT));
        if self.field.is_empty() {
            return line.child(caret()).child(
                div()
                    .ml_1()
                    .text_color(rgb(MUTED))
                    .child("Type a request and press Enter, or hold INSERT to talk"),
            );
        }
        let view = self.field.view(INPUT_COLUMNS);
        if view.clipped_left {
            line = line.child(div().text_color(rgb(MUTED)).child("\u{2026}"));
        }
        if !view.before.is_empty() {
            line = line.child(nb(&view.before));
        }
        if !view.caret_after_selection {
            line = line.child(caret());
        }
        if !view.selected.is_empty() {
            line = line.child(div().bg(a(CYAN, 0x55)).child(nb(&view.selected)));
        }
        if view.caret_after_selection {
            line = line.child(caret());
        }
        if !view.after.is_empty() {
            line = line.child(nb(&view.after));
        }
        if view.clipped_right {
            line = line.child(div().text_color(rgb(MUTED)).child("\u{2026}"));
        }
        line
    }

    fn timer_row(&self, t: &Timer, cx: &mut Context<Self>) -> Stateful<Div> {
        let ringing = t.status == "ringing";
        let done = t.status == "done";
        let timer_running = t.kind == "timer" && t.status == "active";
        let color = if ringing {
            RED
        } else if done {
            GREY
        } else if timer_running && t.remaining_s <= 10 {
            AMBER
        } else {
            CYAN
        };
        let right = if timer_running {
            format_remaining(t.remaining_s)
        } else if ringing {
            "RINGING".to_string()
        } else if done {
            "DONE".to_string()
        } else {
            t.when.clone()
        };
        let detail = {
            let kind = if t.kind == "alarm" { "ALARM" } else { "TIMER" };
            if t.repeat != "none" && !t.repeat.is_empty() {
                format!("{kind} {}  -  REPEATS {}", t.id, t.repeat.to_uppercase())
            } else {
                format!("{kind} {}", t.id)
            }
        };
        let which = t.id.to_string();
        div()
            .id(("timer", t.id as usize))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_1()
            .border_color(a(color, 0x44))
            .bg(a(color, 0x0d))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(div().min_w_0().text_sm().text_color(rgb(TEXT)).child(t.title()))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(color))
                            .child(right),
                    ),
            )
            .child(
                div()
                    .h(px(4.))
                    .w_full()
                    .bg(a(CYAN, 0x22))
                    .child(div().h(px(4.)).w(relative(t.fraction_left())).bg(rgb(color))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(div().min_w_0().text_xs().text_color(rgb(MUTED)).child(detail))
                    .child(
                        hud_button(("cancel", t.id as usize), "CANCEL".to_string(), GREY).on_click(
                            cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                                this.dispatch(
                                    Action::Timer(TimerRequest::Cancel { which: which.clone() }),
                                    cx,
                                );
                            }),
                        ),
                    ),
            )
    }
}

impl Render for JarvisUi {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let starting = self.starting();
        let color = if starting { AMBER } else { status_color(&self.state.status, self.online) };
        let active = starting || (self.online && self.state.status != "idle");
        let label = if starting {
            "Starting"
        } else if self.online {
            status_label(&self.state.status)
        } else {
            "Offline"
        };
        let (clock, date) = clock_parts(&self.state.now);
        let muted = self.state.muted;
        let quit_armed = self
            .quit_armed
            .map(|t| t.elapsed() < Duration::from_secs(4))
            .unwrap_or(false);
        let notice = self
            .notice
            .as_ref()
            .filter(|(_, t)| t.elapsed() < Duration::from_secs(8))
            .map(|(m, _)| m.clone());

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(a(CYAN, 0x40))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(CYAN))
                            .child("J.A.R.V.I.S."),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("JUST A RATHER VERY INTELLIGENT SYSTEM"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        hud_button("btn-mute", if muted { "UNMUTE" } else { "MUTE" }.to_string(), CYAN)
                            .on_click(cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                                this.dispatch(Action::Mute(!muted), cx);
                            })),
                    )
                    .child(
                        hud_button("btn-stop", "STOP".to_string(), AMBER).on_click(cx.listener(
                            |this, _e: &ClickEvent, _w, cx| this.dispatch(Action::Interrupt, cx),
                        )),
                    )
                    .child(
                        hud_button(
                            "btn-quit",
                            if quit_armed { "CLICK AGAIN TO SHUT DOWN" } else { "SHUTDOWN" }.to_string(),
                            RED,
                        )
                        .on_click(cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                            if quit_armed {
                                this.quit_armed = None;
                                this.dispatch(Action::Quit, cx);
                            } else {
                                this.quit_armed = Some(Instant::now());
                            }
                            cx.notify();
                        })),
                    ),
            );

        let status_panel = panel("System status")
            .items_center()
            .child(reactor(color, active))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(color))
                    .child(label.to_uppercase()),
            )
            .child(
                div()
                    .text_3xl()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(CYAN))
                    .child(clock),
            )
            .child(div().text_xs().text_color(rgb(MUTED)).child(date))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!("MODEL  {}", self.state.model.to_uppercase()))
                    .child(if self.state.text_only { "INPUT  KEYBOARD ONLY" } else { "INPUT  VOICE + KEYBOARD" })
                    .child(if muted { "SPEECH  MUTED" } else { "SPEECH  ON" }),
            );

        let mut timers_panel = panel("Timers and alarms");
        if self.state.timers.is_empty() {
            timers_panel = timers_panel.child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("NOTHING SET. SAY \"SET A TIMER FOR TEN MINUTES\" OR USE THE BUTTONS."),
            );
        }
        let rows: Vec<Stateful<Div>> = self.state.timers.iter().map(|t| self.timer_row(t, cx)).collect();
        timers_panel = timers_panel.children(rows).child(
            div().flex().flex_row().flex_wrap().gap_2().pt_1().children(
                [1.0_f64, 5.0, 10.0, 30.0].into_iter().map(|minutes| {
                    hud_button(("quick", minutes as usize), format!("+{} MIN", minutes as u32), CYAN)
                        .on_click(cx.listener(move |this, _e: &ClickEvent, _w, cx| {
                            this.dispatch(Action::Timer(TimerRequest::minutes(minutes, "")), cx);
                        }))
                }),
            ),
        );

        let mut startup_panel = panel("Startup")
            .child(toggle_row(
                "tog-login",
                "OPEN THIS WINDOW AT LOGIN",
                self.autostart,
                cx.listener(|this, _e: &ClickEvent, _w, cx| {
                    this.toggle_login();
                    cx.notify();
                }),
            ))
            .child(toggle_row(
                "tog-jarvis",
                "START JARVIS WITH THIS WINDOW",
                self.settings.launch_jarvis_on_open,
                cx.listener(|this, _e: &ClickEvent, _w, cx| {
                    this.toggle_launch();
                    cx.notify();
                }),
            ))
            .child(info_line("FOLDER", self.jarvis_folder.as_deref().unwrap_or("NOT FOUND YET")))
            .child(info_line("PYTHON", &self.python_in_use));
        if !self.online && !starting {
            startup_panel = startup_panel.child(
                hud_button("btn-start", "START JARVIS NOW".to_string(), GREEN).on_click(cx.listener(
                    |this, _e: &ClickEvent, _w, cx| {
                        this.start_jarvis();
                        cx.notify();
                    },
                )),
            );
        }

        let mut log = div()
            .id("log")
            .w_full()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        if !self.online {
            let mut offline = div().w_full().flex().flex_col().gap_1();
            if starting {
                offline = offline
                    .child(div().text_sm().text_color(rgb(AMBER)).child("STARTING JARVIS..."))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(
                        "Loading the speech model takes up to a minute. This window connects by itself.",
                    ));
            } else {
                offline = offline.child(div().text_sm().text_color(rgb(AMBER)).child("LINK OFFLINE"));
            }
            if let Some(problem) = &self.launch_problem {
                offline = offline.child(div().w_full().text_xs().text_color(rgb(RED)).child(problem.clone()));
            } else if !starting {
                offline = offline.child(div().text_xs().text_color(rgb(MUTED)).child(
                    "Use START JARVIS NOW (bottom left), or start it yourself with python jarvis.py.",
                ));
            }
            if let Some(error) = &self.error {
                offline = offline.child(div().w_full().text_xs().text_color(rgb(GREY)).child(error.clone()));
            }
            log = log.child(offline);
        }
        log = log.children(self.state.log.iter().map(message_row));

        let input_bar = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_1()
            .border_color(a(CYAN, 0x66))
            .bg(a(0x000000, 0x66))
            .child(div().flex_shrink_0().text_color(rgb(CYAN)).child(">"))
            .child(self.input_line());

        let conversation = panel("Conversation")
            .w_full()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(log)
            .child(input_bar);

        let footer = div()
            .flex()
            .flex_row()
            .justify_between()
            .gap_4()
            .px_5()
            .py_2()
            .border_t_1()
            .border_color(a(CYAN, 0x30))
            .text_xs()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(if self.online { GREEN } else { RED })))
                    .child(
                        div()
                            .text_color(rgb(if self.online { GREEN } else { RED }))
                            .child(if self.online { "LINK ESTABLISHED" } else { "LINK OFFLINE" }),
                    ),
            )
            .child(div().flex_shrink_0().text_color(rgb(GREY)).child("BY ABYSS743"))
            .child(div().min_w_0().text_color(rgb(MUTED)).child(notice.unwrap_or_default()));

        div()
            .id("root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                this.key_down(event, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(MONO)
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .gap_4()
                    .p_4()
                    .child(
                        div()
                            .id("left")
                            .w(px(360.))
                            .flex_shrink_0()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .overflow_y_scroll()
                            .child(status_panel)
                            .child(timers_panel)
                            .child(startup_panel),
                    )
                    .child(div().flex_1().min_w_0().min_h_0().flex().flex_col().child(conversation)),
            )
            .child(footer)
    }
}

/// The window has no console, so write any crash to jarvis-ui-crash.log next to the program.
fn install_crash_log() {
    std::panic::set_hook(Box::new(|info| {
        let dir = settings::exe_dir().unwrap_or_else(std::env::temp_dir);
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("jarvis-ui-crash.log"))
            .and_then(|mut f| {
                use std::io::Write;
                f.write_all(format!("{info}\n").as_bytes())
            });
    }));
}

fn main() {
    install_crash_log();
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1120.), px(740.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("J.A.R.V.I.S.".into()),
                ..Default::default()
            }),
            window_min_size: Some(size(px(900.), px(600.))),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(JarvisUi::new);
            window.focus(&view.read(cx).focus.clone());
            view
        })
        .unwrap();
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
