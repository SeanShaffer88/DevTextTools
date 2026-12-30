# Isolated diagnostic: idle memory gate (not a release build)

## Purpose and scope

The exact 0.9.1-release candidate e47ff8cef0a4dd129e4bb94168ecd35b55b0a0e1 reached a real Win11 client and passed scoped functional native lifecycle. It did not meet the <40 MB idle RAM gate. Published predecessor and candidate were both about 80 MB committed private bytes. This separate branch is a diagnosis only. It changes no default feature, runtime behavior or release workflow, and must **not** be published or made into an installer.

## First experiment (source-only design; not yet compiled or executed)

Use the exact normal build and a separate optimized diagnostic build with the same pinned source/toolchain/target and `--locked --features native-memory-diagnostics`. For the diagnostic build use a uniquely owned isolated Win11 QA profile and fresh ordinary fixture folder; no original user data. Start the exact diagnostic GUI executable through the same reviewed native launcher with stderr redirected into an owned local fixture file and with `DEVTEXTTOOLS_MEMORY_DIAGNOSTICS=1` set for that child only. Keep the GUI subsystem unchanged. No permanent environment changes. Do not allow networking, writable host output paths, unknown transport, or a fallback to real user files. The marker output has fixed phase labels, PID, elapsed milliseconds, committed private bytes and total working-set bytes; no user text, file paths, settings contents, credentials, device names, or remote destination. Without both the build feature and child environment opt-in there are no markers; an unavailable output handle or counter read is not an error in the app, but no diagnostic evidence. Require exactly one matching sequence, reject duplicates, missing/unknown phase labels, unrelated PID and unavailable rows. External observer binds the process to the exact verified image, start time and path in the fixture and captures that proof separately. Capture stdout/stderr only from this known synthetic process; do not export arbitrary raw logs.

- gui-main-entered: GUI branch after CLI dispatch.
- before-eframe: after fixed viewport/instance setup, immediately before eframe runtime.
- app-creator-entered: eframe has created context; not proof driver resident allocations are settled.
- style-configured.
- fonts-configured: definitions supplied, not proof all font parsing or glyph atlas allocation has occurred.
- app-constructed: data/settings loaded, synthetic only.
- first-update-entered / first-update-returned: one App::update invocation, not presentation of a stable frame.

Separately observe the actual rendered GUI, unchanged target resolution (1024x768 in the prior proof), verified quick-launch/keyboard, and use the existing native exact-process sampling route (read-only Get-Process plus Win32_PerfFormattedData_PerfProc_Process with IDProcess matched to the exact verified live process). Sample PrivateMemorySize64 (private committed), WorkingSet64 (resident incl shared) and WorkingSetPrivate (private resident) at 35s and 60s. External sampling must flag unavailable/ambiguous counters or ownership changes, not choose the smallest available metric as a new release definition. Keep private committed and total resident comparisons separate; ask owner to resolve any newly discovered metric ambiguity. No forced trim, minimize-to-reduce, killing processes, hardware/renderer switch or guest configuration change. For first experiment match both normal no-feature control and diagnostic feature build, verify stderr absence for normal control and feature built but not enabled, actual marker order in opt-in only, then compare first-render and settled counters for blank default editor and same synthetic uppercase known-answer session. Record source, binary hashes, OS build, renderer type and dimensions, process identity proof, exact sample timings, normal close and failure limits. If the marker harness cannot capture inherited stderr from a GUI subsystem executable, HOLD rather than switching subsystem or weakening runtime scope. No process exit or private counter sampling can prove the exact on-screen result; native input/output proof is still required.

Do not run full project tests just to change a document. Before a diagnostic native run: exact source diff review, cargo fmt --check, targeted locked warning-free check of both feature-off and opt-in configurations and Windows GUI executable, verify the standard release workflow still invokes no diagnostic feature. Run required default release tests only once per changed candidate. Diagnostic artifact is never release evidence by itself; ordinary post-change package requires the release-native gate.

## Hypotheses and next decisions (not an applied optimization)

The pinned eframe/egui 0.33.3 uses Glow and AccessKit; default multisampling, depth and stencil buffers already zero. Source configure_fonts eagerly reads three mono fonts plus Segoe UI, Segoe Symbol and Segoe Emoji as owned buffers. The six font sizes on the test host totaled 17,621,440 bytes, Emoji alone 12,934,920; guest sizes were not measured and raw sizes are not proof of actual contribution to private committed RAM. Framework, renderer/driver, text atlas and process lifetime overhead are not yet separated. Fresh blank portable remained above threshold; static operation registry and empty application state are unlikely to explain the large fixed footprint.

