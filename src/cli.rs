//! CLI parsing, path validation, JSON runtime discovery, and launch planning for `launch`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub const DEFAULT_RUNTIME_1: &str = "/data/device/runtime/1";
pub const RUNTIME_1_CANDIDATES: [&str; 3] = [
    "/run/gizlet-ota-runtime",
    "/data/device/runtime/1-current",
    DEFAULT_RUNTIME_1,
];

pub const WESTONPACK_ID: &str = "io.gizlet.runtime-westonpack";
pub const DEFAULT_WESTON_ROOT: &str = "/run/gizlet/mnt/io.gizlet.runtime-westonpack";

pub const USAGE: &str = "\
usage: launch run --dir=<dir> --entry=<relpath> --save=<save_dir> \
[--gptk=<relpath>] [--desktop-gl] [-- [--gptk=<relpath>] [--desktop-gl] <app_args...>]";

const MAX_JSON_DEPTH: usize = 64;

/// Relevant environment inputs captured for deterministic testing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvConfig {
    pub app_dir: Option<PathBuf>,
    pub save_dir: Option<PathBuf>,
    pub runtime_1: Option<PathBuf>,
    pub runner_root: Option<PathBuf>,
    pub payload_root: Option<PathBuf>,
    pub runtimes_json: Option<String>,
    pub ld_library_path: Option<OsString>,
    pub wrapped_library_path: Option<OsString>,
    pub ld_preload: Option<OsString>,
    pub openssl_modules: Option<OsString>,
    pub weston_disable_xwayland: Option<OsString>,
}

/// Validated Gizlet Launcher invocation (`launch run --dir=... --entry=... --save=...`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunConfig {
    pub dir: PathBuf,
    pub entry: String,
    pub save: PathBuf,
    pub gptk: Option<String>,
    pub desktop_gl: bool,
    pub args: Vec<OsString>,
    pub env: EnvConfig,
}

/// Writable per-app directory layout created under canonical `--save`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WritableDirs {
    pub save_root: PathBuf,
    pub home: PathBuf,
    pub tmp: PathBuf,
    pub cache: PathBuf,
    pub mesa_cache: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
}

/// Resolved executable + arguments to invoke a Runtime 1-linked binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoaderInvocation {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub openssl_modules: Option<PathBuf>,
}

/// Planned subprocess execution (program, argv, environment overrides, cwd).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: Vec<(String, OsString)>,
    pub current_dir: PathBuf,
}

fn non_empty_str(map: &HashMap<String, OsString>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(|v| v.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn non_empty_os(map: &HashMap<String, OsString>, key: &str) -> Option<OsString> {
    map.get(key).filter(|v| !v.is_empty()).cloned()
}

fn non_empty_path(map: &HashMap<String, OsString>, key: &str) -> Option<PathBuf> {
    non_empty_os(map, key).map(PathBuf::from)
}

pub fn env_config_from_map(map: &HashMap<String, OsString>) -> EnvConfig {
    EnvConfig {
        app_dir: non_empty_path(map, "GIZLET_APP_DIR"),
        save_dir: non_empty_path(map, "GIZLET_SAVE_DIR"),
        runtime_1: non_empty_path(map, "GIZLET_RUNTIME_1"),
        runner_root: non_empty_path(map, "GIZLET_RUNNER_ROOT"),
        payload_root: non_empty_path(map, "GIZLET_PAYLOAD_ROOT"),
        runtimes_json: non_empty_str(map, "GIZLET_RUNTIMES_JSON"),
        ld_library_path: non_empty_os(map, "LD_LIBRARY_PATH"),
        wrapped_library_path: non_empty_os(map, "WRAPPED_LIBRARY_PATH"),
        ld_preload: non_empty_os(map, "LD_PRELOAD"),
        openssl_modules: non_empty_os(map, "OPENSSL_MODULES"),
        weston_disable_xwayland: non_empty_os(map, "WESTON_DISABLE_XWAYLAND"),
    }
}

pub fn env_config_from_process() -> EnvConfig {
    let map: HashMap<String, OsString> = std::env::vars_os()
        .filter_map(|(k, v)| k.into_string().ok().map(|ks| (ks, v)))
        .collect();
    env_config_from_map(&map)
}

fn strip_flag_prefix<'a>(arg: &'a OsStr, prefix: &str) -> Option<&'a OsStr> {
    arg.as_bytes()
        .strip_prefix(prefix.as_bytes())
        .map(OsStr::from_bytes)
}

fn require_utf8(flag: &str, val: &OsStr) -> Result<String, String> {
    val.to_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| format!("{flag} must be valid UTF-8"))
}

/// Validates a relative POSIX path with no leading `/`, `\`, `\0`, `:`,
/// empty segments, `.`, or `..`.
pub fn validate_relpath(flag: &str, value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!("{flag} must not be empty"));
    }
    if value.starts_with('/') || value.contains(['\\', '\0', ':']) {
        return Err(format!("{flag} {value:?} must be a relative POSIX path"));
    }
    for seg in value.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(format!(
                "{flag} {value:?} must not contain empty, '.' or '..' segments"
            ));
        }
    }
    Ok(value.to_string())
}

