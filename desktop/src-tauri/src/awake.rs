//! macos slows down the threads and timers of apps whose window is hidden
//! the app says so while something the person asked for is being computed
//! and stops saying so as soon as it is done

use lco_engine::Engine;
use lco_engine::api::{JobId, JobState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static HELD: AtomicU64 = AtomicU64::new(0);

/// holds the activity until dropped
/// the system ends it together with the object so it cannot be left behind
/// that covers errors and cancellations and panics
pub struct Awake {
    #[cfg(target_os = "macos")]
    _activity: objc2_activity::Activity,
}
impl Awake {
    pub fn new() -> Self {
        HELD.fetch_add(1, Ordering::Relaxed);
        Self {
            #[cfg(target_os = "macos")]
            _activity: objc2_activity::begin(),
        }
    }
    pub fn held() -> u64 {
        HELD.load(Ordering::Relaxed)
    }
}
impl Default for Awake {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        HELD.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(target_os = "macos")]
mod objc2_activity {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

    pub type Activity = objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>;
    pub fn begin() -> Activity {
        let why = NSString::from_str("Computing an evacuation exercise");
        NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, &why)
    }
}

/// stays awake until the job has ended whichever way that goes
pub fn while_job(engine: &Engine, job: JobId) {
    let engine = engine.clone();
    std::thread::spawn(move || {
        let _awake = Awake::new();
        while engine.job_info(&job).is_ok_and(|j| j.state == JobState::Running) {
            std::thread::sleep(Duration::from_millis(250));
        }
    });
}
