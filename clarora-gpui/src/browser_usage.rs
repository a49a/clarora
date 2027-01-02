//! Local-only Chrome foreground usage tracking (P0).
//!
//! Tracks how long Chrome variants are the frontmost application while the
//! user is recently active, aggregated into whole seconds per local study day
//! (04:00 cutoff). Only daily totals are stored locally; no URLs, page titles,
//! page content, or window titles are observed or persisted.

use crate::data::Library;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
use objc2::rc::Retained;
#[cfg(target_os = "macos")]
use objc2::runtime::ProtocolObject;
#[cfg(target_os = "macos")]
use objc2_foundation::{NSActivityOptions, NSObjectProtocol, NSProcessInfo, NSString};

pub const ENABLED_KEY: &str = "browser_usage_enabled_v1";
pub const DAILY_KEY: &str = "browser_usage_daily_v1";

const STORE_VERSION: u8 = 1;
const MAX_DAY_SECONDS: u64 = 25 * 3600;
const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const PERSIST_INTERVAL: Duration = Duration::from_secs(15);
pub const MAX_SAMPLE_GAP: Duration = Duration::from_secs(5);
const IDLE_THRESHOLD_SECONDS: f64 = 60.0;

/// Keeps macOS App Nap from throttling the background sampling timer while
/// Chrome usage tracking is enabled. Allows normal idle system sleep.
#[derive(Default)]
pub struct AppNapGuard {
    #[cfg(target_os = "macos")]
    activity: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl AppNapGuard {
    pub fn new(active: bool) -> Self {
        let mut guard = Self::default();
        guard.set_active(active);
        guard
    }

    pub fn set_active(&mut self, active: bool) {
        #[cfg(target_os = "macos")]
        {
            if active && self.activity.is_none() {
                let process = NSProcessInfo::processInfo();
                let reason = NSString::from_str("Clarora Chrome foreground usage tracking");
                self.activity = Some(process.beginActivityWithOptions_reason(
                    NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                    &reason,
                ));
            } else if !active {
                self.end();
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = active;
    }

    fn end(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(activity) = self.activity.take() {
            unsafe {
                NSProcessInfo::processInfo().endActivity(&activity);
            }
        }
    }
}

impl Drop for AppNapGuard {
    fn drop(&mut self) {
        self.end();
    }
}

#[derive(Serialize)]
struct StoreRef<'a> {
    version: u8,
    days: &'a BTreeMap<String, u64>,
}

#[derive(Deserialize)]
struct Store {
    version: u8,
    days: BTreeMap<String, u64>,
}

/// In-memory browser usage totals plus throttled local persistence.
pub struct Tracker {
    enabled: bool,
    /// Whole seconds credited per study day (`YYYY-MM-DD`).
    days: BTreeMap<String, u64>,
    /// Sub-second remainder for the in-progress sample day.
    pending_ms: u64,
    pending_day: String,
    dirty: bool,
    last_poll: Option<Instant>,
    last_persist: Instant,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            enabled: true,
            days: BTreeMap::new(),
            pending_ms: 0,
            pending_day: String::new(),
            dirty: false,
            last_poll: None,
            last_persist: Instant::now(),
        }
    }
}

impl Tracker {
    /// Safe disabled fallback used when stored data cannot be read. It never
    /// persists so an unreadable or future-version store is left untouched.
    pub fn disabled_default() -> Self {
        Self {
            enabled: false,
            days: BTreeMap::new(),
            pending_ms: 0,
            pending_day: String::new(),
            dirty: false,
            last_poll: None,
            last_persist: Instant::now(),
        }
    }

    /// Load stored settings, degrading to a disabled tracker instead of
    /// silently re-enabling tracking when persistence is unreadable.
    pub fn load_or_disabled(lib: &Library) -> (Self, Option<anyhow::Error>) {
        match Self::load(lib) {
            Ok(tracker) => (tracker, None),
            Err(error) => (Self::disabled_default(), Some(error)),
        }
    }

