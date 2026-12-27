//! Session-only sleep timer. Wall-clock deadlines include time spent suspended.

pub(super) struct SleepTimer {
    deadline: Option<u64>,
    pub(super) until_end: Option<u64>,
    pub(super) hold: bool,
    pub(super) fade: bool,
    pub(super) continuous: bool,
    pub(super) minutes: u64,
    pub(super) shown_seconds: Option<u64>,
}

impl Default for SleepTimer {
    fn default() -> Self {
        Self {
            deadline: None,
            until_end: None,
            hold: false,
            fade: true,
            continuous: true,
            minutes: 30,
            shown_seconds: None,
        }
    }
}

impl SleepTimer {
    pub(super) fn active(&self) -> bool {
        self.deadline.is_some() || self.until_end.is_some()
    }

    pub(super) fn start(&mut self, now: u64, minutes: u64) {
        self.cancel();
        self.minutes = minutes;
        self.deadline = Some(now + minutes * 60_000);
    }

    pub(super) fn extend(&mut self, minutes: u64) {
        if let Some(deadline) = &mut self.deadline {
            *deadline += minutes * 60_000;
        }
    }

    pub(super) fn remaining(&self, now: u64) -> Option<u64> {
        self.deadline
            .map(|end| end.saturating_sub(now).div_ceil(1000))
    }

    pub(super) fn gain(&self, now: u64) -> f64 {
        match self.deadline {
            Some(end) if self.fade => end.saturating_sub(now).min(60_000) as f64 / 60_000.,
            _ => 1.,
        }
    }

    pub(super) fn expired(&self, now: u64, at_end: bool) -> bool {
        self.deadline.is_some_and(|end| now >= end) || (self.until_end.is_some() && at_end)
    }

    pub(super) fn cancel(&mut self) {
        self.deadline = None;
        self.until_end = None;
        self.shown_seconds = None;
    }

    pub(super) fn stop(&mut self) {
        self.cancel();
        self.hold = true;
    }
}