/// Parses `argv[1..]` for `launch`.
///
/// Runner options (`--gptk`, `--desktop-gl`) are accepted both before `--` and as
/// leading options after `--` (stopping at a second `--`, which is consumed, or at
/// the first unrecognized argument, which is forwarded verbatim with all trailing args).
pub fn parse_args(args: &[OsString], env: EnvConfig) -> Result<RunConfig, String> {
    if args.first().map(|a| a.as_bytes()) != Some(b"run") {
        return Err(format!("expected 'run' subcommand\n{USAGE}"));
    }

    let mut dir: Option<PathBuf> = None;
    let mut entry: Option<String> = None;
    let mut save: Option<PathBuf> = None;
    let mut gptk: Option<String> = None;
    let mut desktop_gl = false;
    let mut pass_args: Vec<OsString> = Vec::new();

    let rest = &args[1..];
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        if arg.as_bytes() == b"--" {
            let tail = &rest[i + 1..];
            let mut j = 0;
            while j < tail.len() {
                let targ = &tail[j];
                if targ.as_bytes() == b"--" {
                    j += 1;
                    break;
                }
                if let Some(val) = strip_flag_prefix(targ, "--gptk=") {
                    gptk = Some(require_utf8("--gptk", val)?);
                } else if targ.as_bytes() == b"--gptk" {
                    j += 1;
                    let val = tail.get(j).ok_or("--gptk requires a value")?;
                    gptk = Some(require_utf8("--gptk", val)?);
                } else if targ.as_bytes() == b"--desktop-gl" {
                    desktop_gl = true;
                } else {
                    break;
                }
                j += 1;
            }
            pass_args.extend(tail[j..].iter().cloned());
            break;
        }

        if let Some(val) = strip_flag_prefix(arg, "--dir=") {
            if val.is_empty() {
                return Err("--dir must not be empty".into());
            }
            dir = Some(PathBuf::from(val));
        } else if arg.as_bytes() == b"--dir" {
            i += 1;
            let val = rest.get(i).ok_or("--dir requires a value")?;
            if val.is_empty() {
                return Err("--dir must not be empty".into());
            }
            dir = Some(PathBuf::from(val));
        } else if let Some(val) = strip_flag_prefix(arg, "--entry=") {
            entry = Some(require_utf8("--entry", val)?);
        } else if arg.as_bytes() == b"--entry" {
            i += 1;
            let val = rest.get(i).ok_or("--entry requires a value")?;
            entry = Some(require_utf8("--entry", val)?);
        } else if let Some(val) = strip_flag_prefix(arg, "--save=") {
            if val.is_empty() {
                return Err("--save must not be empty".into());
            }
            save = Some(PathBuf::from(val));
        } else if arg.as_bytes() == b"--save" {
            i += 1;
            let val = rest.get(i).ok_or("--save requires a value")?;
            if val.is_empty() {
                return Err("--save must not be empty".into());
            }
            save = Some(PathBuf::from(val));
        } else if let Some(val) = strip_flag_prefix(arg, "--gptk=") {
            gptk = Some(require_utf8("--gptk", val)?);
        } else if arg.as_bytes() == b"--gptk" {
            i += 1;
            let val = rest.get(i).ok_or("--gptk requires a value")?;
            gptk = Some(require_utf8("--gptk", val)?);
        } else if arg.as_bytes() == b"--desktop-gl" {
            desktop_gl = true;
        } else {
            return Err(format!("unexpected argument {arg:?}\n{USAGE}"));
        }
        i += 1;
    }

    let dir = dir
        .or_else(|| env.payload_root.clone())
        .or_else(|| env.app_dir.clone())
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            format!("missing --dir (or GIZLET_PAYLOAD_ROOT / GIZLET_APP_DIR)\n{USAGE}")
        })?;
    let entry_raw = entry.ok_or_else(|| format!("missing --entry\n{USAGE}"))?;
    let entry = validate_relpath("--entry", &entry_raw)?;
    let gptk = match gptk {
        Some(raw) => Some(validate_relpath("--gptk", &raw)?),
        None => None,
    };
    let save = save
        .or_else(|| env.save_dir.clone())
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("missing --save (or GIZLET_SAVE_DIR)\n{USAGE}"))?;

    Ok(RunConfig {
        dir,
        entry,
        save,
        gptk,
        desktop_gl,
        args: pass_args,
        env,
    })
}

/// Resolves the active Gizlet OS Runtime 1 root.
/// When `GIZLET_RUNTIME_1` is set, uses it strictly; otherwise probes the
/// standard Gizlet OS Runtime 1 mount points in priority order.
pub fn resolve_runtime_1<F>(env_rt1: Option<&Path>, is_exec: F) -> PathBuf
where
    F: Fn(&Path) -> bool,
{
    if let Some(rt) = env_rt1.filter(|p| !p.as_os_str().is_empty()) {
        return rt.to_path_buf();
    }
    for cand in RUNTIME_1_CANDIDATES {
        let root = Path::new(cand);
        if is_exec(&root.join("bin/gizlet-run"))
            || is_exec(&root.join("lib/ld-linux-aarch64.so.1"))
        {
            return root.to_path_buf();
        }
    }
    PathBuf::from(DEFAULT_RUNTIME_1)
}

/// Locates `bin/mono` (or `bin/mono-sgen`) from `GIZLET_RUNNER_ROOT` (mounted
/// `runtime.sqfs`) or alongside `self_exe` (`/proc/self/exe`), returning
/// `(runner_root, mono_bin)` without canonicalizing away the `bin/mono` symlink.
pub fn resolve_mono_bin<F>(
    runner_root: Option<&Path>,
    self_exe: Option<&Path>,
    is_exec: F,
) -> Result<(PathBuf, PathBuf), String>
where
    F: Fn(&Path) -> bool,
{
    let mut roots = Vec::new();
    if let Some(root) = runner_root.filter(|p| !p.as_os_str().is_empty()) {
        roots.push(root.to_path_buf());
    }
    if let Some(exe_dir) = self_exe.and_then(Path::parent) {
        if exe_dir.file_name().and_then(OsStr::to_str) == Some("bin") {
            if let Some(parent) = exe_dir.parent()
                && !parent.as_os_str().is_empty()
                && !roots.iter().any(|r| r == parent)
            {
                roots.push(parent.to_path_buf());
            }
        } else if !exe_dir.as_os_str().is_empty() && !roots.iter().any(|r| r == exe_dir) {
            roots.push(exe_dir.to_path_buf());
        }
    }

    let mut tried = Vec::new();
    for root in roots {
        for rel in ["bin/mono", "bin/mono-sgen"] {
            let cand = root.join(rel);
            if is_exec(&cand) {
                return Ok((root, cand));
            }
            tried.push(cand);
        }
    }

    let list = tried
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "could not locate bin/mono binary (checked: {list}); set GIZLET_RUNNER_ROOT to the mounted runtime.sqfs root"
    ))
}

/// Plans how to execute `target_bin` against `runtime_1`: prefers `bin/gizlet-run`
/// when executable, otherwise invokes `lib/ld-linux-aarch64.so.1 --library-path ...`.
pub fn build_loader_invocation<F>(
    runtime_1: &Path,
    extra_lib_path: Option<&OsStr>,
    target_bin: &Path,
    target_args: &[OsString],
    is_exec: F,
) -> Result<LoaderInvocation, String>
where
    F: Fn(&Path) -> bool,
{
    let gizlet_run = runtime_1.join("bin/gizlet-run");
    if is_exec(&gizlet_run) {
        let mut args = Vec::with_capacity(1 + target_args.len());
        args.push(target_bin.as_os_str().to_os_string());
        args.extend(target_args.iter().cloned());
        return Ok(LoaderInvocation {
            program: gizlet_run,
            args,
            openssl_modules: None,
        });
    }

    let loader = runtime_1.join("lib/ld-linux-aarch64.so.1");
    if is_exec(&loader) {
        let lib_path = prepend_colon_path(&runtime_1.join("lib"), extra_lib_path);
        let mut args = Vec::with_capacity(3 + target_args.len());
        args.push(OsString::from("--library-path"));
        args.push(lib_path);
        args.push(target_bin.as_os_str().to_os_string());
        args.extend(target_args.iter().cloned());
        return Ok(LoaderInvocation {
            program: loader,
            args,
            openssl_modules: Some(runtime_1.join("lib/ossl-modules")),
        });
    }

    Err(format!(
        "Runtime 1 at {} has neither bin/gizlet-run nor lib/ld-linux-aarch64.so.1",
        runtime_1.display()
    ))
}