    /// Load the local-only switch and daily totals. Missing settings mean the
    /// feature is enabled by default with no recorded time.
    pub fn load(lib: &Library) -> Result<Self> {
        let enabled = !matches!(lib.setting(ENABLED_KEY)?.trim(), "false" | "0" | "off");
        let raw = lib.setting(DAILY_KEY)?;
        let mut days = BTreeMap::new();
        if !raw.trim().is_empty() {
            let stored: Store =
                serde_json::from_str(&raw).context("Chrome 使用时长记录格式无效")?;
            ensure!(
                stored.version == STORE_VERSION,
                "Chrome 使用时长记录版本不支持"
            );
            for (day, seconds) in stored.days {
                if seconds == 0 || chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").is_err() {
                    continue;
                }
                days.insert(day, seconds.min(MAX_DAY_SECONDS));
            }
        }
        Ok(Self {
            enabled,
            days,
            pending_ms: 0,
            pending_day: String::new(),
            dirty: false,
            last_poll: None,
            last_persist: Instant::now(),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn daily(&self) -> &BTreeMap<String, u64> {
        &self.days
    }

    pub fn seconds_for_day(&self, day: &str) -> u64 {
        self.days.get(day).copied().unwrap_or(0)
    }

    /// Persist the switch and any accumulated daily totals in one transaction.
    /// Memory is updated only after SQLite accepts the new state.
    pub fn set_enabled(&mut self, lib: &Library, enabled: bool) -> Result<()> {
        if self.enabled == enabled {
            return Ok(());
        }
        let days = self.days_json()?;
        lib.set_settings(&[
            (ENABLED_KEY, if enabled { "true" } else { "false" }),
            (DAILY_KEY, days.as_str()),
        ])?;
        self.enabled = enabled;
        self.dirty = false;
        self.pending_ms = 0;
        self.pending_day.clear();
        // Never credit time that passed while tracking was off.
        self.last_poll = None;
        Ok(())
    }

    /// Delete local daily totals only; the enable switch and all other
    /// application data remain untouched.
    pub fn clear(&mut self, lib: &Library) -> Result<()> {
        let db = lib.db()?;
        db.execute("DELETE FROM app_settings WHERE key=?", [DAILY_KEY])?;
        self.days.clear();
        self.dirty = false;
        self.pending_ms = 0;
        self.pending_day.clear();
        self.last_poll = None;
        Ok(())
    }

    pub fn flush(&mut self, lib: &Library) -> Result<()> {
        if self.dirty {
            self.persist(lib)?;
        }
        Ok(())
    }

    /// Sample at most once per second. The first call initializes the baseline
    /// and never credits retroactive time. Only intervals at or below
    /// [`MAX_SAMPLE_GAP`] are credited so system sleep/stalls are ignored.
    /// Returns whether displayed whole-second totals changed.
    pub fn poll<D, F>(&mut self, lib: &Library, now: Instant, day: D, sample: F) -> Result<bool>
    where
        D: FnOnce() -> String,
        F: FnOnce() -> bool,
    {
        if !self.enabled {
            self.last_poll = None;
            return Ok(false);
        }
        let Some(previous) = self.last_poll else {
            self.last_poll = Some(now);
            return Ok(false);
        };
        let elapsed = now.saturating_duration_since(previous);
        if elapsed < SAMPLE_INTERVAL {
            return Ok(false);
        }
        self.last_poll = Some(now);
        let mut changed = false;
        if elapsed <= MAX_SAMPLE_GAP && sample() {
            let day = day();
            let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
            changed = self.credit(&day, elapsed_ms);
        }
        if self.dirty && now.saturating_duration_since(self.last_persist) >= PERSIST_INTERVAL {
            self.last_persist = now;
            self.persist(lib)?;
        }
        Ok(changed)
    }

    fn credit(&mut self, day: &str, elapsed_ms: u64) -> bool {
        if elapsed_ms == 0 {
            return false;
        }
        if self.pending_day != day {
            self.pending_day.clear();
            self.pending_day.push_str(day);
            self.pending_ms = 0;
        }
        self.pending_ms = self.pending_ms.saturating_add(elapsed_ms);
        let whole = self.pending_ms / 1000;
        if whole == 0 {
            return false;
        }
        self.pending_ms %= 1000;
        let current = self.days.get(day).copied().unwrap_or(0);
        let next = current.saturating_add(whole).min(MAX_DAY_SECONDS);
        if next == current {
            return false;
        }
        self.days.insert(day.to_owned(), next);
        self.dirty = true;
        true
    }

    fn days_json(&self) -> Result<String> {
        let stored = StoreRef {
            version: STORE_VERSION,
            days: &self.days,
        };
        serde_json::to_string(&stored).context("Chrome 使用时长序列化失败")
    }

    fn persist(&mut self, lib: &Library) -> Result<()> {
        let days = self.days_json()?;
        lib.set_setting(DAILY_KEY, &days)?;
        self.dirty = false;
        Ok(())
    }
}

/// Whether Chrome is the frontmost application and the user was active within
/// the last 60 seconds. Unsupported platforms return `false`.
pub fn chrome_is_active() -> bool {
    platform_chrome_is_active()
}

#[cfg(target_os = "macos")]
use objc2_core_graphics::CGEventType;

/// CoreGraphics `kCGAnyInputEventType` (`(CGEventType)(~0)`).
#[cfg(target_os = "macos")]
const ANY_INPUT_EVENT_TYPE: CGEventType = CGEventType(u32::MAX);

#[cfg(target_os = "macos")]
fn platform_chrome_is_active() -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};

