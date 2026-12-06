use hd60::picture::Signal;
use hd60::supervisor::{Command, Event, Status, Supervisor, SupervisorConfig};
use std::time::{Duration, Instant};

/// Frames in these tests belong to the first session.
const CUR: u64 = 1;

fn sup() -> (Supervisor, Instant) {
    (Supervisor::new(SupervisorConfig::default()), Instant::now())
}
fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s)
}
fn starts(c: &[Command]) -> Vec<u64> {
    c.iter()
        .filter_map(|c| {
            if let Command::StartSession(g) = c {
                Some(*g)
            } else {
                None
            }
        })
        .collect()
}
fn stops(c: &[Command]) -> Vec<u64> {
    c.iter()
        .filter_map(|c| {
            if let Command::StopSession(g) = c {
                Some(*g)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn defaults() {
    let c = SupervisorConfig::default();
    assert_eq!(
        (c.grace, c.reinit_after, c.retry_after),
        (secs(5.0), secs(6.0), secs(2.0))
    );
}

#[test]
fn first_reader_starts_the_card_and_shows_starting() {
    let (mut s, t) = sup();
    assert_eq!(s.showing_status(), Some(&Status::Idle));
    let c = s.handle(Event::Usage(true), t);
    assert_eq!(starts(&c).len(), 1);
    assert_eq!(s.showing_status(), Some(&Status::Starting));
}

#[test]
fn live_frames_clear_the_status() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(CUR, Signal::Live), t + secs(2.0));
    assert_eq!(s.showing_status(), None);
}

#[test]
fn last_reader_stops_the_card_only_after_grace() {
    let (mut s, t) = sup();
    let g = starts(&s.handle(Event::Usage(true), t))[0];
    assert!(stops(&s.handle(Event::Usage(false), t + secs(10.0))).is_empty());
    assert!(stops(&s.handle(Event::Tick, t + secs(14.0))).is_empty());
    assert_eq!(stops(&s.handle(Event::Tick, t + secs(15.1))), [g]);
    assert_eq!(s.showing_status(), Some(&Status::Idle));
}

#[test]
fn reader_returning_within_grace_keeps_the_session() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Usage(false), t + secs(1.0));
    let c = s.handle(Event::Usage(true), t + secs(3.0));
    assert!(starts(&c).is_empty() && stops(&c).is_empty());
    assert!(stops(&s.handle(Event::Tick, t + secs(20.0))).is_empty());
}

#[test]
fn no_signal_triggers_reinit() {
    let (mut s, t) = sup();
    let g = starts(&s.handle(Event::Usage(true), t))[0];
    s.handle(Event::Frame(CUR, Signal::NoSignal), t + secs(2.0));
    assert_eq!(s.showing_status(), Some(&Status::NoSignal));
    assert!(stops(&s.handle(Event::Tick, t + secs(7.0))).is_empty());
    let c = s.handle(Event::Frame(CUR, Signal::NoSignal), t + secs(8.1));
    assert_eq!(stops(&c), [g]);
    let g2 = starts(&c)[0];
    assert_ne!(g, g2);
    assert_eq!(
        s.showing_status(),
        Some(&Status::NoSignal),
        "keep telling the user while re-initialising"
    );
}

#[test]
fn blank_shows_blank_and_reinits() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(CUR, Signal::Blank), t + secs(1.0));
    assert_eq!(s.showing_status(), Some(&Status::Blank));
    let c = s.handle(Event::Tick, t + secs(7.1));
    assert_eq!(stops(&c).len(), 1);
    assert_eq!(starts(&c).len(), 1);
}

#[test]
fn a_live_frame_resets_the_reinit_timer() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(CUR, Signal::NoSignal), t + secs(1.0));
    s.handle(Event::Frame(CUR, Signal::Live), t + secs(5.0));
    s.handle(Event::Frame(CUR, Signal::NoSignal), t + secs(6.0));
    assert!(stops(&s.handle(Event::Tick, t + secs(10.0))).is_empty());
}

#[test]
fn session_error_while_in_use_shows_error_and_retries() {
    let (mut s, t) = sup();
    let g = starts(&s.handle(Event::Usage(true), t))[0];
    s.handle(
        Event::SessionEnded(g, Err("Unplug the HD60 and plug it back in".into())),
        t + secs(1.0),
    );
    assert_eq!(
        s.showing_status(),
        Some(&Status::Error("Unplug the HD60 and plug it back in".into()))
    );
    assert!(starts(&s.handle(Event::Tick, t + secs(2.5))).is_empty());
    assert_eq!(starts(&s.handle(Event::Tick, t + secs(3.1))).len(), 1);
}

#[test]
fn stale_session_end_is_ignored() {
    let (mut s, t) = sup();
    let g = starts(&s.handle(Event::Usage(true), t))[0];
    let c = s.handle(Event::Frame(CUR, Signal::Blank), t + secs(1.0));
    assert!(c.is_empty());
    let g2 = starts(&s.handle(Event::Tick, t + secs(7.5)))[0];
    // The old session reports its (requested) end after the new one started.
    let c = s.handle(Event::SessionEnded(g, Ok(())), t + secs(7.6));
    assert!(c.is_empty());
    assert!(stops(&s.handle(Event::Tick, t + secs(8.0))).is_empty());
    let _ = g2;
}

