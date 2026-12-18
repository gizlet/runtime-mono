//! `launch`: Gizlet OS Schema 3 runner for the shared Mono 6.14.1 + FNA ARM64 runtime.
//!
//! Invoked by Gizlet OS Launcher as:
//!   `bin/launch run --dir=<dir> --entry=<relpath> --save=<save_dir> [-- <args...>]`
//!
//! Launches `bin/mono <entry>` against Gizlet OS Runtime 1 (preferring
//! `bin/gizlet-run`, falling back to `lib/ld-linux-aarch64.so.1`), preserving the
//! `bin/mono` symlink so Mono auto-relocates to `<runner_root>/etc/mono/config` and
//! `<runner_root>/lib/mono/4.5`. When `--desktop-gl` is passed, wraps
//! `bin/SdlDesktop.exe` inside `runtime-westonpack`'s `westonwrap.sh`. Optionally
//! supervises a `gptokeyb2` companion when `--gptk` is set.

mod cli;

use cli::{
    LaunchSpec, WritableDirs, env_config_from_process, parse_args, plan_engine_launch,
    plan_gptokeyb_launch, resolve_mono_bin, resolve_runtime_1, resolve_weston_root,
};
use std::ffi::{OsString, c_int};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, ExitStatus};
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

// Identical POSIX signal numbers on Linux (aarch64/x86_64) and macOS.
const SIGHUP: c_int = 1;
const SIGINT: c_int = 2;
const SIGKILL: c_int = 9;
const SIGTERM: c_int = 15;
const SIG_ERR: usize = usize::MAX;

static ENGINE_PID: AtomicI32 = AtomicI32::new(0);
static GPTOKEYB_PID: AtomicI32 = AtomicI32::new(0);
static RECEIVED_SIGNAL: AtomicI32 = AtomicI32::new(0);

unsafe extern "C" {
    fn signal(sig: c_int, handler: usize) -> usize;
    fn kill(pid: c_int, sig: c_int) -> c_int;
}

extern "C" fn forward_signal(sig: c_int) {
    let _ = RECEIVED_SIGNAL.compare_exchange(0, sig, Ordering::SeqCst, Ordering::SeqCst);
    let engine = ENGINE_PID.load(Ordering::Acquire);
    if engine > 0 {
        // SAFETY: kill(2) is async-signal-safe; engine > 0 targets only the tracked child PID.
        unsafe {
            kill(engine, sig);
        }
    }
    let gptk = GPTOKEYB_PID.load(Ordering::Acquire);
    if gptk > 0 {
        // SAFETY: kill(2) is async-signal-safe; gptk > 0 targets only the tracked child PID.
        unsafe {
            kill(gptk, sig);
        }
    }
}

struct SignalGuard {
    prev: [(c_int, usize); 3],
}

impl SignalGuard {
    fn install() -> Self {
        let handler = forward_signal as *const () as usize;
        let mut prev = [(SIGTERM, SIG_ERR), (SIGINT, SIG_ERR), (SIGHUP, SIG_ERR)];
        for (sig, slot) in &mut prev {
            // SAFETY: forward_signal has extern "C" fn(c_int) ABI and only runs async-signal-safe ops.
            *slot = unsafe { signal(*sig, handler) };
        }
        Self { prev }
    }
}

impl Drop for SignalGuard {
    fn drop(&mut self) {
        for &(sig, old) in &self.prev {
            if old != SIG_ERR {
                // SAFETY: restores the exact disposition returned earlier by signal(2).
                unsafe {
                    signal(sig, old);
                }
            }
        }
    }
}

