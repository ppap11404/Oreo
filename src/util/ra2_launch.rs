//! Historical RA2 fixtures can still exercise the old rules and save reader.
//!
//! Every player launch uses Yuri's Revenge. Only test support may request
//! the old edition, and its override belongs to the current test thread.

#[cfg(not(any(test, feature = "test-support")))]
pub const fn enabled() -> bool {
    false
}

#[cfg(any(test, feature = "test-support"))]
pub fn enabled() -> bool {
    TEST_RA2_OVERRIDE.with(std::cell::Cell::get).unwrap_or(false)
}

/// Test-only: make [`enabled`] report `value` on the current thread until
/// [`clear_override`]. Restores nothing on drop — callers clear explicitly.
#[cfg(any(test, feature = "test-support"))]
pub fn set_override(value: bool) {
    TEST_RA2_OVERRIDE.set(Some(value));
}

#[cfg(any(test, feature = "test-support"))]
pub fn clear_override() {
    TEST_RA2_OVERRIDE.set(None);
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_RA2_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}
