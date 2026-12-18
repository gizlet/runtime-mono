"""Reusable Bazel rules for Gizlet OS Schema 3 engine runtimes (Debian forky + Runtime 1 ABI)."""

load("@gizlet_os//devops/bazel/krun:defs.bzl", "KRUN_ATTRS", "krun_action")

_DEFAULT_EPOCH = "1795325029"
_DEFAULT_ENV = {"LC_ALL": "C", "SOURCE_DATE_EPOCH": _DEFAULT_EPOCH, "TZ": "UTC"}
_MUSL_TRIPLE = "aarch64-unknown-linux-musl"

def _package_path(ctx, out):
    prefix = ctx.bin_dir.path + "/" + ctx.label.package + "/" if ctx.label.package else ctx.bin_dir.path + "/"
    return out.path.removeprefix(prefix)

def _quote(value):
    return "'" + value.replace("'", "'\\''") + "'"

def _guest_path(short_path):
    return "/in/" + ("external/" + short_path[3:] if short_path.startswith("../") else short_path)

def _rust_runner_binary_impl(ctx):
    toolchain = ctx.toolchains["@rules_rust//rust:toolchain_type"]
    out = ctx.actions.declare_file(ctx.attr.name)

    marker = "/lib/rustlib/%s/" % _MUSL_TRIPLE
    std_roots = [f.path.split(marker)[0] for f in ctx.files.target_std if marker in f.path]
    if not std_roots:
        fail("target_std has no %s library" % _MUSL_TRIPLE)

    script = ctx.actions.declare_file(ctx.attr.name + ".cargo.sh")
    ctx.actions.write(
        script,
        """\
#!/bin/sh
set -eu
EXECROOT=$PWD
scratch=$(mktemp -d "${{TMPDIR:-/tmp}}/mono-launch-cargo.XXXXXX")
trap 'rm -rf "$scratch"' EXIT
export CARGO_HOME="$scratch/home"
export CARGO_TARGET_DIR="$scratch/target"
export RUSTC="$EXECROOT/{rustc}"
export RUSTDOC=/nonexistent
export CARGO_INCREMENTAL=0

mkdir -p "$scratch/sysroot/lib/rustlib"
for dir in "$EXECROOT/{sysroot}"/lib/rustlib/*; do
    ln -s "$dir" "$scratch/sysroot/lib/rustlib/"
done
ln -s "$EXECROOT/{std_root}/lib/rustlib/{triple}" "$scratch/sysroot/lib/rustlib/{triple}"

export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$EXECROOT/{linker}"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="--sysroot=$scratch/sysroot -C linker-flavor=ld.lld -C link-self-contained=yes --remap-path-prefix=$scratch/src=. --remap-path-prefix=$EXECROOT=."

mkdir -p "$scratch/src"
cp "$EXECROOT/{manifest}" "$scratch/src/Cargo.toml"
cp "$EXECROOT/{lock}" "$scratch/src/Cargo.lock"
chmod u+w "$scratch/src/Cargo.lock"
ln -s "$EXECROOT/src" "$scratch/src/src"

cd "$scratch/src"
"$EXECROOT/{cargo}" build --locked --offline --release --quiet --bin launch --target {triple}
cp "$CARGO_TARGET_DIR/{triple}/release/launch" "$EXECROOT/{out}"
""".format(
            rustc = toolchain.rustc.path,
            cargo = toolchain.cargo.path,
            linker = toolchain.linker.path,
            sysroot = toolchain.sysroot,
            std_root = std_roots[0],
            triple = _MUSL_TRIPLE,
            manifest = ctx.file.manifest.path,
            lock = ctx.file.lock.path,
            out = out.path,
        ),
        is_executable = True,
    )
    ctx.actions.run(
        executable = script,
        inputs = depset(
            [ctx.file.manifest, ctx.file.lock, toolchain.linker] + ctx.files.srcs + ctx.files.target_std,
            transitive = [toolchain.all_files],
        ),
        outputs = [out],
        mnemonic = "CargoMusl",
        progress_message = "Building static aarch64-unknown-linux-musl %s binary" % ctx.attr.name,
        env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
    )
    return [DefaultInfo(files = depset([out]), executable = out)]