fn send_signal(pid: c_int, sig: c_int) {
    if pid > 0 {
        // SAFETY: pid > 0 targets only an explicit child process.
        unsafe {
            kill(pid, sig);
        }
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
}

fn is_regular_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

/// Canonicalizes `runner_root` so paths remain absolute after `current_dir` changes,
/// while re-anchoring `mono_bin` without canonicalizing away the `bin/mono` symlink.
fn canonicalize_runner_paths(runner_root_raw: PathBuf, mono_bin_raw: PathBuf) -> (PathBuf, PathBuf) {
    let runner_root =
        fs::canonicalize(&runner_root_raw).unwrap_or_else(|_| runner_root_raw.clone());
    let mono_bin = mono_bin_raw
        .strip_prefix(&runner_root_raw)
        .map(|rel| runner_root.join(rel))
        .unwrap_or(mono_bin_raw);
    (runner_root, mono_bin)
}

fn prepare_writable_dirs(save: &Path) -> Result<WritableDirs, String> {
    fs::create_dir_all(save)
        .map_err(|e| format!("failed to create save directory {}: {e}", save.display()))?;
    let save_root = fs::canonicalize(save)
        .map_err(|e| format!("failed to resolve save directory {}: {e}", save.display()))?;
    let dirs = WritableDirs {
        home: save_root.join("home"),
        tmp: save_root.join("tmp"),
        cache: save_root.join("cache"),
        mesa_cache: save_root.join("cache/mesa"),
        config: save_root.join("config"),
        data: save_root.join("data"),
        save_root,
    };
    for dir in [
        &dirs.home,
        &dirs.tmp,
        &dirs.cache,
        &dirs.mesa_cache,
        &dirs.config,
        &dirs.data,
    ] {
        fs::create_dir_all(dir)
            .map_err(|e| format!("failed to create writable directory {}: {e}", dir.display()))?;
    }
    Ok(dirs)
}

fn verify_file_under_root(flag: &str, canon_root: &Path, relpath: &str) -> Result<PathBuf, String> {
    let joined = canon_root.join(relpath);
    let canon_file = fs::canonicalize(&joined).map_err(|e| {
        format!(
            "{flag} {relpath:?} not found under {}: {e}",
            canon_root.display()
        )
    })?;
    if !canon_file.starts_with(canon_root) {
        return Err(format!(
            "{flag} {relpath:?} resolves outside {} ({})",
            canon_root.display(),
            canon_file.display()
        ));
    }
    if !canon_file.is_file() {
        return Err(format!(
            "{flag} {relpath:?} ({}) is not a regular file",
            canon_file.display()
        ));
    }
    Ok(canon_file)
}

fn resolve_verified_entry(dir: &Path, entry: &str) -> Result<(PathBuf, PathBuf), String> {
    let canon_dir = fs::canonicalize(dir)
        .map_err(|e| format!("--dir {} is not accessible: {e}", dir.display()))?;
    if !canon_dir.is_dir() {
        return Err(format!("--dir {} is not a directory", dir.display()));
    }
    let canon_entry = verify_file_under_root("--entry", &canon_dir, entry)?;
    Ok((canon_dir, canon_entry))
}

fn resolve_verified_gptk(
    canon_dir: &Path,
    app_dir: Option<&Path>,
    gptk: &str,
) -> Result<PathBuf, String> {
    let primary = canon_dir.join(gptk);
    match fs::symlink_metadata(&primary) {
        Ok(_) => return verify_file_under_root("--gptk", canon_dir, gptk),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(format!(
                "--gptk {gptk:?} is not accessible under {}: {err}",
                canon_dir.display()
            ));
        }
    }

    if let Some(app_root) = app_dir.filter(|p| !p.as_os_str().is_empty())
        && let Ok(canon_app) = fs::canonicalize(app_root)
        && canon_app != canon_dir
        && canon_app.is_dir()
    {
        return verify_file_under_root("--gptk", &canon_app, gptk);
    }

    Err(format!(
        "--gptk {gptk:?} not found under {}",
        canon_dir.display()
    ))
}

fn command_from_spec(spec: &LaunchSpec) -> Command {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args).current_dir(&spec.current_dir);
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    cmd
}

fn io_err_exit_code(err: &io::Error) -> u8 {
    match err.kind() {
        io::ErrorKind::PermissionDenied => 126,
        _ => 127,
    }
}

fn signal_exit_code(sig: c_int) -> u8 {
    ((128 + sig) & 0xff) as u8
}

fn status_exit_code(status: ExitStatus) -> u8 {
    if let Some(code) = status.code() {
        (code & 0xff) as u8
    } else if let Some(sig) = status.signal() {
        signal_exit_code(sig as c_int)
    } else {
        1
    }
}

fn exec_spec(spec: &LaunchSpec) -> ExitCode {
    let err = command_from_spec(spec).exec();
    eprintln!("launch: failed to exec {}: {err}", spec.program.display());
    ExitCode::from(io_err_exit_code(&err))
}

