//! When to run the card, and what the camera should show. A pure state machine: the daemon feeds
//! it events with timestamps and executes the commands it returns, so every policy here is
//! testable without hardware.

use crate::picture::Signal;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Whether any app is streaming from the camera.
    Usage(bool),
    /// The classification of a decoded frame from session `id` (frames of other sessions are
    /// ignored: a re-initialised session must not be judged by its predecessor's frames).
    Frame(u64, Signal),
    /// A capture session ended: `Ok` when it was asked to stop, `Err(message)` otherwise.
    SessionEnded(u64, Result<(), String>),
    /// Session `id` is setting the card up again for a newly detected input format.
    Reconfiguring(u64, String),
    /// Time passed.
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    StartSession(u64),
    StopSession(u64),
}

/// What the camera shows instead of the live picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nobody is watching; the card is off.
    Idle,
    Starting,
    NoSignal,
    Blank,
    /// The card is being set up for another input format (named).
    Switching(String),
    /// The card failed; the message says what to do.
    Error(String),
}

#[derive(Debug, Clone, Copy)]
pub struct SupervisorConfig {
    /// How long the card keeps running after the last app stops streaming.
    pub grace: Duration,
    /// How long a no-signal or blank picture lasts before the card is re-initialised (the card
    /// only detects its input during init).
    pub reinit_after: Duration,
    /// Delay before restarting after a failed session.
    pub retry_after: Duration,
    /// A session that has delivered no frame this long after starting counts as "no signal"
    /// (booting the card takes 2-4 s).
    pub first_frame_timeout: Duration,
    /// A running session whose frames stop for this long counts as "no signal".
    pub frame_timeout: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        SupervisorConfig {
            grace: Duration::from_secs(5),
            reinit_after: Duration::from_secs(6),
            retry_after: Duration::from_secs(2),
            first_frame_timeout: Duration::from_secs(8),
            frame_timeout: Duration::from_secs(3),
        }
    }
}

#[derive(Debug)]
enum Session {
    Off,
    Running {
        id: u64,
        bad_since: Option<Instant>,
        started: Instant,
        last_frame: Option<Instant>,
        /// The session has shown a live picture: later black frames are content (fades,
        /// loading screens), not an HDCP-blanked input.
        seen_live: bool,
    },
    Waiting {
        until: Instant,
    },
}

pub struct Supervisor {
    cfg: SupervisorConfig,
    in_use: bool,
    stop_at: Option<Instant>,
    session: Session,
    status: Option<Status>,
    next_id: u64,
}

impl Supervisor {
    pub fn new(cfg: SupervisorConfig) -> Self {
        Supervisor {
            cfg,
            in_use: false,
            stop_at: None,
            session: Session::Off,
            status: Some(Status::Idle),
            next_id: 1,
        }
    }

    /// `None` while live frames should be shown; otherwise the status screen to show.
    pub fn showing_status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    pub fn handle(&mut self, ev: Event, now: Instant) -> Vec<Command> {
        let mut out = Vec::new();
        match ev {
            Event::Usage(true) => {
                self.in_use = true;
                self.stop_at = None;
                if matches!(self.session, Session::Off) {
                    self.start(&mut out, Status::Starting, now);
                }
            }
            Event::Usage(false) => {
                self.in_use = false;
                self.stop_at = Some(now + self.cfg.grace);
            }
            Event::Frame(frame_id, signal) => {
                if let Session::Running {
                    id,
                    bad_since,
                    last_frame,
                    seen_live,
                    ..
                } = &mut self.session
                    && *id == frame_id
                {
                    *last_frame = Some(now);
                    // Black after a live picture is content, not a blanked input.
                    let signal = if signal == Signal::Blank && *seen_live {
                        Signal::Live
                    } else {
                        signal
                    };
                    match signal {
                        Signal::Live => {
                            *seen_live = true;
                            *bad_since = None;
                            self.status = None;
                        }
                        Signal::NoSignal | Signal::Blank => {
                            bad_since.get_or_insert(now);
                            self.status = Some(if signal == Signal::NoSignal {
                                Status::NoSignal
                            } else {
                                Status::Blank
                            });
                        }
                    }
                }
            }
            Event::SessionEnded(id, result) => {
                if matches!(self.session, Session::Running { id: current, .. } if current == id) {
                    match result {
                        Err(msg) if self.in_use => {
                            self.status = Some(Status::Error(msg));
                            self.session = Session::Waiting {
                                until: now + self.cfg.retry_after,
                            };
                        }
                        _ => {
                            self.session = Session::Off;
                            if !self.in_use {
                                self.status = Some(Status::Idle);
                            }
                        }
                    }
                }
            }
            Event::Reconfiguring(id, input) => {
                if let Session::Running {
                    id: current,
                    bad_since,
                    started,
                    last_frame,
                    ..
                } = &mut self.session
                    && *current == id
                {
                    // Frames pause while the card is set up again: restart the first-frame
                    // allowance so the watchdog doesn't call it "no signal".
                    *bad_since = None;
                    *started = now;
                    *last_frame = None;
                    self.status = Some(Status::Switching(input));
                }
            }
            Event::Tick => {}
        }
        self.on_time(now, &mut out);
        out
    }