    let idle = CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::CombinedSessionState,
        ANY_INPUT_EVENT_TYPE,
    );
    if !idle_within_threshold(idle) {
        return false;
    }
    let workspace = NSWorkspace::sharedWorkspace();
    let Some(application) = workspace.frontmostApplication() else {
        return false;
    };
    let Some(bundle) = application.bundleIdentifier() else {
        return false;
    };
    is_chrome_bundle_id(&bundle.to_string())
}

#[cfg(windows)]
fn platform_chrome_is_active() -> bool {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::SystemInformation::GetTickCount64;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    unsafe {
        let mut input = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut input) == 0 {
            return false;
        }
        let idle_ms = (GetTickCount64() as u32).wrapping_sub(input.dwTime);
        if !idle_within_threshold(f64::from(idle_ms) / 1000.0) {
            return false;
        }
        let window = GetForegroundWindow();
        if window.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 || len == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        is_chrome_executable(&path)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn platform_chrome_is_active() -> bool {
    false
}

#[cfg(any(target_os = "macos", test))]
fn is_chrome_bundle_id(bundle: &str) -> bool {
    matches!(
        bundle,
        "com.google.Chrome"
            | "com.google.Chrome.beta"
            | "com.google.Chrome.dev"
            | "com.google.Chrome.canary"
    )
}

#[cfg(any(windows, test))]
fn is_chrome_executable(path: &str) -> bool {
    path.rsplit(['\\', '/'])
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("chrome.exe"))
}