fn terminate_child(child: &mut Child, pid_slot: &AtomicI32) {
    // Disarm async signal forwarding before polling/reaping so a recycled PID
    // can never be signaled once try_wait/wait collects this child.
    pid_slot.store(0, Ordering::Release);

    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }

    let pid = child.id() as c_int;
    send_signal(pid, SIGTERM);

    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }

    send_signal(pid, SIGKILL);
    loop {
        match child.wait() {
            Ok(_) => break,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn run_supervised(gptk_spec: &LaunchSpec, engine_spec: &LaunchSpec) -> u8 {
    ENGINE_PID.store(0, Ordering::SeqCst);
    GPTOKEYB_PID.store(0, Ordering::SeqCst);
    RECEIVED_SIGNAL.store(0, Ordering::SeqCst);

    let _guard = SignalGuard::install();

    // `gptokeyb2` initializes only `SDL_INIT_GAMECONTROLLER | SDL_INIT_TIMER`
    // (never Wayland/X11) and injects events via the inherited launcher-provided
    // `GIZLET_UINPUT_SOCK` AF_UNIX broker into kernel `uinput` (read by Weston's
    // `libinput`), so spawning it before `westonwrap.sh` (when `--desktop-gl` is
    // active) is intentional and avoids needing `WAYLAND_DISPLAY` / `DISPLAY`.
    let mut gptk_child = match command_from_spec(gptk_spec).spawn() {
        Ok(child) => child,
        Err(err) => {
            eprintln!(
                "launch: failed to spawn gptokeyb2 ({}): {err}",
                gptk_spec.program.display()
            );
            return io_err_exit_code(&err);
        }
    };
    let gptk_pid = gptk_child.id() as c_int;
    GPTOKEYB_PID.store(gptk_pid, Ordering::Release);

    let early_sig = RECEIVED_SIGNAL.load(Ordering::Acquire);
    if early_sig != 0 {
        terminate_child(&mut gptk_child, &GPTOKEYB_PID);
        return signal_exit_code(early_sig);
    }

    let mut engine_child = match command_from_spec(engine_spec).spawn() {
        Ok(child) => child,
        Err(err) => {
            eprintln!(
                "launch: failed to spawn {}: {err}",
                engine_spec.program.display()
            );
            terminate_child(&mut gptk_child, &GPTOKEYB_PID);
            return io_err_exit_code(&err);
        }
    };
    let engine_pid = engine_child.id() as c_int;
    ENGINE_PID.store(engine_pid, Ordering::Release);

    let sig = RECEIVED_SIGNAL.load(Ordering::Acquire);
    if sig != 0 {
        send_signal(engine_pid, sig);
        send_signal(gptk_pid, sig);
    }

    let wait_res = loop {
        match engine_child.wait() {
            Ok(status) => break Ok(status),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => break Err(err),
        }
    };
    ENGINE_PID.store(0, Ordering::Release);
    terminate_child(&mut gptk_child, &GPTOKEYB_PID);

    match wait_res {
        Ok(status) => status_exit_code(status),
        Err(err) => {
            eprintln!("launch: failed waiting for engine process: {err}");
            1
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let env = env_config_from_process();
    let self_exe = std::env::current_exe().ok();

    let cfg = match parse_args(&args, env) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(2);
        }
    };

    let (canon_dir, canon_entry) = match resolve_verified_entry(&cfg.dir, &cfg.entry) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(2);
        }
    };

    let canon_gptk = match &cfg.gptk {
        Some(rel) => match resolve_verified_gptk(&canon_dir, cfg.env.app_dir.as_deref(), rel) {
            Ok(path) => Some(path),
            Err(err) => {
                eprintln!("launch: {err}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let dirs = match prepare_writable_dirs(&cfg.save) {
        Ok(dirs) => dirs,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(1);
        }
    };

    let (runner_root_raw, mono_bin_raw) = match resolve_mono_bin(
        cfg.env.runner_root.as_deref(),
        self_exe.as_deref(),
        is_executable_file,
    ) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(127);
        }
    };
    let (runner_root, mono_bin) = canonicalize_runner_paths(runner_root_raw, mono_bin_raw);

    let runtime_1_raw = resolve_runtime_1(cfg.env.runtime_1.as_deref(), is_executable_file);
    let runtime_1 = fs::canonicalize(&runtime_1_raw).unwrap_or(runtime_1_raw);

    let weston_root = if cfg.desktop_gl {
        let (root, warning) = resolve_weston_root(cfg.env.runtimes_json.as_deref());
        if let Some(msg) = warning {
            eprintln!("launch: warning: {msg}");
        }
        Some(root)
    } else {
        None
    };

    let engine_spec = match plan_engine_launch(
        &cfg,
        &canon_dir,
        &canon_entry,
        &dirs,
        &runtime_1,
        &runner_root,
        &mono_bin,
        weston_root.as_deref(),
        is_executable_file,
        is_regular_file,
        |p| p.is_dir(),
    ) {
        Ok(spec) => spec,
        Err(err) => {
            eprintln!("launch: {err}");
            return ExitCode::from(127);
        }
    };

    if let Some(gptk_path) = canon_gptk {
        let gptk_spec = match plan_gptokeyb_launch(
            &cfg,
            &canon_dir,
            &gptk_path,
            &dirs,
            &runtime_1,
            is_executable_file,
            is_regular_file,
            |p| p.is_dir(),
        ) {
            Ok(spec) => spec,
            Err(err) => {
                eprintln!("launch: {err}");
                return ExitCode::from(127);
            }
        };
        ExitCode::from(run_supervised(&gptk_spec, &engine_spec))
    } else {
        exec_spec(&engine_spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cli::EnvConfig;
    use std::os::unix::fs::symlink;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicU64;
    use std::time::{SystemTime, UNIX_EPOCH};

    static SUPERVISE_LOCK: Mutex<()> = Mutex::new(());
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn make_temp_dir(label: &str) -> PathBuf {
        let base = std::env::var_os("TEST_TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!(
            "mono-launch-test-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write_exec_script(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn pid_alive(pid: c_int) -> bool {
        if pid <= 0 {
            return false;
        }
        // SAFETY: kill(pid, 0) checks process existence without sending a signal.
        unsafe { kill(pid, 0) == 0 }
    }

    #[test]
    fn canonicalize_runner_paths_preserves_mono_symlink() {
        let root = make_temp_dir("mono-symlink");
        let real_runner = root.join("real-mono");
        fs::create_dir_all(real_runner.join("bin")).unwrap();
        write_exec_script(&real_runner.join("bin/mono-sgen"), "#!/bin/sh\nexit 0\n");
        symlink("mono-sgen", real_runner.join("bin/mono")).unwrap();
        let link_runner = root.join("mono-link");
        symlink(&real_runner, &link_runner).unwrap();

        let (raw_root, raw_bin) =
            resolve_mono_bin(Some(&link_runner), None, is_executable_file).unwrap();
        let (runner_root, mono_bin) = canonicalize_runner_paths(raw_root, raw_bin);

        let canon_real = fs::canonicalize(&real_runner).unwrap();
        assert_eq!(runner_root, canon_real);
        assert_eq!(mono_bin, canon_real.join("bin/mono"));
        assert!(
            fs::symlink_metadata(&mono_bin)
                .unwrap()
                .file_type()
                .is_symlink()
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolve_verified_entry_blocks_symlink_escape_and_dir() {
        let root = make_temp_dir("entry");
        let app = root.join("app");
        fs::create_dir_all(app.join("subdir")).unwrap();
        let outside = root.join("outside.exe");
        fs::write(&outside, b"MZ").unwrap();
        fs::write(app.join("Game.exe"), b"MZ").unwrap();
        symlink(&outside, app.join("escape.exe")).unwrap();

        let (canon_dir, canon_entry) = resolve_verified_entry(&app, "Game.exe").unwrap();
        assert_eq!(canon_entry, canon_dir.join("Game.exe"));

        let err = resolve_verified_entry(&app, "escape.exe").unwrap_err();
        assert!(err.contains("outside"), "unexpected error: {err}");

        let dir_err = resolve_verified_entry(&app, "subdir").unwrap_err();
        assert!(
            dir_err.contains("regular file"),
            "unexpected error: {dir_err}"
        );

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn resolve_verified_gptk_falls_back_to_app_dir_and_blocks_escape() {
        let root = make_temp_dir("gptk");
        let payload = root.join("payload");
        let app = root.join("app");
        fs::create_dir_all(&payload).unwrap();
        fs::create_dir_all(&app).unwrap();
        let outside = root.join("outside.gptk");
        fs::write(&outside, "a = space\n").unwrap();
        fs::write(app.join("controls.gptk"), "a = space\n").unwrap();
        symlink(&outside, payload.join("escape.gptk")).unwrap();
        symlink(&outside, app.join("app-escape.gptk")).unwrap();

        let canon_payload = fs::canonicalize(&payload).unwrap();
        let canon_app = fs::canonicalize(&app).unwrap();

        let found = resolve_verified_gptk(&canon_payload, Some(&app), "controls.gptk").unwrap();
        assert_eq!(found, canon_app.join("controls.gptk"));

        fs::write(payload.join("controls.gptk"), "b = esc\n").unwrap();
        let primary = resolve_verified_gptk(&canon_payload, Some(&app), "controls.gptk").unwrap();
        assert_eq!(primary, canon_payload.join("controls.gptk"));

        let err = resolve_verified_gptk(&canon_payload, Some(&app), "escape.gptk").unwrap_err();
        assert!(err.contains("outside"), "unexpected error: {err}");

        let err2 =
            resolve_verified_gptk(&canon_payload, Some(&app), "app-escape.gptk").unwrap_err();
        assert!(err2.contains("outside"), "unexpected error: {err2}");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn prepare_writable_dirs_creates_expected_layout() {
        let root = make_temp_dir("save");
        let save = root.join("nested/save");
        let dirs = prepare_writable_dirs(&save).unwrap();
        assert!(dirs.save_root.is_absolute());
        assert!(dirs.home.is_dir());
        assert!(dirs.tmp.is_dir());
        assert!(dirs.cache.is_dir());
        assert!(dirs.mesa_cache.is_dir());
        assert!(dirs.config.is_dir());
        assert!(dirs.data.is_dir());
        assert_eq!(dirs.mesa_cache, dirs.cache.join("mesa"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn subprocess_default_and_desktop_gl_specs_execute_with_expected_env_and_argv() {
        let root = make_temp_dir("subproc");
        let app = root.join("app");
        let save = root.join("save");
        let rt1 = root.join("rt1");
        let runner = root.join("mono");
        let weston = root.join("weston");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(runner.join("lib")).unwrap();
        fs::write(app.join("Game.exe"), b"MZ").unwrap();
        fs::create_dir_all(runner.join("bin")).unwrap();
        write_exec_script(&runner.join("bin/mono-sgen"), "#!/bin/sh\nexit 0\n");
        symlink("mono-sgen", runner.join("bin/mono")).unwrap();
        fs::write(runner.join("bin/SdlDesktop.exe"), b"MZ").unwrap();

        let dump_script = "#!/bin/sh\n\
            printf 'PWD=%s\\n' \"$PWD\"\n\
            printf 'LD=%s\\n' \"${LD_LIBRARY_PATH:-}\"\n\
            printf 'WRAPPED=%s\\n' \"${WRAPPED_LIBRARY_PATH:-}\"\n\
            printf 'NOX=%s\\n' \"${WESTON_DISABLE_XWAYLAND:-}\"\n\
            printf 'SDL=%s\\n' \"${SDL_VIDEODRIVER:-}\"\n\
            printf 'GL=%s\\n' \"${SDL_VIDEO_GL_DRIVER:-}\"\n\
            printf 'EGL=%s\\n' \"${SDL_VIDEO_EGL_DRIVER:-}\"\n\
            for a in \"$@\"; do printf 'ARG=%s\\n' \"$a\"; done\n";
        write_exec_script(&rt1.join("bin/gizlet-run"), dump_script);
        write_exec_script(&weston.join("westonwrap.sh"), dump_script);

        let (canon_dir, canon_entry) = resolve_verified_entry(&app, "Game.exe").unwrap();
        let dirs = prepare_writable_dirs(&save).unwrap();
        let (raw_root, raw_bin) =
            resolve_mono_bin(Some(&runner), None, is_executable_file).unwrap();
        let (canon_runner, mono_bin) = canonicalize_runner_paths(raw_root, raw_bin);
        let canon_rt1 = fs::canonicalize(&rt1).unwrap();
        let canon_weston = fs::canonicalize(&weston).unwrap();

        let env = EnvConfig {
            ld_library_path: Some(OsString::from("/prior/lib")),
            wrapped_library_path: Some(OsString::from("/prior/wrapped")),
            runtimes_json: Some(format!(
                r#"[{{"id":"io.gizlet.runtime-westonpack","path":"{}"}}]"#,
                canon_weston.display()
            )),
            ..EnvConfig::default()
        };

        // Default mode.
        let cfg_default = parse_args(
            &[
                "run",
                &format!("--dir={}", app.display()),
                "--entry=Game.exe",
                &format!("--save={}", save.display()),
                "--",
                "--arg",
                "two words",
            ]
            .into_iter()
            .map(OsString::from)
            .collect::<Vec<_>>(),
            env.clone(),
        )
        .unwrap();
        let spec_default = plan_engine_launch(
            &cfg_default,
            &canon_dir,
            &canon_entry,
            &dirs,
            &canon_rt1,
            &canon_runner,
            &mono_bin,
            None,
            is_executable_file,
            is_regular_file,
            |p| p.is_dir(),
        )
        .unwrap();
        let out_default = command_from_spec(&spec_default).output().unwrap();
        assert!(out_default.status.success());
        let text_default = String::from_utf8(out_default.stdout).unwrap();
        assert!(text_default.contains(&format!("PWD={}\n", canon_dir.display())));
        assert!(text_default.contains(&format!("LD={}/lib:/prior/lib\n", canon_runner.display())));
        assert!(text_default.contains(&format!("ARG={}/bin/mono\n", canon_runner.display())));
        assert!(text_default.contains(&format!("ARG={}\n", canon_entry.display())));
        assert!(text_default.contains("ARG=two words\n"));

        // --desktop-gl mode.
        let cfg_gl = parse_args(
            &[
                "run",
                &format!("--dir={}", app.display()),
                "--entry=Game.exe",
                &format!("--save={}", save.display()),
                "--desktop-gl",
                "--",
                "--gl-arg",
            ]
            .into_iter()
            .map(OsString::from)
            .collect::<Vec<_>>(),
            env,
        )
        .unwrap();
        let (resolved_weston, warn) = resolve_weston_root(cfg_gl.env.runtimes_json.as_deref());
        assert!(warn.is_none());
        let spec_gl = plan_engine_launch(
            &cfg_gl,
            &canon_dir,
            &canon_entry,
            &dirs,
            &canon_rt1,
            &canon_runner,
            &mono_bin,
            Some(&resolved_weston),
            is_executable_file,
            is_regular_file,
            |p| p.is_dir(),
        )
        .unwrap();
        let out_gl = command_from_spec(&spec_gl).output().unwrap();
        assert!(out_gl.status.success());
        let text_gl = String::from_utf8(out_gl.stdout).unwrap();
        assert!(text_gl.contains("NOX=1\n"));
        assert!(text_gl.contains("SDL=wayland\n"));
        assert!(text_gl.contains(&format!(
            "GL={}/usr/lib/aarch64-linux-gnu/libGL.so.1\n",
            canon_weston.display()
        )));
        assert!(text_gl.contains(&format!("EGL={}/lib/libEGL.so.1\n", canon_rt1.display())));
        assert!(text_gl.contains(&format!(
            "WRAPPED={}/lib:/prior/wrapped\n",
            canon_runner.display()
        )));
        assert!(text_gl.contains(&format!("LD={}/lib:/prior/lib\n", canon_runner.display())));
        assert!(text_gl.contains(&format!("ARG={}/bin/mono\n", canon_runner.display())));
        assert!(text_gl.contains(&format!(
            "ARG={}/bin/SdlDesktop.exe\n",
            canon_runner.display()
        )));
        assert!(text_gl.contains("ARG=--gl-arg\n"));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn run_supervised_terminates_fake_gptokeyb_on_engine_exit() {
        let _lock = SUPERVISE_LOCK.lock().unwrap();
        let root = make_temp_dir("supervise");
        let pid_file = root.join("gptk.pid");
        let term_file = root.join("gptk.term");
        let gptk_script = root.join("fake-gptokeyb2.sh");
        let engine_script = root.join("fake-engine.sh");

        write_exec_script(
            &gptk_script,
            &format!(
                "#!/bin/sh\n\
                 sleep 30 &\n\
                 spid=$!\n\
                 trap 'kill \"$spid\" 2>/dev/null || true; echo terminated > \"{term}\"; exit 0' TERM\n\
                 echo $$ > \"{pid}\"\n\
                 wait \"$spid\" 2>/dev/null || true\n",
                term = term_file.display(),
                pid = pid_file.display(),
            ),
        );
        write_exec_script(
            &engine_script,
            &format!(
                "#!/bin/sh\n\
                 i=0\n\
                 while [ ! -s \"{pid}\" ] && [ \"$i\" -lt 100 ]; do sleep 0.02; i=$((i+1)); done\n\
                 exit 42\n",
                pid = pid_file.display(),
            ),
        );

        let gptk_spec = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![gptk_script.into_os_string()],
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let engine_spec = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![engine_script.into_os_string()],
            env: Vec::new(),
            current_dir: root.clone(),
        };

        let code = run_supervised(&gptk_spec, &engine_spec);
        assert_eq!(code, 42);

        let pid_text = fs::read_to_string(&pid_file).unwrap();
        let gptk_pid: c_int = pid_text.trim().parse().unwrap();
        assert!(
            !pid_alive(gptk_pid),
            "fake gptokeyb2 PID {gptk_pid} still alive"
        );
        assert!(term_file.is_file(), "fake gptokeyb2 did not receive SIGTERM");

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn run_supervised_kills_gptokeyb_when_engine_fails_or_ignores_term() {
        let _lock = SUPERVISE_LOCK.lock().unwrap();
        let root = make_temp_dir("supervise-err");
        let pid_file = root.join("gptk.pid");
        let gptk_script = root.join("fake-gptokeyb2.sh");

        write_exec_script(
            &gptk_script,
            &format!(
                "#!/bin/sh\n\
                 sleep 30 &\n\
                 spid=$!\n\
                 trap 'kill \"$spid\" 2>/dev/null || true; exit 0' TERM\n\
                 echo $$ > \"{pid}\"\n\
                 wait \"$spid\" 2>/dev/null || true\n",
                pid = pid_file.display(),
            ),
        );

        let gptk_spec = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![gptk_script.into_os_string()],
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let missing_engine = LaunchSpec {
            program: root.join("does-not-exist"),
            args: Vec::new(),
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let code = run_supervised(&gptk_spec, &missing_engine);
        assert_eq!(code, 127);
        if let Ok(pid_text) = fs::read_to_string(&pid_file)
            && let Ok(pid) = pid_text.trim().parse::<c_int>()
        {
            assert!(
                !pid_alive(pid),
                "gptokeyb2 leaked after engine spawn failure"
            );
        }

        // Engine killed by SIGTERM -> 128 + 15 = 143.
        let sig_engine = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![OsString::from("-c"), OsString::from("kill -TERM $$")],
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let sig_code = run_supervised(&gptk_spec, &sig_engine);
        assert_eq!(sig_code, 143);

        // Stubborn fake gptokeyb2 that ignores SIGTERM gets SIGKILL after 1s.
        let stubborn_pid = root.join("stubborn.pid");
        let stubborn_script = root.join("stubborn-gptk.sh");
        write_exec_script(
            &stubborn_script,
            &format!(
                "#!/bin/sh\n\
                 trap '' TERM\n\
                 echo $$ > \"{pid}\"\n\
                 while :; do sleep 0.1; done\n",
                pid = stubborn_pid.display(),
            ),
        );
        let quick_engine = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![
                OsString::from("-c"),
                OsString::from(format!(
                    "i=0; while [ ! -s \"{pid}\" ] && [ \"$i\" -lt 100 ]; do sleep 0.02; i=$((i+1)); done; exit 0",
                    pid = stubborn_pid.display(),
                )),
            ],
            env: Vec::new(),
            current_dir: root.clone(),
        };
        let stubborn_spec = LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args: vec![stubborn_script.into_os_string()],
            env: Vec::new(),
            current_dir: root.clone(),
        };
        assert_eq!(run_supervised(&stubborn_spec, &quick_engine), 0);
        let spid: c_int = fs::read_to_string(&stubborn_pid)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(!pid_alive(spid), "stubborn gptokeyb2 PID {spid} still alive");

        fs::remove_dir_all(&root).unwrap();
    }
}