/// Prepends `entry` to a colon-separated environment variable unless already first.
pub fn prepend_colon_path(entry: &Path, existing: Option<&OsStr>) -> OsString {
    let mut out = entry.as_os_str().to_os_string();
    if let Some(prev) = existing.filter(|v| !v.is_empty()) {
        let eb = entry.as_os_str().as_bytes();
        let pb = prev.as_bytes();
        if pb == eb || pb.strip_prefix(eb).is_some_and(|rest| rest.starts_with(b":")) {
            return prev.to_os_string();
        }
        out.push(":");
        out.push(prev);
    }
    out
}

/// Resolves the westonpack mount root from `GIZLET_RUNTIMES_JSON`, falling back
/// to `/run/gizlet/mnt/io.gizlet.runtime-westonpack`. Returns an optional warning
/// if `GIZLET_RUNTIMES_JSON` could not be parsed.
pub fn resolve_weston_root(runtimes_json: Option<&str>) -> (PathBuf, Option<String>) {
    if let Some(raw) = runtimes_json.map(str::trim).filter(|s| !s.is_empty()) {
        match parse_weston_root_from_json(raw) {
            Ok(Some(path)) => return (path, None),
            Ok(None) => return (PathBuf::from(DEFAULT_WESTON_ROOT), None),
            Err(err) => {
                return (
                    PathBuf::from(DEFAULT_WESTON_ROOT),
                    Some(format!(
                        "ignoring invalid GIZLET_RUNTIMES_JSON ({err}); falling back to {DEFAULT_WESTON_ROOT}"
                    )),
                );
            }
        }
    }
    (PathBuf::from(DEFAULT_WESTON_ROOT), None)
}

/// Extracts the westonpack runtime `path` from a `GIZLET_RUNTIMES_JSON` array.
/// Matches `id == "io.gizlet.runtime-westonpack"` first, then any entry whose
/// `mount_names` contains a string starting with `"weston"`.
pub fn parse_weston_root_from_json(input: &str) -> Result<Option<PathBuf>, String> {
    let mut parser = JsonParser::new(input);
    parser.skip_ws();
    parser.expect_byte(b'[')?;
    parser.skip_ws();

    let mut by_id: Option<PathBuf> = None;
    let mut by_mount: Option<PathBuf> = None;

    if parser.peek() != Some(b']') {
        loop {
            parser.skip_ws();
            if parser.peek() == Some(b'{') {
                let entry = parser.parse_runtime_entry(1)?;
                if let Some(path) = entry.path.filter(|p| !p.is_empty() && !p.contains('\0')) {
                    if entry.id.as_deref() == Some(WESTONPACK_ID) && by_id.is_none() {
                        by_id = Some(PathBuf::from(path));
                    } else if entry
                        .mount_names
                        .iter()
                        .any(|m| m.starts_with("weston"))
                        && by_mount.is_none()
                    {
                        by_mount = Some(PathBuf::from(path));
                    }
                }
            } else {
                parser.skip_value(1)?;
            }
            parser.skip_ws();
            match parser.next_byte() {
                Some(b',') => continue,
                Some(b']') => break,
                _ => return Err("expected ',' or ']' in runtimes array".into()),
            }
        }
    } else {
        parser.next_byte();
    }

    parser.skip_ws();
    if parser.peek().is_some() {
        return Err("trailing characters after JSON array".into());
    }
    Ok(by_id.or(by_mount))
}

#[derive(Default)]
struct RuntimeEntry {
    id: Option<String>,
    mount_names: Vec<String>,
    path: Option<String>,
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        match self.next_byte() {
            Some(b) if b == expected => Ok(()),
            _ => Err(format!("expected '{}' at byte {}", expected as char, self.pos)),
        }
    }

    fn parse_runtime_entry(&mut self, depth: usize) -> Result<RuntimeEntry, String> {
        if depth > MAX_JSON_DEPTH {
            return Err("JSON nesting depth exceeded".into());
        }
        self.expect_byte(b'{')?;
        self.skip_ws();
        let mut entry = RuntimeEntry::default();
        if self.peek() == Some(b']') {
            return Err("unexpected ']' in object".into());
        }
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(entry);
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect_byte(b':')?;
            self.skip_ws();
            match key.as_str() {
                "id" if self.peek() == Some(b'"') => entry.id = Some(self.parse_string()?),
                "path" if self.peek() == Some(b'"') => entry.path = Some(self.parse_string()?),
                "mount_names" if self.peek() == Some(b'[') => {
                    entry.mount_names = self.parse_string_array(depth + 1)?;
                }
                _ => self.skip_value(depth + 1)?,
            }
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b'}') => break,
                _ => return Err("expected ',' or '}' in object".into()),
            }
        }
        Ok(entry)
    }

    fn parse_string_array(&mut self, depth: usize) -> Result<Vec<String>, String> {
        if depth > MAX_JSON_DEPTH {
            return Err("JSON nesting depth exceeded".into());
        }
        self.expect_byte(b'[')?;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(items);
        }
        loop {
            self.skip_ws();
            if self.peek() == Some(b'"') {
                items.push(self.parse_string()?);
            } else {
                self.skip_value(depth + 1)?;
            }
            self.skip_ws();
            match self.next_byte() {
                Some(b',') => continue,
                Some(b']') => break,
                _ => return Err("expected ',' or ']' in array".into()),
            }
        }
        Ok(items)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = Vec::new();
        while let Some(b) = self.next_byte() {
            match b {
                b'"' => {
                    return String::from_utf8(out)
                        .map_err(|_| "invalid UTF-8 in JSON string".into());
                }
                b'\\' => {
                    let esc = self.next_byte().ok_or("unterminated escape sequence")?;
                    match esc {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                if self.next_byte() != Some(b'\\') || self.next_byte() != Some(b'u')
                                {
                                    return Err("missing low surrogate in \\u escape".into());
                                }
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid low surrogate in \\u escape".into());
                                }
                                let scalar = 0x10000
                                    + (((u32::from(code) - 0xD800) << 10)
                                        | (u32::from(low) - 0xDC00));
                                char::from_u32(scalar).ok_or("invalid Unicode scalar")?
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err("unexpected low surrogate in \\u escape".into());
                            } else {
                                char::from_u32(u32::from(code)).ok_or("invalid Unicode scalar")?
                            };
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return Err(format!("invalid JSON escape '\\{}'", esc as char)),
                    }
                }
                0x00..=0x1F => return Err("unescaped control character in JSON string".into()),
                _ => out.push(b),
            }
        }
        Err("unterminated JSON string".into())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = self.next_byte().ok_or("truncated \\u escape")?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err("invalid hex digit in \\u escape".into()),
            };
            val = (val << 4) | digit;
        }
        Ok(val)
    }

    fn skip_value(&mut self, depth: usize) -> Result<(), String> {
        if depth > MAX_JSON_DEPTH {
            return Err("JSON nesting depth exceeded".into());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'"') => {
                let _ = self.parse_string()?;
                Ok(())
            }
            Some(b'{') => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_ws();
                    let _ = self.parse_string()?;
                    self.skip_ws();
                    self.expect_byte(b':')?;
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.next_byte() {
                        Some(b',') => continue,
                        Some(b'}') => return Ok(()),
                        _ => return Err("expected ',' or '}' while skipping object".into()),
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value(depth + 1)?;
                    self.skip_ws();
                    match self.next_byte() {
                        Some(b',') => continue,
                        Some(b']') => return Ok(()),
                        _ => return Err("expected ',' or ']' while skipping array".into()),
                    }
                }
            }
            Some(b't') => self.expect_literal(b"true"),
            Some(b'f') => self.expect_literal(b"false"),
            Some(b'n') => self.expect_literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.skip_number(),
            _ => Err(format!("unexpected token at byte {}", self.pos)),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("invalid literal at byte {}", self.pos))
        }
    }

    fn skip_number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.next_byte() {
            Some(b'0') => {}
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err("invalid JSON number".into()),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.next_byte(), Some(b'0'..=b'9')) {
                return Err("invalid JSON fraction".into());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.next_byte(), Some(b'0'..=b'9')) {
                return Err("invalid JSON exponent".into());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(())
    }
}