rust_runner_binary = rule(
    implementation = _rust_runner_binary_impl,
    attrs = {
        "manifest": attr.label(mandatory = True, allow_single_file = ["Cargo.toml"]),
        "lock": attr.label(mandatory = True, allow_single_file = ["Cargo.lock"]),
        "srcs": attr.label_list(mandatory = True, allow_files = True),
        "target_std": attr.label(mandatory = True, allow_files = True),
    },
    toolchains = ["@rules_rust//rust:toolchain_type"],
    executable = True,
    doc = "Cross-compiles the static aarch64-unknown-linux-musl launch runner using rules_rust.",
)

def _forky_sysroot_impl(ctx):
    out = ctx.outputs.out
    inputs = {ctx.file._script: "build_sysroot.sh"}
    for deb in ctx.files.debs:
        inputs[deb] = "debs/" + deb.basename
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = inputs,
        outputs = [out],
        command = ["/bin/sh", "/in/build_sysroot.sh", _package_path(ctx, out), ctx.attr.suite],
        env = _DEFAULT_ENV,
        cpus = ctx.attr.cpus,
        mem = ctx.attr.mem,
        mnemonic = "ForkySysroot",
        progress_message = "Building Debian %s arm64 sysroot %%{output}" % ctx.attr.suite,
    )
    return [DefaultInfo(files = depset([out]))]

forky_sysroot = rule(
    implementation = _forky_sysroot_impl,
    doc = "Builds a reproducible Debian arm64 compile sysroot SquashFS using mmdebstrap inside the bookworm build VM.",
    attrs = KRUN_ATTRS | {
        "cpus": attr.int(default = 4),
        "debs": attr.label(mandatory = True, allow_files = [".deb"]),
        "mem": attr.int(default = 4096),
        "out": attr.output(mandatory = True),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "suite": attr.string(default = "forky"),
        "_script": attr.label(default = Label("//bazel:build_sysroot.sh"), allow_single_file = True),
    },
)

def _sdl2_sysroot_impl(ctx):
    dev_tar = ctx.outputs.dev_tar
    shared_lib = ctx.outputs.shared_lib
    copyright_file = ctx.outputs.copyright_out
    archive = ctx.file.archive
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = {
            ctx.file._script: "build_sdl2.sh",
            archive: archive.basename,
        },
        outputs = [dev_tar, shared_lib, copyright_file],
        command = [
            "/bin/sh",
            "/in/build_sdl2.sh",
            archive.basename,
            _package_path(ctx, dev_tar),
            _package_path(ctx, shared_lib),
            _package_path(ctx, copyright_file),
        ],
        env = _DEFAULT_ENV,
        cpus = ctx.attr.cpus,
        mem = ctx.attr.mem,
        mnemonic = "SDL2Sysroot",
        progress_message = "Building Runtime 1-compatible SDL2 2.32.10 sysroot",
    )
    return [
        DefaultInfo(files = depset([dev_tar, shared_lib, copyright_file])),
        OutputGroupInfo(
            dev = depset([dev_tar]),
            lib = depset([shared_lib]),
            copyright = depset([copyright_file]),
        ),
    ]

sdl2_sysroot = rule(
    implementation = _sdl2_sysroot_impl,
    doc = "Builds SDL2 2.32.10 inside the forky sysroot matching Gizlet OS Runtime 1 options (KMSDRM/GLES/Wayland/ALSA/udev).",
    attrs = KRUN_ATTRS | {
        "archive": attr.label(mandatory = True, allow_single_file = True),
        "copyright_out": attr.output(mandatory = True),
        "cpus": attr.int(default = 4),
        "dev_tar": attr.output(mandatory = True),
        "mem": attr.int(default = 4096),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "shared_lib": attr.output(mandatory = True),
        "_script": attr.label(default = Label("//bazel:build_sdl2.sh"), allow_single_file = True),
    },
)