#[cfg(any(target_os = "macos", windows, test))]
fn idle_within_threshold(seconds: f64) -> bool {
    seconds.is_finite() && (0.0..IDLE_THRESHOLD_SECONDS).contains(&seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Library;
    use std::cell::Cell;
    use std::time::Duration;

    const DAY_1: &str = "2027-01-01";
    const DAY_2: &str = "2027-01-02";

    fn temp_lib() -> Result<(tempfile::TempDir, Library)> {
        let dir = tempfile::tempdir()?;
        let lib = Library::open(dir.path().to_path_buf())?;
        Ok((dir, lib))
    }

    #[test]
    fn loads_defaults_and_validates_stored_data() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let tracker = Tracker::load(&lib)?;
        assert!(tracker.enabled());
        assert!(tracker.daily().is_empty());

        lib.set_setting(ENABLED_KEY, "0")?;
        assert!(!Tracker::load(&lib)?.enabled());
        lib.set_setting(ENABLED_KEY, "false")?;
        assert!(!Tracker::load(&lib)?.enabled());
        lib.set_setting(ENABLED_KEY, "true")?;
        assert!(Tracker::load(&lib)?.enabled());

        lib.set_setting(DAILY_KEY, "{bad json")?;
        assert!(Tracker::load(&lib).is_err());
        lib.set_setting(DAILY_KEY, r#"{"version":2,"days":{}}"#)?;
        assert!(Tracker::load(&lib).is_err());

        lib.set_setting(
            DAILY_KEY,
            r#"{"version":1,"days":{"not-a-date":12,"2027-01-01":0,"2027-01-02":9999999,"2027-01-03":42}}"#,
        )?;
        let tracker = Tracker::load(&lib)?;
        assert_eq!(tracker.daily().len(), 2);
        assert_eq!(tracker.seconds_for_day(DAY_1), 0);
        assert_eq!(tracker.seconds_for_day(DAY_2), MAX_DAY_SECONDS);
        assert_eq!(tracker.seconds_for_day("2027-01-03"), 42);
        Ok(())
    }

    #[test]
    fn load_failure_with_paused_switch_stays_disabled_and_preserves_store() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        lib.set_setting(ENABLED_KEY, "false")?;
        let corrupt = "{bad json";
        lib.set_setting(DAILY_KEY, corrupt)?;

        let (mut tracker, error) = Tracker::load_or_disabled(&lib);
        assert!(error.is_some());
        assert!(!tracker.enabled());
        assert!(tracker.daily().is_empty());
        assert!(!tracker.dirty);

        let base = Instant::now();
        tracker.poll(
            &lib,
            base,
            || panic!("disabled fallback poll must not request a day"),
            || true,
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(20),
            || panic!("disabled fallback poll must not request a day"),
            || true,
        )?;
        tracker.flush(&lib)?;
        assert_eq!(lib.setting(DAILY_KEY)?, corrupt);
        assert_eq!(lib.setting(ENABLED_KEY)?, "false");
        Ok(())
    }

    #[test]
    fn load_failure_with_future_version_degrades_disabled_without_overwrite() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        lib.set_setting(ENABLED_KEY, "true")?;
        let future = r#"{"version":2,"days":{"2027-01-01":42}}"#;
        lib.set_setting(DAILY_KEY, future)?;

        let (mut tracker, error) = Tracker::load_or_disabled(&lib);
        assert!(error.is_some());
        assert!(!tracker.enabled());
        assert!(tracker.daily().is_empty());
        assert!(!tracker.dirty);

        let base = Instant::now();
        tracker.poll(
            &lib,
            base,
            || panic!("disabled fallback poll must not request a day"),
            || true,
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(20),
            || panic!("disabled fallback poll must not request a day"),
            || true,
        )?;
        tracker.flush(&lib)?;
        assert_eq!(lib.setting(DAILY_KEY)?, future);
        assert_eq!(lib.setting(ENABLED_KEY)?, "true");
        Ok(())
    }

    #[test]
    fn first_poll_sets_baseline_and_counts_only_active_intervals() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        let day_calls = Cell::new(0);
        let sample_calls = Cell::new(0);

        let changed = tracker.poll(
            &lib,
            base,
            || {
                day_calls.set(day_calls.get() + 1);
                DAY_1.to_owned()
            },
            || {
                sample_calls.set(sample_calls.get() + 1);
                true
            },
        )?;
        assert!(!changed);
        assert_eq!(day_calls.get(), 0);
        assert_eq!(sample_calls.get(), 0);

        let changed = tracker.poll(
            &lib,
            base + Duration::from_secs(1),
            || {
                day_calls.set(day_calls.get() + 1);
                DAY_1.to_owned()
            },
            || {
                sample_calls.set(sample_calls.get() + 1);
                true
            },
        )?;
        assert!(changed);
        assert_eq!(day_calls.get(), 1);
        assert_eq!(sample_calls.get(), 1);
        assert_eq!(tracker.seconds_for_day(DAY_1), 1);

        let changed = tracker.poll(
            &lib,
            base + Duration::from_secs(2),
            || {
                day_calls.set(day_calls.get() + 1);
                DAY_1.to_owned()
            },
            || {
                sample_calls.set(sample_calls.get() + 1);
                false
            },
        )?;
        assert!(!changed);
        assert_eq!(day_calls.get(), 1);
        assert_eq!(sample_calls.get(), 2);
        assert_eq!(tracker.seconds_for_day(DAY_1), 1);

        let changed = tracker.poll(
            &lib,
            base + Duration::from_secs(3),
            || DAY_1.to_owned(),
            || true,
        )?;
        assert!(changed);
        assert_eq!(tracker.seconds_for_day(DAY_1), 2);

        let changed = tracker.poll(
            &lib,
            base + Duration::from_millis(3500),
            || panic!("not due poll must not request a day"),
            || panic!("not due poll must not query platform"),
        )?;
        assert!(!changed);
        assert_eq!(tracker.seconds_for_day(DAY_1), 2);
        Ok(())
    }

    #[test]
    fn accumulates_subsecond_polls_and_ignores_long_gaps() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        tracker.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;

        tracker.poll(
            &lib,
            base + Duration::from_millis(1400),
            || DAY_1.to_owned(),
            || true,
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_millis(2800),
            || DAY_1.to_owned(),
            || true,
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_millis(4200),
            || DAY_1.to_owned(),
            || true,
        )?;
        assert_eq!(tracker.seconds_for_day(DAY_1), 4);

        let changed = tracker.poll(
            &lib,
            base + Duration::from_secs(20),
            || panic!("gap sample should be skipped"),
            || true,
        )?;
        assert!(!changed);
        assert_eq!(tracker.seconds_for_day(DAY_1), 4);

        let changed = tracker.poll(
            &lib,
            base + Duration::from_secs(21),
            || DAY_1.to_owned(),
            || true,
        )?;
        assert!(changed);
        assert_eq!(tracker.seconds_for_day(DAY_1), 5);
        Ok(())
    }

    #[test]
    fn credits_exact_max_gap_but_not_beyond_it() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut at_limit = Tracker {
            last_persist: base,
            ..Default::default()
        };
        at_limit.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;
        assert!(at_limit.poll(&lib, base + MAX_SAMPLE_GAP, || DAY_1.to_owned(), || true)?);
        assert_eq!(at_limit.seconds_for_day(DAY_1), MAX_SAMPLE_GAP.as_secs());

        let mut beyond = Tracker {
            last_persist: base,
            ..Default::default()
        };
        beyond.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;
        assert!(!beyond.poll(
            &lib,
            base + MAX_SAMPLE_GAP + Duration::from_millis(1),
            || panic!("over-gap sample should not be credited"),
            || true
        )?);
        assert_eq!(beyond.seconds_for_day(DAY_1), 0);
        Ok(())
    }

    #[test]
    fn credits_days_across_study_day_rollover() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        let day = Cell::new(DAY_1);

        tracker.poll(&lib, base, || day.get().to_owned(), || panic!())?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(1),
            || day.get().to_owned(),
            || true,
        )?;
        day.set(DAY_2);
        tracker.poll(
            &lib,
            base + Duration::from_secs(2),
            || day.get().to_owned(),
            || true,
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(3),
            || day.get().to_owned(),
            || true,
        )?;
        assert_eq!(tracker.seconds_for_day(DAY_1), 1);
        assert_eq!(tracker.seconds_for_day(DAY_2), 2);
        Ok(())
    }

    #[test]
    fn disabled_tracking_skips_queries_and_does_not_backfill() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let mut tracker = Tracker::default();
        tracker.set_enabled(&lib, false)?;
        let base = Instant::now();
        let day_calls = Cell::new(0);
        let sample_calls = Cell::new(0);
        tracker.poll(
            &lib,
            base + Duration::from_secs(1),
            || {
                day_calls.set(day_calls.get() + 1);
                DAY_1.to_owned()
            },
            || {
                sample_calls.set(sample_calls.get() + 1);
                true
            },
        )?;
        assert_eq!(day_calls.get(), 0);
        assert_eq!(sample_calls.get(), 0);
        assert!(tracker.daily().is_empty());

        tracker.set_enabled(&lib, true)?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(10),
            || panic!("baseline after enabling must not sample"),
            || panic!("baseline after enabling must not sample"),
        )?;
        assert!(tracker.daily().is_empty());
        assert!(tracker.poll(
            &lib,
            base + Duration::from_secs(11),
            || DAY_1.to_owned(),
            || true
        )?);
        assert_eq!(tracker.seconds_for_day(DAY_1), 1);
        Ok(())
    }

    #[test]
    fn persists_throttled_flushes_and_reloads() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        tracker.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;
        for second in 1..=14 {
            tracker.poll(
                &lib,
                base + Duration::from_secs(second),
                || DAY_1.to_owned(),
                || true,
            )?;
        }
        assert_eq!(tracker.seconds_for_day(DAY_1), 14);
        assert!(lib.setting(DAILY_KEY)?.is_empty());

        tracker.poll(
            &lib,
            base + Duration::from_secs(15),
            || DAY_1.to_owned(),
            || true,
        )?;
        let stored: serde_json::Value = serde_json::from_str(&lib.setting(DAILY_KEY)?)?;
        assert_eq!(stored["version"], 1);
        assert_eq!(stored["days"][DAY_1], 15);
        assert_eq!(stored.as_object().map(|m| m.len()), Some(2));

        tracker.poll(
            &lib,
            base + Duration::from_secs(16),
            || DAY_1.to_owned(),
            || true,
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(17),
            || DAY_1.to_owned(),
            || true,
        )?;
        tracker.flush(&lib)?;
        let reloaded = Tracker::load(&lib)?;
        assert!(reloaded.enabled());
        assert_eq!(reloaded.seconds_for_day(DAY_1), 17);
        assert_eq!(reloaded.seconds_for_day(DAY_2), 0);
        Ok(())
    }

    #[test]
    fn dirty_data_persists_even_when_later_sample_is_inactive() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        tracker.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(1),
            || DAY_1.to_owned(),
            || true,
        )?;
        assert_eq!(tracker.seconds_for_day(DAY_1), 1);
        assert!(lib.setting(DAILY_KEY)?.is_empty());

        tracker.poll(
            &lib,
            base + Duration::from_secs(16),
            || panic!("inactive poll should not need day"),
            || false,
        )?;
        let stored: serde_json::Value = serde_json::from_str(&lib.setting(DAILY_KEY)?)?;
        assert_eq!(stored["days"][DAY_1], 1);
        Ok(())
    }

    #[test]
    fn set_enabled_is_atomic_and_keeps_memory_on_failure() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        tracker.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(1),
            || DAY_1.to_owned(),
            || true,
        )?;
        tracker.flush(&lib)?;

        tracker.set_enabled(&lib, false)?;
        assert!(!tracker.enabled());
        assert_eq!(tracker.seconds_for_day(DAY_1), 1);
        let reloaded = Tracker::load(&lib)?;
        assert!(!reloaded.enabled());
        assert_eq!(reloaded.seconds_for_day(DAY_1), 1);

        tracker.set_enabled(&lib, true)?;
        lib.db()?.execute_batch(
            "CREATE TRIGGER reject_browser_toggle BEFORE UPDATE ON app_settings
             WHEN NEW.key='browser_usage_enabled_v1'
             BEGIN SELECT RAISE(ABORT,'fixture toggle failure'); END;",
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(2),
            || DAY_1.to_owned(),
            || panic!("baseline after toggling must not sample"),
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(3),
            || DAY_1.to_owned(),
            || true,
        )?;
        assert_eq!(tracker.seconds_for_day(DAY_1), 2);
        assert!(tracker.set_enabled(&lib, false).is_err());
        assert!(tracker.enabled());
        assert_eq!(tracker.seconds_for_day(DAY_1), 2);
        let reloaded = Tracker::load(&lib)?;
        assert!(reloaded.enabled());
        assert_eq!(reloaded.seconds_for_day(DAY_1), 1);
        Ok(())
    }

    #[test]
    fn clear_deletes_only_browser_daily_data() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        lib.set_setting("translation_target_lang", "en")?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        tracker.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;
        for second in 1..=3 {
            tracker.poll(
                &lib,
                base + Duration::from_secs(second),
                || DAY_1.to_owned(),
                || true,
            )?;
        }
        tracker.flush(&lib)?;
        tracker.set_enabled(&lib, false)?;

        lib.db()?.execute_batch(
            "CREATE TRIGGER reject_browser_clear BEFORE DELETE ON app_settings
             WHEN OLD.key='browser_usage_daily_v1'
             BEGIN SELECT RAISE(ABORT,'fixture clear failure'); END;",
        )?;
        assert!(tracker.clear(&lib).is_err());
        assert_eq!(tracker.seconds_for_day(DAY_1), 3);
        assert!(!Tracker::load(&lib)?.daily().is_empty());

        lib.db()?
            .execute_batch("DROP TRIGGER reject_browser_clear;")?;
        tracker.clear(&lib)?;
        assert!(tracker.daily().is_empty());
        assert!(!tracker.enabled());
        assert!(lib.setting(DAILY_KEY)?.is_empty());
        assert_eq!(lib.setting("translation_target_lang")?, "en");
        let reloaded = Tracker::load(&lib)?;
        assert!(!reloaded.enabled());
        assert!(reloaded.daily().is_empty());
        Ok(())
    }

    #[test]
    fn flush_failure_keeps_dirty_data_for_retry() -> Result<()> {
        let (_dir, lib) = temp_lib()?;
        let base = Instant::now();
        let mut tracker = Tracker {
            last_persist: base,
            ..Default::default()
        };
        tracker.poll(&lib, base, || DAY_1.to_owned(), || panic!())?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(1),
            || DAY_1.to_owned(),
            || true,
        )?;
        tracker.flush(&lib)?;

        lib.db()?.execute_batch(
            "CREATE TRIGGER reject_browser_daily BEFORE UPDATE ON app_settings
             WHEN NEW.key='browser_usage_daily_v1'
             BEGIN SELECT RAISE(ABORT,'fixture daily failure'); END;",
        )?;
        tracker.poll(
            &lib,
            base + Duration::from_secs(2),
            || DAY_1.to_owned(),
            || true,
        )?;
        assert!(tracker.flush(&lib).is_err());
        assert_eq!(tracker.seconds_for_day(DAY_1), 2);
        let stored: serde_json::Value = serde_json::from_str(&lib.setting(DAILY_KEY)?)?;
        assert_eq!(stored["days"][DAY_1], 1);

        lib.db()?
            .execute_batch("DROP TRIGGER reject_browser_daily;")?;
        tracker.flush(&lib)?;
        let reloaded = Tracker::load(&lib)?;
        assert_eq!(reloaded.seconds_for_day(DAY_1), 2);
        Ok(())
    }

    #[test]
    fn chrome_identifiers_and_idle_threshold_are_strict() {
        for bundle in [
            "com.google.Chrome",
            "com.google.Chrome.beta",
            "com.google.Chrome.dev",
            "com.google.Chrome.canary",
        ] {
            assert!(is_chrome_bundle_id(bundle), "{bundle}");
        }
        for bundle in [
            "com.apple.Safari",
            "com.microsoft.edgemac",
            "com.google.Chrome.helper",
            "com.google.ChromeRemoteDesktop",
            "",
        ] {
            assert!(!is_chrome_bundle_id(bundle), "{bundle}");
        }
        for path in [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "chrome.exe",
            r"D:\Apps\Chrome\CHROME.EXE",
        ] {
            assert!(is_chrome_executable(path), "{path}");
        }
        for path in [
            r"C:\Program Files\Google\Chrome\Application\chromedriver.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\chrome.exe.bak",
            "/Applications/Google Chrome.app/Contents/MacOS/Chrome",
            "",
        ] {
            assert!(!is_chrome_executable(path), "{path}");
        }
        assert!(idle_within_threshold(0.0));
        assert!(idle_within_threshold(59.999));
        assert!(!idle_within_threshold(60.0));
        assert!(!idle_within_threshold(60.001));
        assert!(!idle_within_threshold(-0.1));
        assert!(!idle_within_threshold(f64::NAN));
        assert!(!idle_within_threshold(f64::INFINITY));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_any_input_event_type_is_valid_for_idle_queries() {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};

        assert_eq!(ANY_INPUT_EVENT_TYPE.0, u32::MAX);
        let idle = CGEventSource::seconds_since_last_event_type(
            CGEventSourceStateID::CombinedSessionState,
            ANY_INPUT_EVENT_TYPE,
        );
        assert!(idle.is_finite());
        assert!(idle >= 0.0);
    }
}