Only after phase evidence, trial a separate conservative font candidate: keep preferred first available mono face plus necessary fallbacks; investigate deferred loading of heavy additional fonts only when the rendered input/output/labels actually require their glyph coverage. Keep font fallback ordering deterministic; do not remove symbol/emoji coverage, disable AccessKit or IME, change renderer or weaken accessibility. Compare the same test fixture blank and after ASCII, mathematical/fancy-letter, combining mark, non-Latin, emoji, current approved dark UI labels/check marks/arrows, and symbol text. Verify no missing-glyph boxes, fallback/render differences outside approved behavior, no font hot-swap flicker or lost focus/selection, Ctrl+K/Ctrl+Enter/Tab/Shift+Tab, IME composition/commit, keyboard-only interaction and screen-reader access where supported. Measure first-use latency and post-fallback steady memory; initial idle savings must not hide an unbounded allocation or a broken feature. Test actual supported Windows font availability/fallback variants before claiming coverage. If driver/context baseline already consumes the 40 MB budget, a separate native UI architecture decision or explicit product-tier/budget decision is necessary; do not silently waive the gate.

No source changes to font handling in this branch. No compile/VM execution yet.

## Hosted staging and guest capture (diagnostic only)

The branch-scoped workflow `stage-memory-diagnostic-091.yml` checks out the exact reviewed instrumentation source (3cbe88b7d505d4d5cc272f661ec59a9fb5325216, parent e47ff8c). The workflow itself is a separate commit. Its push trigger is restricted to the diagnostic branch and its own file. It uses the same pinned Windows 2025 runner label, Rust 1.99.1, WinLibs GCC 16.2.0 archive and GNU static-CRT settings as hosted candidate run 52701199260. It verifies the archive and compiler identities, checks both feature configurations, runs the one diagnostic unit test, and builds only the feature-enabled optimized GUI. The PE must remain x64 Windows GUI with valid icon resources and system DLL imports only. The upload is a distinct diagnostic artifact with one deliberately named diagnostic EXE, exact executable hash, source/tree/workflow identity, compiler receipts, PE inspection and focused test evidence. No installer, portable release ZIP, normal candidate files, tags or releases are created. The prior normal GUI is the control, unchanged.

For guest evidence, start the known exact diagnostic image with .NET `System.Diagnostics.ProcessStartInfo` in the isolated QA user's interactive session. Redirect both output streams (not the app subsystem), set the synthetic fixture as the working directory, and use the same reviewed isolated-profile/data setup as the original GUI qualification. The essential launch mechanism in PowerShell is:

```powershell
# $verifiedExe and $ownedFixture are existing, checked synthetic-only paths
# within the approved isolated guest. Never run on production user data.
$start = New-Object System.Diagnostics.ProcessStartInfo
$start.FileName = $verifiedExe
$start.WorkingDirectory = $ownedFixture
$start.UseShellExecute = $false
$start.RedirectStandardError = $true
$start.RedirectStandardOutput = $true
$start.EnvironmentVariables.Remove("DEVTEXTTOOLS_MEMORY_DIAGNOSTICS")
# For the opt-in run only:
$start.EnvironmentVariables["DEVTEXTTOOLS_MEMORY_DIAGNOSTICS"] = "1"
$process = [System.Diagnostics.Process]::Start($start)
$stderr = $process.StandardError.ReadToEndAsync()
$stdout = $process.StandardOutput.ReadToEndAsync()
# Observer continues while the GUI is open. Bind its exact PID/path, exercise
# the synthetic UI, sample counters on schedule, and close the GUI normally.
# After verified normal close, retrieve the completed tasks only; do not block
# the GUI while it is running. Retain only validated fixed-schema marker rows.
```

Use the same mechanism without setting the final environment entry for the opt-out control. The original normal artifact additionally has no feature at all. The GUI subsystem remains Windows GUI and no console attachment or parent-session environment change is required: the parent supplies inherited standard handles. Successful capture is not guaranteed by compilation, and on Windows a GUI program without inherited standard handles can silently discard Rust stderr output. Require the exact phase sequence from the real guest before trusting this route. Reject non-marker output from the structured phase record; do not copy arbitrary logs outside the isolated fixture. The example intentionally does not start a process by itself or replace the approved guest transport/identity/normal-close procedure.