    /// Timers: grace expiry, re-init after a bad picture, retry after an error.
    fn on_time(&mut self, now: Instant, out: &mut Vec<Command>) {
        if !self.in_use && self.stop_at.is_some_and(|t| now >= t) {
            self.stop_at = None;
            if let Session::Running { id, .. } = self.session {
                out.push(Command::StopSession(id));
            }
            self.session = Session::Off;
            self.status = Some(Status::Idle);
            return;
        }
        // Watchdog: no frames at all (or no more frames) means no usable signal.
        if let Session::Running {
            started,
            last_frame,
            bad_since,
            ..
        } = &mut self.session
        {
            let starved = match last_frame {
                None => now.duration_since(*started) >= self.cfg.first_frame_timeout,
                Some(t) => now.duration_since(*t) >= self.cfg.frame_timeout,
            };
            if starved {
                bad_since.get_or_insert(now);
                self.status = Some(Status::NoSignal);
            }
        }
        match self.session {
            Session::Running {
                id,
                bad_since: Some(since),
                ..
            } if now.duration_since(since) >= self.cfg.reinit_after => {
                out.push(Command::StopSession(id));
                let keep = self.status.clone().unwrap_or(Status::Starting);
                self.start(out, keep, now);
            }
            Session::Waiting { until } if now >= until => {
                if self.in_use {
                    let keep = self.status.clone().unwrap_or(Status::Starting);
                    self.start(out, keep, now);
                } else {
                    self.session = Session::Off;
                }
            }
            _ => {}
        }
    }

    fn start(&mut self, out: &mut Vec<Command>, status: Status, now: Instant) {
        let id = self.next_id;
        self.next_id += 1;
        self.session = Session::Running {
            id,
            bad_since: None,
            started: now,
            last_frame: None,
            seen_live: false,
        };
        self.status = Some(status);
        out.push(Command::StartSession(id));
    }
}

/// Which capture sessions hold the card. Only one may: a session the supervisor starts while an
/// older one is still shutting down waits until the old one has released the USB interface.
#[derive(Debug, Default)]
pub struct SessionSlots {
    active: Vec<u64>,
    pending: Option<u64>,
}

impl SessionSlots {
    /// Returns true if `id` may launch now; otherwise it is queued behind the active session.
    pub fn request_start(&mut self, id: u64) -> bool {
        if self.active.is_empty() {
            self.active.push(id);
            true
        } else {
            self.pending = Some(id);
            false
        }
    }

    /// Returns true if `id` is running and must be told to stop; a queued `id` is just dropped.
    pub fn request_stop(&mut self, id: u64) -> bool {
        if self.pending == Some(id) {
            self.pending = None;
            false
        } else {
            self.active.contains(&id)
        }
    }

    /// Records that `id` finished; returns the queued session to launch now, if any.
    pub fn ended(&mut self, id: u64) -> Option<u64> {
        self.active.retain(|&a| a != id);
        if self.active.is_empty() {
            let next = self.pending.take()?;
            self.active.push(next);
            Some(next)
        } else {
            None
        }
    }

    pub fn is_active(&self, id: u64) -> bool {
        self.active.contains(&id)
    }
}