def _engine_build_impl(ctx):
    out = ctx.outputs.out
    inputs = {ctx.file.script: "build.sh"}
    for label, guest_name in ctx.attr.inputs.items():
        files = label.files.to_list()
        if len(files) != 1:
            fail("%s must provide exactly one file for %s" % (label.label, guest_name))
        inputs[files[0]] = guest_name
    for deb in ctx.files.debs:
        inputs[deb] = "debs/" + deb.basename
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = inputs,
        outputs = [out],
        command = ["/bin/sh", "/in/build.sh", _package_path(ctx, out)],
        env = _DEFAULT_ENV | ctx.attr.env,
        cpus = ctx.attr.cpus,
        mem = ctx.attr.mem,
        mnemonic = ctx.attr.mnemonic,
        progress_message = "Building engine payload %{output} in forky arm64 sysroot",
    )
    return [DefaultInfo(files = depset([out]))]

engine_build = rule(
    implementation = _engine_build_impl,
    doc = "Compiles an engine runtime binary/payload inside the Debian forky arm64 sysroot.",
    attrs = KRUN_ATTRS | {
        "cpus": attr.int(default = 4),
        "debs": attr.label(allow_files = [".deb"]),
        "env": attr.string_dict(),
        "inputs": attr.label_keyed_string_dict(allow_files = True),
        "mem": attr.int(default = 4096),
        "mnemonic": attr.string(default = "EngineBuild"),
        "out": attr.output(mandatory = True),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "script": attr.label(mandatory = True, allow_single_file = True),
    },
)

def _engine_runtime_sqfs_impl(ctx):
    out = ctx.outputs.out
    inputs = {
        ctx.file.script: "package.sh",
        ctx.file.payload: "payload.tar.gz",
        ctx.file.desktop_launcher: "SdlDesktop.cs",
    }
    for deb in ctx.files.debs:
        inputs[deb] = "debs/" + deb.basename
    for label, guest_name in ctx.attr.notices.items():
        files = label.files.to_list()
        if len(files) != 1:
            fail("%s must provide exactly one file for notice %s" % (label.label, guest_name))
        inputs[files[0]] = "notices/" + guest_name
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = inputs,
        outputs = [out],
        command = ["/bin/sh", "/in/package.sh", _package_path(ctx, out)],
        env = _DEFAULT_ENV,
        cpus = ctx.attr.cpus,
        mem = ctx.attr.mem,
        mnemonic = "EngineRuntimeSqfs",
        progress_message = "Packaging %{output} and verifying zero duplicate Runtime 1 libraries",
    )
    return [DefaultInfo(files = depset([out]))]

engine_runtime_sqfs = rule(
    implementation = _engine_runtime_sqfs_impl,
    doc = "Packs the compiled engine runtime into runtime.sqfs without libc6/Mesa/ALSA/SDL2.",
    attrs = KRUN_ATTRS | {
        "cpus": attr.int(default = 4),
        "debs": attr.label(allow_files = [".deb"]),
        "mem": attr.int(default = 4096),
        "notices": attr.label_keyed_string_dict(allow_files = True),
        "out": attr.output(mandatory = True),
        "desktop_launcher": attr.label(mandatory = True, allow_single_file = [".cs"]),
        "payload": attr.label(mandatory = True, allow_single_file = True),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "script": attr.label(mandatory = True, allow_single_file = True),
    },
)

def _runtime1_fixture_impl(ctx):
    out = ctx.outputs.out
    inputs = {
        ctx.file._script: "build_runtime1_fixture.sh",
        ctx.file.sdl2: "libSDL2-2.0.so.0",
    }
    for deb in ctx.files.debs:
        inputs[deb] = "debs/" + deb.basename
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = inputs,
        outputs = [out],
        command = ["/bin/sh", "/in/build_runtime1_fixture.sh", _package_path(ctx, out)],
        env = _DEFAULT_ENV,
        cpus = 2,
        mem = 2048,
        mnemonic = "Runtime1Fixture",
        progress_message = "Assembling Runtime 1 test fixture %{output}",
    )
    return [DefaultInfo(files = depset([out]))]

