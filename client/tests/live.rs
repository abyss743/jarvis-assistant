//! Talks to a REAL running `jarvis.py` connection. Skipped unless JARVIS_TEST_CONNECTION
//! points at its ui_connection.json (the Python test harness sets this).

use jarvis_client::{Action, Client, ClientError, Connection, TimerRequest};
use std::path::PathBuf;

fn client() -> Option<Client> {
    let path = std::env::var("JARVIS_TEST_CONNECTION").ok()?;
    Some(Client::from_file(&PathBuf::from(path)).expect("connection file"))
}

#[test]
fn live_round_trip() {
    let Some(c) = client() else {
        eprintln!("skipped: JARVIS_TEST_CONNECTION is not set");
        return;
    };

    // state
    let s = c.state().expect("state");
    assert_eq!(s.status, "idle");
    assert!(!s.model.is_empty());
    // JARVIS tells the window where it lives and which Python runs it, so the window can
    // start it next time.
    assert!(!s.base_dir.is_empty() && !s.python.is_empty(), "base_dir {:?}, python {:?}", s.base_dir, s.python);
    assert!(s.timers.is_empty());

    // timers: set, see a live countdown, cancel
    let answer = c.timer(&TimerRequest::minutes(5.0, "rust test")).expect("set timer");
    assert!(answer.contains("Timer 1 set for 5 minutes"), "got: {answer}");
    let s = c.state().unwrap();
    assert_eq!(s.timers.len(), 1);
    let t = &s.timers[0];
    assert_eq!(t.title(), "rust test");
    assert!(t.remaining_s > 280 && t.remaining_s <= 300, "remaining {}", t.remaining_s);
    assert!(t.fraction_left() > 0.9);
    assert!(t.when.starts_with("today at"));

    let answer = c
        .timer(&TimerRequest::SetAlarm { time: "6:15 am".into(), label: "gym".into(), repeat: "weekdays".into() })
        .expect("set alarm");
    assert!(answer.contains("Alarm 2 set") && answer.contains("weekdays"), "got: {answer}");
    let s = c.state().unwrap();
    let alarm = s.timers.iter().find(|t| t.kind == "alarm").expect("alarm listed");
    assert_eq!(alarm.repeat, "weekdays");

    let answer = c.timer(&TimerRequest::Cancel { which: "1".into() }).unwrap();
    assert!(answer.contains("Cancelled timer 1"), "got: {answer}");
    assert_eq!(c.state().unwrap().timers.len(), 1);

    // a typed command, mute, stop
    c.send_command("what time is it").expect("command");
    assert!(c.send_command("   ").is_err(), "blank commands are refused by JARVIS");
    c.set_muted(true).unwrap();
    assert!(c.state().unwrap().muted);
    c.set_muted(false).unwrap();
    assert!(!c.state().unwrap().muted);
    c.interrupt().unwrap();

    // JARVIS's conversation log reaches the window
    let s = c.state().unwrap();
    assert!(s.log.iter().any(|e| e.role == "jarvis" && e.text.contains("Good evening")), "log: {:?}", s.log);
}

#[test]
fn live_rejects_a_wrong_token() {
    let Some(c) = client() else {
        eprintln!("skipped: JARVIS_TEST_CONNECTION is not set");
        return;
    };
    let path = std::env::var("JARVIS_TEST_CONNECTION").unwrap();
    let real = Connection::load(&PathBuf::from(path)).unwrap();
    drop(c);
    let imposter = Client::new(Connection { port: real.port, token: "not-the-token".into() });
    let err = imposter.state().unwrap_err();
    assert!(matches!(err, ClientError::Http { status: 401, .. }), "got {err:?}");
    assert!(err.is_auth());
}

#[test]
fn live_actions_as_the_window_sends_them() {
    let Some(c) = client() else {
        eprintln!("skipped: JARVIS_TEST_CONNECTION is not set");
        return;
    };
    let msg = c.perform(&Action::Timer(TimerRequest::minutes(1.0, "window timer"))).unwrap();
    assert!(msg.unwrap().contains("set for 1 minute"));
    let before = c.state().unwrap().timers.len();
    let id = c.state().unwrap().timers.iter().find(|t| t.label == "window timer").unwrap().id;
    let msg = c.perform(&Action::Timer(TimerRequest::Cancel { which: id.to_string() })).unwrap();
    assert!(msg.unwrap().contains("Cancelled"));
    assert_eq!(c.state().unwrap().timers.len(), before - 1);

    assert_eq!(c.perform(&Action::Mute(true)).unwrap().as_deref(), Some("Speech muted."));
    assert_eq!(c.perform(&Action::Mute(false)).unwrap().as_deref(), Some("Speech on."));
    assert_eq!(c.perform(&Action::Command("hello there".into())).unwrap(), None);
    assert_eq!(c.perform(&Action::Interrupt).unwrap(), None);

    let s = c.state().unwrap();
    assert!(s.now.len() >= 19, "now should be an ISO timestamp, got {:?}", s.now);
}