#[test]
fn session_end_when_nobody_watches_does_nothing() {
    let (mut s, t) = sup();
    let g = starts(&s.handle(Event::Usage(true), t))[0];
    s.handle(Event::Usage(false), t + secs(1.0));
    let c = s.handle(Event::SessionEnded(g, Err("x".into())), t + secs(2.0));
    assert!(c.is_empty());
    assert!(starts(&s.handle(Event::Tick, t + secs(10.0))).is_empty());
    assert_eq!(s.showing_status(), Some(&Status::Idle));
}

mod slots {
    use hd60::supervisor::SessionSlots;

    #[test]
    fn starts_immediately_when_the_card_is_free() {
        let mut s = SessionSlots::default();
        assert!(s.request_start(1));
        assert!(s.is_active(1));
    }

    #[test]
    fn restart_waits_for_the_old_session_to_release_the_card() {
        let mut s = SessionSlots::default();
        assert!(s.request_start(1));
        assert!(!s.request_start(2), "card still held by session 1");
        assert_eq!(s.ended(1), Some(2), "session 2 launches once 1 has ended");
        assert!(s.is_active(2));
    }

    #[test]
    fn stopping_a_pending_session_cancels_it() {
        let mut s = SessionSlots::default();
        s.request_start(1);
        s.request_start(2);
        assert!(!s.request_stop(2), "nothing to signal: it never ran");
        assert_eq!(s.ended(1), None);
    }

    #[test]
    fn stopping_an_active_session_signals_it() {
        let mut s = SessionSlots::default();
        s.request_start(1);
        assert!(s.request_stop(1));
    }
}

#[test]
fn frames_from_an_old_session_are_ignored() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(1, Signal::Blank), t + secs(1.0));
    let c = s.handle(Event::Tick, t + secs(7.1)); // re-init: session 2 starts
    assert_eq!(starts(&c), [2]);
    // Session 1's last frames arrive late; they must not count against session 2.
    s.handle(Event::Frame(1, Signal::Blank), t + secs(7.2));
    assert!(
        stops(&s.handle(Event::Tick, t + secs(13.5))).is_empty(),
        "session 2 was judged by session 1's frames"
    );
}

#[test]
fn cold_start_is_not_reported_as_no_signal() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    // Booting the card takes a few seconds before the first frame.
    s.handle(Event::Tick, t + secs(4.0));
    assert_eq!(s.showing_status(), Some(&Status::Starting));
}

#[test]
fn a_session_that_never_delivers_frames_counts_as_no_signal() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Tick, t + secs(8.5));
    assert_eq!(s.showing_status(), Some(&Status::NoSignal));
}

#[test]
fn frames_stopping_mid_session_counts_as_no_signal() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(CUR, Signal::Live), t + secs(2.0));
    s.handle(Event::Tick, t + secs(4.5));
    assert_eq!(s.showing_status(), None);
    s.handle(Event::Tick, t + secs(5.5));
    assert_eq!(s.showing_status(), Some(&Status::NoSignal));
}

#[test]
fn a_black_scene_after_a_live_picture_is_content_not_blank() {
    // Loading screens and fades are black too; once the session has shown a picture, black
    // frames are passed through and never trigger the HDCP message or a re-init.
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(CUR, Signal::Live), t + secs(2.0));
    s.handle(Event::Frame(CUR, Signal::Blank), t + secs(3.0));
    assert_eq!(
        s.showing_status(),
        None,
        "black content must be shown, not replaced"
    );
    let c = s.handle(Event::Frame(CUR, Signal::Blank), t + secs(20.0));
    assert!(stops(&c).is_empty(), "no re-init during a long black scene");
}

#[test]
fn reconfiguring_shows_switching_instead_of_no_signal() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(CUR, Signal::Live), t + secs(2.0));
    s.handle(Event::Reconfiguring(CUR, "720p60".into()), t + secs(10.0));
    assert_eq!(
        s.showing_status(),
        Some(&Status::Switching("720p60".into()))
    );
    // Setting the card up again takes ~4 s without frames: no "no signal", no re-init.
    let c = s.handle(Event::Tick, t + secs(15.0));
    assert!(stops(&c).is_empty());
    assert_eq!(
        s.showing_status(),
        Some(&Status::Switching("720p60".into()))
    );
    s.handle(Event::Frame(CUR, Signal::Live), t + secs(15.5));
    assert_eq!(s.showing_status(), None);
}

#[test]
fn reconfiguring_from_an_old_session_is_ignored() {
    let (mut s, t) = sup();
    s.handle(Event::Usage(true), t);
    s.handle(Event::Frame(CUR, Signal::Live), t + secs(2.0));
    s.handle(Event::Reconfiguring(99, "720p60".into()), t + secs(3.0));
    assert_eq!(s.showing_status(), None);
}