runtime1_fixture = rule(
    implementation = _runtime1_fixture_impl,
    doc = "Builds a Runtime 1 fixture tarball from locked forky Runtime 1 debs and SDL2 2.32.10 for smoke testing.",
    attrs = KRUN_ATTRS | {
        "debs": attr.label(mandatory = True, allow_files = [".deb"]),
        "out": attr.output(mandatory = True),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "sdl2": attr.label(mandatory = True, allow_single_file = True),
        "_script": attr.label(default = Label("//bazel:build_runtime1_fixture.sh"), allow_single_file = True),
    },
)

def _krun_vm_test_impl(ctx):
    files = [ctx.file.src] + ctx.files.data
    paths = {f.short_path: _guest_path(f.short_path) for f in files}
    targets = [ctx.attr.src] + ctx.attr.data
    args = []
    for arg in ctx.attr.guest_args:
        expanded = ctx.expand_location(arg, targets)
        args.append(paths.get(expanded, expanded))
    interpreter = ["python3", "-I"] if ctx.file.src.extension == "py" else ["bash"]
    run = ctx.actions.declare_file(ctx.label.name + ".krun-run")
    env = _DEFAULT_ENV | ctx.attr.env | {"TEST_TMPDIR": "/tmp"}
    run_lines = (
        ["set -u", "export PATH=/usr/sbin:/usr/bin:/sbin:/bin"] +
        ["export %s=%s" % (name, _quote(value)) for name, value in sorted(env.items())] +
        [
            'if { [ "${KRUN_BACKEND:-}" = namespace ] || { /bin/mount -t tmpfs -o mode=1777,size=85% tmpfs /tmp && /bin/mount -t virtiofs out /out; }; } && cd /tmp; then',
            "    " + " ".join([_quote(arg) for arg in (interpreter + [paths[ctx.file.src.short_path]] + args)]),
            "    status=$?",
            "else",
            "    status=125",
            "fi",
            "echo $status > /in/.krun-status",
            "exit $status",
            "",
        ]
    )
    ctx.actions.write(run, "\n".join(run_lines))
    manifest = ctx.actions.declare_file(ctx.label.name + ".krun-inputs")
    entries = [(run, ".krun-run")] + [(f, paths[f.short_path][len("/in/"):]) for f in files]
    ctx.actions.write(manifest, "".join(["%s\t%s\n" % (f.short_path, dest) for f, dest in entries]))
    entry = ["/bin/sh", "-c", "{ [ -e /in/.krun-run ] || /bin/mount -t virtiofs in /in; } && exec /bin/sh /in/.krun-run"]
    launcher = ctx.actions.declare_file(ctx.label.name)
    ctx.actions.write(launcher, "\n".join([
        "#!/bin/sh",
        "exec " + " ".join([_quote(arg) for arg in [
            ctx.executable._krun_vm.short_path,
            "--krunfw",
            ctx.file._krunfw.short_path,
            "--root-disk",
            ctx.file.root.short_path,
            "--cpus",
            str(ctx.attr.cpus),
            "--mem",
            str(ctx.attr.mem),
            "--inputs",
            manifest.short_path,
        ]]) + ' --outputs "$TEST_TMPDIR" -- ' + " ".join([_quote(arg) for arg in entry]),
        "",
    ]), is_executable = True)
    runfiles = ctx.runfiles(files = files + [run, manifest, ctx.file.root, ctx.file._krunfw]).merge(
        ctx.attr._krun_vm[DefaultInfo].default_runfiles,
    )
    return [
        DefaultInfo(executable = launcher, runfiles = runfiles),
        testing.ExecutionInfo({"no-remote": "1", "no-sandbox": "1"}),
    ]

krun_vm_test = rule(
    implementation = _krun_vm_test_impl,
    doc = "Runs a test script inside the specified krun root disk (macOS libkrun or Linux namespaces).",
    attrs = KRUN_ATTRS | {
        "cpus": attr.int(default = 4),
        "data": attr.label_list(allow_files = True),
        "env": attr.string_dict(),
        "guest_args": attr.string_list(),
        "mem": attr.int(default = 4096),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "src": attr.label(mandatory = True, allow_single_file = [".py", ".sh"]),
    },
    test = True,
)