fn push_common_env<FD>(
    env: &mut Vec<(String, OsString)>,
    cfg: &RunConfig,
    canon_dir: &Path,
    dirs: &WritableDirs,
    runtime_1: &Path,
    loader: &LoaderInvocation,
    is_dir: &FD,
) where
    FD: Fn(&Path) -> bool,
{
    env.push((
        "GIZLET_RUNTIME_1".into(),
        runtime_1.as_os_str().to_os_string(),
    ));
    env.push(("HOME".into(), dirs.home.as_os_str().to_os_string()));
    env.push(("TMPDIR".into(), dirs.tmp.as_os_str().to_os_string()));
    env.push((
        "XDG_CACHE_HOME".into(),
        dirs.cache.as_os_str().to_os_string(),
    ));
    env.push((
        "XDG_CONFIG_HOME".into(),
        dirs.config.as_os_str().to_os_string(),
    ));
    env.push(("XDG_DATA_HOME".into(), dirs.data.as_os_str().to_os_string()));
    env.push((
        "GIZLET_SAVE_DIR".into(),
        dirs.save_root.as_os_str().to_os_string(),
    ));
    env.push((
        "MESA_SHADER_CACHE_DIR".into(),
        dirs.mesa_cache.as_os_str().to_os_string(),
    ));
    if cfg.env.app_dir.is_none() {
        env.push(("GIZLET_APP_DIR".into(), canon_dir.as_os_str().to_os_string()));
    }
    if let Some(ossl_dir) = &loader.openssl_modules
        && cfg.env.openssl_modules.is_none()
        && is_dir(ossl_dir)
    {
        env.push((
            "OPENSSL_MODULES".into(),
            ossl_dir.as_os_str().to_os_string(),
        ));
    }
}

/// Plans the Mono engine command (either directly via Runtime 1 or wrapped in
/// `westonwrap.sh` with `bin/SdlDesktop.exe` when `weston_root` is `Some`).
#[allow(clippy::too_many_arguments)]
pub fn plan_engine_launch<FE, FF, FD>(
    cfg: &RunConfig,
    canon_dir: &Path,
    canon_entry: &Path,
    dirs: &WritableDirs,
    runtime_1: &Path,
    runner_root: &Path,
    mono_bin: &Path,
    weston_root: Option<&Path>,
    is_exec: FE,
    is_file: FF,
    is_dir: FD,
) -> Result<LaunchSpec, String>
where
    FE: Fn(&Path) -> bool,
    FF: Fn(&Path) -> bool,
    FD: Fn(&Path) -> bool,
{
    let westonwrap = if let Some(weston) = weston_root {
        let wrap = weston.join("westonwrap.sh");
        if !is_file(&wrap) {
            return Err(format!(
                "westonwrap.sh not found at {}; declare `runtimes = [\"github.com/gizlet/runtime-westonpack\"]` in the app's gizlet.toml to use --desktop-gl",
                wrap.display()
            ));
        }
        Some((weston, wrap))
    } else {
        None
    };

    let mut mono_args = Vec::with_capacity(2 + cfg.args.len());
    if westonwrap.is_some() {
        let sdl_desktop = runner_root.join("bin/SdlDesktop.exe");
        if !is_file(&sdl_desktop) {
            return Err(format!(
                "SdlDesktop.exe not found at {} (required by --desktop-gl)",
                sdl_desktop.display()
            ));
        }
        mono_args.push(sdl_desktop.into_os_string());
    }
    mono_args.push(canon_entry.as_os_str().to_os_string());
    mono_args.extend(cfg.args.iter().cloned());

    let runner_lib = runner_root.join("lib");
    let ld_library_path = prepend_colon_path(&runner_lib, cfg.env.ld_library_path.as_deref());
    let loader = build_loader_invocation(
        runtime_1,
        Some(&ld_library_path),
        mono_bin,
        &mono_args,
        is_exec,
    )?;

    let mut env = Vec::new();
    push_common_env(&mut env, cfg, canon_dir, dirs, runtime_1, &loader, &is_dir);
    env.push((
        "GIZLET_RUNNER_ROOT".into(),
        runner_root.as_os_str().to_os_string(),
    ));
    // `runner_root/lib` holds only Mono/FNA native helpers (no libc/Mesa/SDL2/
    // Wayland libs); `gizlet-run` appends caller `LD_LIBRARY_PATH` after
    // `<rt1>/lib` (gizlet/os#280), and in `--desktop-gl` mode `westonwrap.sh`
    // isolates Weston with its own `WESTON_LD_PATH` while placing
    // `WRAPPED_LIBRARY_PATH` ahead of westonpack libs for the app.
    env.push(("LD_LIBRARY_PATH".into(), ld_library_path));

    if let Some((weston, wrap)) = westonwrap {
        if cfg.env.weston_disable_xwayland.is_none() {
            env.push(("WESTON_DISABLE_XWAYLAND".into(), OsString::from("1")));
        }
        env.push(("SDL_VIDEODRIVER".into(), OsString::from("wayland")));
        env.push((
            "SDL_VIDEO_GL_DRIVER".into(),
            weston
                .join("usr/lib/aarch64-linux-gnu/libGL.so.1")
                .into_os_string(),
        ));
        env.push((
            "SDL_VIDEO_EGL_DRIVER".into(),
            runtime_1.join("lib/libEGL.so.1").into_os_string(),
        ));
        env.push((
            "WRAPPED_LIBRARY_PATH".into(),
            prepend_colon_path(&runner_lib, cfg.env.wrapped_library_path.as_deref()),
        ));

        let mut args = Vec::with_capacity(6 + loader.args.len());
        args.push(wrap.into_os_string());
        args.push(OsString::from("drm"));
        args.push(OsString::from("gl"));
        args.push(OsString::from("kiosk"));
        args.push(OsString::from("system"));
        args.push(loader.program.into_os_string());
        args.extend(loader.args);
        Ok(LaunchSpec {
            program: PathBuf::from("/bin/sh"),
            args,
            env,
            current_dir: canon_dir.to_path_buf(),
        })
    } else {
        Ok(LaunchSpec {
            program: loader.program,
            args: loader.args,
            env,
            current_dir: canon_dir.to_path_buf(),
        })
    }
}

