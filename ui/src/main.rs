//! A JARVIS-style heads-up display for `jarvis.py`, built with GPUI.
//!
//! This window is only a view: JARVIS keeps doing the thinking, listening and speaking.
//! The window polls JARVIS's local connection twice a second, shows the conversation and
//! the timers and alarms, and sends your typed requests and button presses back.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    div, prelude::*, px, relative, rgb, rgba, size, Animation, AnimationExt as _, App,
    Application, Bounds, ClickEvent, Context, Div, ElementId, FocusHandle, FontWeight,
    KeyDownEvent, Rgba, ScrollHandle, SharedString, Stateful, TitlebarOptions, Window,
    WindowBounds, WindowOptions, ease_in_out,
};
use jarvis_client::{
    autostart, clock_parts, default_connection_path, format_remaining,
    settings::{self, Settings},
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

/// A colour with transparency, e.g. a(CYAN, 0x40).
fn a(color: u32, alpha: u8) -> Rgba {
    rgba((color << 8) | alpha as u32)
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

fn message_row(e: &LogEntry) -> Div {
    let user = e.role == "user";
    let (tag, tag_color) = if user { ("YOU", GREEN) } else { ("JARVIS", CYAN) };
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap_3()
        .child(div().w(px(64.)).text_xs().text_color(rgb(MUTED)).child(e.t.clone()))
        .child(
            div()
                .w(px(56.))
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(tag_color))
                .child(tag),
        )
        .child(
            div()
                .flex_1()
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
    input: String,
    notice: Option<(String, Instant)>,
    quit_armed: Option<Instant>,
    settings: Settings,
    settings_path: PathBuf,
    /// Is "open this window at login" switched on in Windows?
    autostart: bool,
    /// JARVIS is only auto-started once per run of this window.
    launched_once: bool,
}

impl JarvisUi {
    fn new(cx: &mut Context<Self>) -> Self {
        let settings_path = settings::settings_path();
        let ui = JarvisUi {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            state: State::default(),
            online: false,
            error: None,
            client: None,
            input: String::new(),
            notice: None,
            quit_armed: None,
            settings: Settings::load(&settings_path),
            settings_path,
            autostart: autostart::is_enabled(),
            launched_once: false,
        };
        ui.start_polling(cx);
        ui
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
                self.online = true;
                self.error = None;
                self.client = client;
                self.state = state;
            }
            Err(e) => {
                self.online = false;
                self.client = None;
                self.error = Some(e.to_string());
                if !self.launched_once && self.settings.launch_jarvis_on_open {
                    self.launched_once = true;
                    self.start_jarvis();
                }
            }
        }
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
            Ok(()) => self.set_notice("Starting JARVIS. It takes a moment to load."),
            Err(e) => self.set_notice(&e),
        }
    }

    /// Send something to JARVIS without blocking the window.
    fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            self.set_notice("JARVIS is offline. Start jarvis.py first.");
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
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.clear();
        self.dispatch(Action::Command(text), cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = &ks.modifiers;
        match ks.key.as_str() {
            "enter" => self.submit(cx),
            "backspace" => {
                self.input.pop();
            }
            "escape" => self.input.clear(),
            "v" if m.control || m.platform => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.input.push_str(&text.replace(['\r', '\n'], " "));
                }
            }
            _ => {
                if !m.control && !m.alt && !m.platform {
                    if let Some(ch) = &ks.key_char {
                        if !ch.chars().any(|c| c.is_control()) {
                            self.input.push_str(ch);
                        }
                    }
                }
            }
        }
        // JARVIS accepts at most 500 characters per request.
        if self.input.chars().count() > 500 {
            self.input = self.input.chars().take(500).collect();
        }
        cx.notify();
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
                    .child(div().text_sm().text_color(rgb(TEXT)).child(t.title()))
                    .child(div().text_sm().font_weight(FontWeight::BOLD).text_color(rgb(color)).child(right)),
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
                    .child(div().text_xs().text_color(rgb(MUTED)).child(detail))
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
        let color = status_color(&self.state.status, self.online);
        let active = self.online && self.state.status != "idle";
        let label = if self.online { status_label(&self.state.status) } else { "Offline" };
        let (clock, date) = clock_parts(&self.state.now);
        let muted = self.state.muted;
        let quit_armed = self
            .quit_armed
            .map(|t| t.elapsed() < Duration::from_secs(4))
            .unwrap_or(false);
        let notice = self
            .notice
            .as_ref()
            .filter(|(_, t)| t.elapsed() < Duration::from_secs(6))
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
            div().flex().flex_row().gap_2().pt_1().children(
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
            ));
        if !self.online {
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
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        if !self.online {
            log = log.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_sm().text_color(rgb(AMBER)).child("LINK OFFLINE"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(
                        "Start JARVIS (python jarvis.py). This window reconnects by itself.",
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(GREY))
                            .child(self.error.clone().unwrap_or_default()),
                    ),
            );
        }
        log = log.children(self.state.log.iter().map(message_row));

        let input_bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_1()
            .border_color(a(CYAN, 0x66))
            .bg(a(0x000000, 0x66))
            .child(div().text_color(rgb(CYAN)).child(">"))
            .child(if self.input.is_empty() {
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child("Type a request and press Enter, or hold INSERT to talk")
            } else {
                div().text_sm().text_color(rgb(TEXT)).child(self.input.clone())
            })
            .child(div().w(px(2.)).h(px(16.)).bg(rgb(CYAN)).with_animation(
                "caret",
                Animation::new(Duration::from_millis(1000)).repeat(),
                |el, delta| el.opacity(if delta < 0.5 { 1.0 } else { 0.0 }),
            ));

        let conversation = panel("Conversation")
            .flex_1()
            .min_h_0()
            .child(log)
            .child(input_bar);

        let footer = div()
            .flex()
            .flex_row()
            .justify_between()
            .px_5()
            .py_2()
            .border_t_1()
            .border_color(a(CYAN, 0x30))
            .text_xs()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(if self.online { GREEN } else { RED })))
                    .child(
                        div()
                            .text_color(rgb(if self.online { GREEN } else { RED }))
                            .child(if self.online { "LINK ESTABLISHED" } else { "LINK OFFLINE" }),
                    ),
            )
            .child(div().text_color(rgb(GREY)).child("BY ABYSS743"))
            .child(div().text_color(rgb(MUTED)).child(notice.unwrap_or_default()));

        div()
            .id("root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                this.key_down(event, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(MONO)
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .gap_4()
                    .p_4()
                    .child(
                        div()
                            .id("left")
                            .w(px(360.))
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .overflow_y_scroll()
                            .child(status_panel)
                            .child(timers_panel)
                            .child(startup_panel),
                    )
                    .child(div().flex_1().min_w_0().flex().flex_col().child(conversation)),
            )
            .child(footer)
    }
}

/// The window has no console, so write any crash to jarvis-ui-crash.log next to the program.
fn install_crash_log() {
    std::panic::set_hook(Box::new(|info| {
        let dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir);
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
