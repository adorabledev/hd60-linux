//! What to do after a capture session fails.

use crate::device::DeviceError;

/// The next step after a failed session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Wait a second, then open the card and try again.
    RetryNow,
    /// Reset the USB port (the card re-enumerates), then try again.
    ResetThenRetry,
    /// Software can't fix this: ask the user to unplug and replug the card, and wait for it.
    WaitForReplug,
    /// Retrying can't help (e.g. bad firmware file): report the error and exit.
    GiveUp,
}

/// Decides the recovery step for `err`, where `attempt` counts consecutive failures (1 = first).
///
/// Known failure shapes on real hardware:
/// - `Usb { step: Some(n), .. }`: the card dropped off the bus mid-init (seen around step 246);
///   a cold replug cured it once, a plain retry cured it other times.
/// - `Usb { step: None, .. }`: failed outside init: during boot, or mid-stream (unplug).
/// - `FullSpeed`: the card re-enumerated at 12 Mbit/s; only a physical replug fixes that.
/// - `NotFound`: not plugged in (yet); waiting is always right.
/// - `Firmware(_)`: the image file is missing or corrupt; retrying can't help.
/// - `Access` / `Busy`: no permission, or another program holds the card; replugging can't help.
/// - `BootTimeout`, `I2cStuck`, `PollTimeout`: the card is up but misbehaving.
pub fn next_action(err: &DeviceError, attempt: u32) -> Action {
    match err {
        DeviceError::Firmware(_) | DeviceError::Access | DeviceError::Busy => Action::GiveUp,
        DeviceError::NotFound => Action::RetryNow,
        DeviceError::FullSpeed => Action::WaitForReplug,
        _ if attempt >= REPLUG_AFTER => Action::WaitForReplug,
        // Outside init: usually an unplug or a knocked cable; reopening is the fix.
        DeviceError::Usb { step: None, .. } => Action::RetryNow,
        // Reachable but misbehaving: a plain retry rarely helps, so reset from the second try.
        DeviceError::BootTimeout
        | DeviceError::I2cStuck { .. }
        | DeviceError::PollTimeout { .. }
            if attempt >= 2 =>
        {
            Action::ResetThenRetry
        }
        // Dropped mid-init (the step-246 quirk): plain retries have cured it before.
        _ if attempt > PLAIN_RETRIES => Action::ResetThenRetry,
        _ => Action::RetryNow,
    }
}

/// The consecutive-failure count after `err`: waiting for the card is not a failure, and a
/// failure after the session streamed starts a fresh count.
pub fn next_attempt(prev: u32, err: &DeviceError, streamed: bool) -> u32 {
    match err {
        DeviceError::NotFound => 0,
        _ if streamed => 1,
        _ => prev + 1,
    }
}

/// Plain retries of an init failure before escalating to a USB reset.
const PLAIN_RETRIES: u32 = 2;
/// Consecutive failures after which only a physical replug is worth asking for.
const REPLUG_AFTER: u32 = 6;