/// Plans the optional `gptokeyb2` companion child command targeting `mono-sgen`.
#[allow(clippy::too_many_arguments)]
pub fn plan_gptokeyb_launch<FE, FF, FD>(
    cfg: &RunConfig,
    canon_dir: &Path,
    canon_gptk: &Path,
    dirs: &WritableDirs,
    runtime_1: &Path,
    is_exec: FE,
    is_file: FF,
    is_dir: FD,
) -> Result<LaunchSpec, String>
where
    FE: Fn(&Path) -> bool,
    FF: Fn(&Path) -> bool,
    FD: Fn(&Path) -> bool,
{
    let gptokeyb = runtime_1.join("bin/gptokeyb2");
    if !is_exec(&gptokeyb) {
        return Err(format!(
            "Runtime 1 at {} lacks executable bin/gptokeyb2 (required by --gptk)",
            runtime_1.display()
        ));
    }

    // `bin/mono` is a symlink to `bin/mono-sgen`, so the running process comm is `mono-sgen`.
    let target_args = vec![
        OsString::from("mono-sgen"),
        OsString::from("-c"),
        canon_gptk.as_os_str().to_os_string(),
    ];
    let loader = build_loader_invocation(runtime_1, None, &gptokeyb, &target_args, is_exec)?;

    let mut env = Vec::new();
    push_common_env(&mut env, cfg, canon_dir, dirs, runtime_1, &loader, &is_dir);

    let interpose = runtime_1.join("lib/libinterpose.aarch64.so");
    if is_file(&interpose) {
        env.push((
            "LD_PRELOAD".into(),
            prepend_colon_path(&interpose, cfg.env.ld_preload.as_deref()),
        ));
    }

    Ok(LaunchSpec {
        program: loader.program,
        args: loader.args,
        env,
        current_dir: canon_dir.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn sample_dirs() -> WritableDirs {
        WritableDirs {
            save_root: PathBuf::from("/save"),
            home: PathBuf::from("/save/home"),
            tmp: PathBuf::from("/save/tmp"),
            cache: PathBuf::from("/save/cache"),
            mesa_cache: PathBuf::from("/save/cache/mesa"),
            config: PathBuf::from("/save/config"),
            data: PathBuf::from("/save/data"),
        }
    }

    fn env_lookup<'a>(spec: &'a LaunchSpec, key: &str) -> Option<&'a OsStr> {
        spec.env
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_os_str())
    }

    #[test]
    fn parses_equals_and_space_flags_before_and_after_dash() {
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/data/apps/demo",
                "--entry",
                "game/Game.exe",
                "--save",
                "/data/saves/demo",
                "--",
                "--gptk=controls.gptk",
                "--desktop-gl",
                "--windowed",
                "one argument",
                "--",
                "--user-flag",
            ]),
            EnvConfig::default(),
        )
        .unwrap();

        assert_eq!(cfg.dir, PathBuf::from("/data/apps/demo"));
        assert_eq!(cfg.entry, "game/Game.exe");
        assert_eq!(cfg.save, PathBuf::from("/data/saves/demo"));
        assert_eq!(cfg.gptk.as_deref(), Some("controls.gptk"));
        assert!(cfg.desktop_gl);
        assert_eq!(
            cfg.args,
            os(&["--windowed", "one argument", "--", "--user-flag"])
        );
    }

    #[test]
    fn parses_runner_options_before_dash_and_stops_at_second_dash() {
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=Game.exe",
                "--save=/save",
                "--gptk",
                "input/pad.gptk",
                "--desktop-gl",
                "--",
                "--",
                "--desktop-gl",
                "--gptk=forwarded.gptk",
            ]),
            EnvConfig::default(),
        )
        .unwrap();

        assert_eq!(cfg.gptk.as_deref(), Some("input/pad.gptk"));
        assert!(cfg.desktop_gl);
        assert_eq!(cfg.args, os(&["--desktop-gl", "--gptk=forwarded.gptk"]));

        let cfg2 = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=Game.exe",
                "--save=/save",
                "--",
                "--",
                "--desktop-gl",
            ]),
            EnvConfig::default(),
        )
        .unwrap();
        assert!(!cfg2.desktop_gl);
        assert_eq!(cfg2.args, os(&["--desktop-gl"]));
    }

    #[test]
    fn stops_consuming_runner_options_after_first_unknown_flag() {
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=Game.exe",
                "--save=/save",
                "--",
                "--fullscreen",
                "--gptk=not-runner.gptk",
                "--desktop-gl",
            ]),
            EnvConfig::default(),
        )
        .unwrap();

        assert_eq!(cfg.gptk, None);
        assert!(!cfg.desktop_gl);
        assert_eq!(
            cfg.args,
            os(&["--fullscreen", "--gptk=not-runner.gptk", "--desktop-gl"])
        );
    }

    #[test]
    fn env_fallbacks_work() {
        let mut map = HashMap::new();
        map.insert("GIZLET_PAYLOAD_ROOT".into(), "/run/gizlet/payload".into());
        map.insert("GIZLET_APP_DIR".into(), "/data/apps/demo".into());
        map.insert("GIZLET_SAVE_DIR".into(), "/data/saves/demo".into());
        map.insert("WESTON_DISABLE_XWAYLAND".into(), "".into());
        map.insert("LD_LIBRARY_PATH".into(), "".into());
        let env = env_config_from_map(&map);
        assert_eq!(env.weston_disable_xwayland, None);
        assert_eq!(env.ld_library_path, None);

        let cfg = parse_args(&os(&["run", "--entry=Game.exe"]), env).unwrap();
        assert_eq!(cfg.dir, PathBuf::from("/run/gizlet/payload"));
        assert_eq!(cfg.save, PathBuf::from("/data/saves/demo"));

        map.remove("GIZLET_PAYLOAD_ROOT");
        let cfg2 =
            parse_args(&os(&["run", "--entry=Game.exe"]), env_config_from_map(&map)).unwrap();
        assert_eq!(cfg2.dir, PathBuf::from("/data/apps/demo"));
    }

    #[test]
    fn rejects_invalid_subcommand_missing_or_unknown_flags() {
        let env = EnvConfig::default();
        assert!(parse_args(&[], env.clone()).is_err());
        assert!(parse_args(&os(&["--version"]), env.clone()).is_err());
        assert!(parse_args(&os(&["run", "--dir=/a", "--save=/s"]), env.clone()).is_err());
        assert!(parse_args(&os(&["run", "--entry=G.exe", "--save=/s"]), env.clone()).is_err());
        assert!(parse_args(&os(&["run", "--dir=/a", "--entry=G.exe"]), env.clone()).is_err());
        assert!(
            parse_args(
                &os(&["run", "--dir=", "--entry=G.exe", "--save=/s"]),
                env.clone()
            )
            .is_err()
        );
        assert!(
            parse_args(
                &os(&["run", "--dir=/a", "--entry=G.exe", "--save="]),
                env.clone()
            )
            .is_err()
        );
        assert!(parse_args(&os(&["run", "--dir"]), env.clone()).is_err());
        assert!(
            parse_args(
                &os(&["run", "--dir=/a", "--entry=G.exe", "--save=/s", "--gptk"]),
                env.clone()
            )
            .is_err()
        );
        assert!(
            parse_args(
                &os(&[
                    "run",
                    "--dir=/a",
                    "--entry=G.exe",
                    "--save=/s",
                    "--",
                    "--gptk",
                ]),
                env.clone()
            )
            .is_err()
        );
        assert!(
            parse_args(
                &os(&["run", "--dir=/a", "--entry=G.exe", "--save=/s", "--unknown"]),
                env
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_traversal_and_unsafe_relpaths() {
        for bad in [
            "",
            "/etc/passwd",
            "../escape.exe",
            "a/../b.exe",
            "./Game.exe",
            "a/./b.exe",
            "a//b.exe",
            "Game.exe/",
            "a\\b.exe",
            "C:Game.exe",
            "bad\0.exe",
        ] {
            assert!(validate_relpath("--entry", bad).is_err(), "{bad:?}");
            assert!(
                parse_args(
                    &os(&["run", "--dir=/a", &format!("--entry={bad}"), "--save=/s"]),
                    EnvConfig::default()
                )
                .is_err()
            );
            assert!(
                parse_args(
                    &os(&[
                        "run",
                        "--dir=/a",
                        "--entry=Game.exe",
                        "--save=/s",
                        "--",
                        &format!("--gptk={bad}"),
                    ]),
                    EnvConfig::default()
                )
                .is_err()
            );
        }
        assert_eq!(validate_relpath("--entry", "Game.exe").unwrap(), "Game.exe");
        assert_eq!(
            validate_relpath("--entry", "Stardew Valley.exe").unwrap(),
            "Stardew Valley.exe"
        );
        assert_eq!(
            validate_relpath("--gptk", "cfg/my pad.gptk").unwrap(),
            "cfg/my pad.gptk"
        );
    }

    #[test]
    fn parses_runtimes_json_with_escapes_and_multiple_entries() {
        let json = r#"[
            {"id":"io.gizlet.runtime-other","mount_names":["other.squashfs"],"path":"/mnt/other","extra":{"nested":[1,2.5,-3e2,true,false,null]}},
            {"id":"io.gizlet.runtime-westonpack","mount_names":["westonpack.squashfs"],"path":"/run/gizlet\/mnt/weston \"1\" \\ \u0061 \uD83D\uDE00"}
        ]"#;
        let path = parse_weston_root_from_json(json).unwrap().unwrap();
        assert_eq!(path, PathBuf::from("/run/gizlet/mnt/weston \"1\" \\ a 😀"));

        let by_mount = r#"[{"id":"io.example.custom","mount_names":["foo.squashfs","weston_0.3.squashfs"],"path":"/mnt/w"}]"#;
        assert_eq!(
            parse_weston_root_from_json(by_mount).unwrap(),
            Some(PathBuf::from("/mnt/w"))
        );

        let missing = r#"[{"id":"io.gizlet.runtime-other","mount_names":["other.squashfs"],"path":"/mnt/other"}]"#;
        assert_eq!(parse_weston_root_from_json(missing).unwrap(), None);

        let (fallback, warn) = resolve_weston_root(Some(missing));
        assert_eq!(fallback, PathBuf::from(DEFAULT_WESTON_ROOT));
        assert!(warn.is_none());

        let (fallback_bad, warn_bad) = resolve_weston_root(Some("{not valid"));
        assert_eq!(fallback_bad, PathBuf::from(DEFAULT_WESTON_ROOT));
        assert!(warn_bad.is_some());
    }

    #[test]
    fn prefers_westonpack_id_over_mount_name_match() {
        let json = r#"[
            {"id":"io.example.weston-alias","mount_names":["weston.squashfs"],"path":"/mnt/alias"},
            {"id":"io.gizlet.runtime-westonpack","mount_names":[],"path":"/mnt/official"}
        ]"#;
        assert_eq!(
            parse_weston_root_from_json(json).unwrap(),
            Some(PathBuf::from("/mnt/official"))
        );
    }

    #[test]
    fn resolves_mono_bin_from_runner_root_or_self_exe() {
        let (root, bin) = resolve_mono_bin(
            Some(Path::new("/mnt/mono")),
            Some(Path::new("/pkg/bin/launch")),
            |p| p == Path::new("/mnt/mono/bin/mono") || p == Path::new("/mnt/mono/bin/mono-sgen"),
        )
        .unwrap();
        assert_eq!(root, PathBuf::from("/mnt/mono"));
        assert_eq!(bin, PathBuf::from("/mnt/mono/bin/mono"));

        let (root2, bin2) = resolve_mono_bin(
            None,
            Some(Path::new("/mnt/mono/bin/launch")),
            |p| p == Path::new("/mnt/mono/bin/mono-sgen"),
        )
        .unwrap();
        assert_eq!(root2, PathBuf::from("/mnt/mono"));
        assert_eq!(bin2, PathBuf::from("/mnt/mono/bin/mono-sgen"));

        assert!(resolve_mono_bin(None, Some(Path::new("/pkg/bin/launch")), |_| false).is_err());
    }

    #[test]
    fn plans_default_mode_with_gizlet_run_and_ldso_fallback() {
        let dirs = sample_dirs();

        // 1. Default mode with gizlet-run and no prior LD_LIBRARY_PATH.
        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=Game.exe",
                "--save=/save",
                "--",
                "-windowed",
                "two words",
            ]),
            EnvConfig::default(),
        )
        .unwrap();
        assert!(!cfg.desktop_gl);
        let spec = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/Game.exe"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/mono"),
            Path::new("/mnt/mono/bin/mono"),
            None,
            |p| p == Path::new("/rt1/bin/gizlet-run"),
            |_| false,
            |_| false,
        )
        .unwrap();
        assert_eq!(spec.program, PathBuf::from("/rt1/bin/gizlet-run"));
        assert_eq!(
            spec.args,
            os(&["/mnt/mono/bin/mono", "/app/Game.exe", "-windowed", "two words"])
        );
        assert_eq!(
            env_lookup(&spec, "LD_LIBRARY_PATH"),
            Some(OsStr::new("/mnt/mono/lib"))
        );
        assert_eq!(
            env_lookup(&spec, "GIZLET_RUNTIME_1"),
            Some(OsStr::new("/rt1"))
        );
        assert_eq!(env_lookup(&spec, "HOME"), Some(OsStr::new("/save/home")));
        assert_eq!(env_lookup(&spec, "TMPDIR"), Some(OsStr::new("/save/tmp")));
        assert_eq!(
            env_lookup(&spec, "XDG_CACHE_HOME"),
            Some(OsStr::new("/save/cache"))
        );
        assert_eq!(
            env_lookup(&spec, "XDG_CONFIG_HOME"),
            Some(OsStr::new("/save/config"))
        );
        assert_eq!(
            env_lookup(&spec, "XDG_DATA_HOME"),
            Some(OsStr::new("/save/data"))
        );
        assert_eq!(
            env_lookup(&spec, "MESA_SHADER_CACHE_DIR"),
            Some(OsStr::new("/save/cache/mesa"))
        );
        assert_eq!(
            env_lookup(&spec, "GIZLET_SAVE_DIR"),
            Some(OsStr::new("/save"))
        );
        assert_eq!(env_lookup(&spec, "SDL_VIDEODRIVER"), None);
        assert_eq!(env_lookup(&spec, "WRAPPED_LIBRARY_PATH"), None);
        assert_eq!(env_lookup(&spec, "LD_PRELOAD"), None);

        // 2. Default mode with ld.so fallback and existing LD_LIBRARY_PATH.
        let env_ld = EnvConfig {
            ld_library_path: Some(OsString::from("/app/native:/extra/lib")),
            ..EnvConfig::default()
        };
        let cfg_ld = parse_args(
            &os(&["run", "--dir=/app", "--entry=Game.exe", "--save=/save"]),
            env_ld,
        )
        .unwrap();
        let spec_ld = plan_engine_launch(
            &cfg_ld,
            Path::new("/app"),
            Path::new("/app/Game.exe"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/mono"),
            Path::new("/mnt/mono/bin/mono"),
            None,
            |p| p == Path::new("/rt1/lib/ld-linux-aarch64.so.1"),
            |_| false,
            |p| p == Path::new("/rt1/lib/ossl-modules"),
        )
        .unwrap();
        assert_eq!(
            spec_ld.program,
            PathBuf::from("/rt1/lib/ld-linux-aarch64.so.1")
        );
        assert_eq!(
            spec_ld.args,
            os(&[
                "--library-path",
                "/rt1/lib:/mnt/mono/lib:/app/native:/extra/lib",
                "/mnt/mono/bin/mono",
                "/app/Game.exe",
            ])
        );
        assert_eq!(
            env_lookup(&spec_ld, "LD_LIBRARY_PATH"),
            Some(OsStr::new("/mnt/mono/lib:/app/native:/extra/lib"))
        );
        assert_eq!(
            env_lookup(&spec_ld, "OPENSSL_MODULES"),
            Some(OsStr::new("/rt1/lib/ossl-modules"))
        );

        // 3. ld.so fallback without existing LD_LIBRARY_PATH omits trailing colon.
        let spec_ld_empty = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/Game.exe"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/mono"),
            Path::new("/mnt/mono/bin/mono"),
            None,
            |p| p == Path::new("/rt1/lib/ld-linux-aarch64.so.1"),
            |_| false,
            |_| false,
        )
        .unwrap();
        assert_eq!(
            spec_ld_empty.args,
            os(&[
                "--library-path",
                "/rt1/lib:/mnt/mono/lib",
                "/mnt/mono/bin/mono",
                "/app/Game.exe",
                "-windowed",
                "two words",
            ])
        );
    }

    #[test]
    fn plans_desktop_gl_mode_and_validates_dependencies() {
        let dirs = sample_dirs();
        let mut env = EnvConfig {
            ld_library_path: Some(OsString::from("/extra/ld")),
            wrapped_library_path: Some(OsString::from("/extra/wrapped")),
            ..EnvConfig::default()
        };

        let cfg = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=Game.exe",
                "--save=/save",
                "--",
                "--desktop-gl",
                "one argument",
            ]),
            env.clone(),
        )
        .unwrap();
        assert!(cfg.desktop_gl);

        let spec = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/Game.exe"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/mono"),
            Path::new("/mnt/mono/bin/mono"),
            Some(Path::new("/mnt/weston")),
            |p| p == Path::new("/rt1/bin/gizlet-run"),
            |p| {
                p == Path::new("/mnt/weston/westonwrap.sh")
                    || p == Path::new("/mnt/mono/bin/SdlDesktop.exe")
            },
            |_| false,
        )
        .unwrap();
        assert_eq!(spec.program, PathBuf::from("/bin/sh"));
        assert_eq!(
            spec.args,
            os(&[
                "/mnt/weston/westonwrap.sh",
                "drm",
                "gl",
                "kiosk",
                "system",
                "/rt1/bin/gizlet-run",
                "/mnt/mono/bin/mono",
                "/mnt/mono/bin/SdlDesktop.exe",
                "/app/Game.exe",
                "one argument",
            ])
        );
        assert_eq!(
            env_lookup(&spec, "WESTON_DISABLE_XWAYLAND"),
            Some(OsStr::new("1"))
        );
        assert_eq!(
            env_lookup(&spec, "SDL_VIDEODRIVER"),
            Some(OsStr::new("wayland"))
        );
        assert_eq!(
            env_lookup(&spec, "SDL_VIDEO_GL_DRIVER"),
            Some(OsStr::new("/mnt/weston/usr/lib/aarch64-linux-gnu/libGL.so.1"))
        );
        assert_eq!(
            env_lookup(&spec, "SDL_VIDEO_EGL_DRIVER"),
            Some(OsStr::new("/rt1/lib/libEGL.so.1"))
        );
        assert_eq!(
            env_lookup(&spec, "WRAPPED_LIBRARY_PATH"),
            Some(OsStr::new("/mnt/mono/lib:/extra/wrapped"))
        );
        assert_eq!(
            env_lookup(&spec, "LD_LIBRARY_PATH"),
            Some(OsStr::new("/mnt/mono/lib:/extra/ld"))
        );
        assert_eq!(env_lookup(&spec, "LD_PRELOAD"), None);

        // Explicit WESTON_DISABLE_XWAYLAND=0 is preserved (not overridden).
        env.weston_disable_xwayland = Some(OsString::from("0"));
        let cfg_keep = parse_args(
            &os(&[
                "run",
                "--dir=/app",
                "--entry=Game.exe",
                "--save=/save",
                "--desktop-gl",
            ]),
            env,
        )
        .unwrap();
        let spec_keep = plan_engine_launch(
            &cfg_keep,
            Path::new("/app"),
            Path::new("/app/Game.exe"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/mono"),
            Path::new("/mnt/mono/bin/mono"),
            Some(Path::new("/mnt/weston")),
            |p| p == Path::new("/rt1/bin/gizlet-run"),
            |p| {
                p == Path::new("/mnt/weston/westonwrap.sh")
                    || p == Path::new("/mnt/mono/bin/SdlDesktop.exe")
            },
            |_| false,
        )
        .unwrap();
        assert_eq!(env_lookup(&spec_keep, "WESTON_DISABLE_XWAYLAND"), None);

        // Missing westonwrap.sh instructs caller to declare runtime-westonpack.
        let err_weston = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/Game.exe"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/mono"),
            Path::new("/mnt/mono/bin/mono"),
            Some(Path::new("/mnt/weston")),
            |p| p == Path::new("/rt1/bin/gizlet-run"),
            |p| p == Path::new("/mnt/mono/bin/SdlDesktop.exe"),
            |_| false,
        )
        .unwrap_err();
        assert!(err_weston.contains("westonwrap.sh"), "{err_weston}");
        assert!(
            err_weston.contains(r#"runtimes = ["github.com/gizlet/runtime-westonpack"]"#),
            "{err_weston}"
        );

        // Missing SdlDesktop.exe is rejected.
        let err_sdl = plan_engine_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/Game.exe"),
            &dirs,
            Path::new("/rt1"),
            Path::new("/mnt/mono"),
            Path::new("/mnt/mono/bin/mono"),
            Some(Path::new("/mnt/weston")),
            |p| p == Path::new("/rt1/bin/gizlet-run"),
            |p| p == Path::new("/mnt/weston/westonwrap.sh"),
            |_| false,
        )
        .unwrap_err();
        assert!(err_sdl.contains("SdlDesktop.exe"), "{err_sdl}");
    }

    #[test]
    fn plans_gptokeyb_targeting_mono_sgen_with_interpose_preload() {
        let dirs = sample_dirs();
        let env = EnvConfig {
            ld_preload: Some(OsString::from("/other/preload.so")),
            ..EnvConfig::default()
        };
        let cfg = parse_args(
            &os(&["run", "--dir=/app", "--entry=Game.exe", "--save=/save"]),
            env,
        )
        .unwrap();

        let spec = plan_gptokeyb_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/controls.gptk"),
            &dirs,
            Path::new("/rt1"),
            |p| {
                p == Path::new("/rt1/bin/gptokeyb2")
                    || p == Path::new("/rt1/lib/ld-linux-aarch64.so.1")
            },
            |p| p == Path::new("/rt1/lib/libinterpose.aarch64.so"),
            |_| false,
        )
        .unwrap();

        assert_eq!(
            spec.program,
            PathBuf::from("/rt1/lib/ld-linux-aarch64.so.1")
        );
        assert_eq!(
            spec.args,
            os(&[
                "--library-path",
                "/rt1/lib",
                "/rt1/bin/gptokeyb2",
                "mono-sgen",
                "-c",
                "/app/controls.gptk",
            ])
        );
        assert_eq!(
            env_lookup(&spec, "LD_PRELOAD"),
            Some(OsStr::new(
                "/rt1/lib/libinterpose.aarch64.so:/other/preload.so"
            ))
        );

        let err = plan_gptokeyb_launch(
            &cfg,
            Path::new("/app"),
            Path::new("/app/controls.gptk"),
            &dirs,
            Path::new("/rt1"),
            |_| false,
            |_| false,
            |_| false,
        )
        .unwrap_err();
        assert!(err.contains("gptokeyb2"), "{err}");
    }

    #[test]
    fn resolves_runtime1_and_deduplicates_leading_path_entry() {
        assert_eq!(
            resolve_runtime_1(Some(Path::new("/custom/rt1")), |_| false),
            PathBuf::from("/custom/rt1")
        );
        assert_eq!(
            resolve_runtime_1(None, |p| {
                p == Path::new("/run/gizlet-ota-runtime/bin/gizlet-run")
            }),
            PathBuf::from("/run/gizlet-ota-runtime")
        );
        assert_eq!(
            resolve_runtime_1(None, |p| {
                p == Path::new("/data/device/runtime/1-current/lib/ld-linux-aarch64.so.1")
            }),
            PathBuf::from("/data/device/runtime/1-current")
        );
        assert_eq!(
            prepend_colon_path(Path::new("/a/lib"), Some(OsStr::new("/a/lib:/b/lib"))),
            OsString::from("/a/lib:/b/lib")
        );
        assert_eq!(
            prepend_colon_path(Path::new("/a/lib"), Some(OsStr::new("/a/lib"))),
            OsString::from("/a/lib")
        );
        assert_eq!(
            prepend_colon_path(Path::new("/a/lib"), Some(OsStr::new("/a/lib2:/b/lib"))),
            OsString::from("/a/lib:/a/lib2:/b/lib")
        );
    }
}
