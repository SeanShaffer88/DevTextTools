//! Opt-in, Windows-only phase measurements for an isolated synthetic GUI run.
//! Not compiled into the default executable. Never use a diagnostic build as
//! a release artifact or enable measurement against personal settings/data.

use std::ffi::c_void;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

// Windows SDK PROCESS_MEMORY_COUNTERS_EX. All SIZE_T fields are pointer-sized;
// dwPageFaultCount is DWORD on both x64 and x86. Only two counters are emitted.
#[repr(C)]
#[derive(Default)]
struct Counters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Counters, cb: u32) -> i32;
}

#[derive(Copy, Clone)]
pub(crate) enum Phase {
    GuiMainEntered,
    BeforeEframe,
    AppCreatorEntered,
    StyleConfigured,
    FontsConfigured,
    AppConstructed,
    FirstUpdateEntered,
    FirstUpdateReturned,
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Self::GuiMainEntered => "gui-main-entered",
            Self::BeforeEframe => "before-eframe",
            Self::AppCreatorEntered => "app-creator-entered",
            Self::StyleConfigured => "style-configured",
            Self::FontsConfigured => "fonts-configured",
            Self::AppConstructed => "app-constructed",
            Self::FirstUpdateEntered => "first-update-entered",
            Self::FirstUpdateReturned => "first-update-returned",
        }
    }
}

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("DEVTEXTTOOLS_MEMORY_DIAGNOSTICS").as_deref()
            == Some(std::ffi::OsStr::new("1"))
    })
}

fn record() -> Option<(usize, usize)> {
    let cb = std::mem::size_of::<Counters>() as u32;
    let mut counters = Counters {
        cb,
        ..Counters::default()
    };
    // SAFETY: GetCurrentProcess returns a valid pseudo-handle for this
    // process. The SDK-sized writable counter buffer has the matching
    // PROCESS_MEMORY_COUNTERS_EX layout. The pseudo-handle is not closed.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, cb) };
    (ok != 0).then_some((counters.private_usage, counters.working_set_size))
}

pub(crate) fn mark(phase: Phase) {
    if !enabled() {
        return;
    }
    static START: OnceLock<Instant> = OnceLock::new();
    let elapsed_ms = START.get_or_init(Instant::now).elapsed().as_millis();
    let pid = std::process::id();
    let mut out = io::stderr().lock();
    // Closed phase label and numeric counters only. No paths, command
    // arguments, UI contents, identities, environment values or telemetry.
    // Failed sampling is explicit, and an unavailable output handle must not
    // panic or change app behavior.
    match record() {
        Some((private_bytes, working_set_bytes)) => {
            let _ = writeln!(
                out,
                "{{\"schema\":1,\"phase\":\"{}\",\"pid\":{},\"elapsed_ms\":{},\"private_bytes\":{},\"working_set_bytes\":{}}}",
                phase.label(),
                pid,
                elapsed_ms,
                private_bytes,
                working_set_bytes
            );
        }
        None => {
            let _ = writeln!(
                out,
                "{{\"schema\":1,\"phase\":\"{}\",\"pid\":{},\"elapsed_ms\":{},\"sample_unavailable\":true}}",
                phase.label(),
                pid,
                elapsed_ms
            );
        }
    }
    let _ = out.flush();
}

pub(crate) struct FirstUpdate;

impl Drop for FirstUpdate {
    fn drop(&mut self) {
        // This means App::update returned, not that the OS presented a frame.
        // The external observer must separately verify rendered readiness.
        mark(Phase::FirstUpdateReturned);
    }
}

pub(crate) fn first_update() -> Option<FirstUpdate> {
    static SEEN: AtomicBool = AtomicBool::new(false);
    if !enabled() || SEEN.swap(true, Ordering::Relaxed) {
        return None;
    }
    mark(Phase::FirstUpdateEntered);
    Some(FirstUpdate)
}

#[cfg(test)]
mod tests {
    use super::{Counters, Phase};

    #[test]
    fn counter_layout_and_phase_vocabulary_are_closed() {
        // PROCESS_MEMORY_COUNTERS_EX is 2 DWORDs followed by 9 SIZE_T fields.
        assert_eq!(
            std::mem::size_of::<Counters>(),
            8 + 9 * std::mem::size_of::<usize>()
        );
        let phases = [
            Phase::GuiMainEntered,
            Phase::BeforeEframe,
            Phase::AppCreatorEntered,
            Phase::StyleConfigured,
            Phase::FontsConfigured,
            Phase::AppConstructed,
            Phase::FirstUpdateEntered,
            Phase::FirstUpdateReturned,
        ];
        let labels = phases.map(Phase::label);
        assert_eq!(
            labels,
            [
                "gui-main-entered",
                "before-eframe",
                "app-creator-entered",
                "style-configured",
                "fonts-configured",
                "app-constructed",
                "first-update-entered",
                "first-update-returned",
            ]
        );
    }
}
