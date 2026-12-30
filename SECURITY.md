# Security boundary

Use trusted programs in an isolated build environment. This experimental
translator does not provide process isolation. Treat the compiler, llvm-dis, llvm-link,
rustc and resulting executables as separate processes requiring their own
resource and permission limits. Do not compile untrusted submissions on a
machine with credentials or privileged filesystem access. Use a trusted PATH.

The `verify` command invokes rustc and runs an executable in a temporary directory. It requires trusted input and a trusted compiler.

The CLI accepts up to 128 input modules with a combined limit of 8 MiB
and at most 8 MiB of decoded assembly.
The emitter caps source at 32 MiB. The runtime limits live guest data to
16 MiB, live allocations to 65,536 and call depth to 64. Initialization
tracking, registers, metadata, generated source, subprocesses and the host
allocator consume additional memory. Fuel counts lowered instructions per
block and charges bulk operations by byte. It is not a wall-clock or RSS limit.
Compilation and bitcode decoding are outside the fuel budget.

The runtime checks guest offsets and rejects reads from uninitialized bytes.
It uses allocation IDs, never host addresses. IDs encode locations and are
not capabilities. A function receiving arbitrary integer bits may refer to
other guest data. Do not mix secrets and untrusted code in one invocation.
The public IR data types are for compiler development. Always use parser::parse
before evaluation or emission. Manually constructed IR bypasses validation.

Generated source retains exported names and constants from the input,
including byte strings and entire read-only tables.
Debug paths and raw module metadata are omitted. Review generated code and
diagnostics before publishing. Never put secrets in fixtures or issue reports.
Please report security concerns privately to the maintainer using a minimal,
sanitized reproducer.

## Generated libraries and C consumers

Ordinary calls use fresh state. Explicit instances retain guest globals
and heap across calls. Do not reuse an instance across trust boundaries.
A guest trap closes it. Release the session token even after a trap.
Session and staging handles are thread-local identifiers, not secrets.
Each thread may retain one session and a separate 16 MiB staging buffer
in addition to active calls and runtime overhead. Bound host thread counts
and total process memory independently.

The generated C package requires trusted Rust, Python and binutils tools.
Keep the package directory and build inputs under trusted control.
Host arrays passed to the C copy helpers must be accessible for their
declared lengths. Staging checks cannot validate a native pointer or
its extent. The checked calls report guest errors. Direct calls built
with `--native` abort the host process on any guest error. No in-process
API contains host allocation failures or process termination.

## Direct child deadlines

LLVM disassembly and linking each have 60 seconds for stdout collection and
exit together. Verification allows 180 seconds for rustc and 30 seconds for
the resulting executable. Only the executable starts with a cleared environment.
Compiler tools need access to the configured toolchain environment. The CLI
kills and waits for the direct child on timeout. These controls do not bound
process startup, filesystem latency, process trees, CPU time or resident memory.
They do not restrict filesystem or network access. Use OS isolation separately.

## Experimental Linux runner

On a compatible x86-64 Linux host with a merged userland, Bubblewrap,
util-linux and GNU coreutils, build a trusted release CLI first. Run
`bash scripts/isolated-run.sh examples/triangular.ll triangular 100`.
The wrapper accepts only the interpreter path for one regular assembly
file. It mounts the CLI, input and system library trees read-only, requests
fresh namespaces including network and PID, clears the guest environment,
and drops capabilities. The limits are 512 MiB of address space, 10 CPU
seconds, 15 seconds of elapsed time with a two-second kill grace period,
64 file descriptors and one million fuel units. Keep the CLI path, PATH,
input location and installed system libraries under trusted control.

The development host denied network namespace setup. The launcher returned
failure without executing outside the namespace. Do not weaken the namespace
policy to bypass this failure. Positive execution needs validation on a
compatible host. This optional wrapper does not cover bitcode, compilation,
generated libraries or the verify command. It has no independent isolation
review. Continue to use trusted inputs.

### Container runner on CI

The hosted runner also refused Bubblewrap loopback setup. The Linux CI
check therefore uses `bash scripts/container-run.sh MODULE.ll FUNCTION`
with a trusted local Docker daemon on x86-64 Ubuntu. This is an explicit
alternative launcher. Neither launcher retries a failed run outside its
isolation boundary. Docker access is privileged. Never expose its socket
or credentials to the guest.

The local image contains only the trusted remelt binary and four runtime
libraries. A read-only mount supplies a bounded input snapshot. The container
runs as UID and GID 65534 with no added capabilities, no new privileges,
no external network, read-only root, eight processes, 512 MiB of memory,
ten CPU seconds and a 20-second client timeout. The wrapper removes its
container and temporary image on exit. A trusted daemon and functioning
kernel resource controllers are prerequisites. The CI job checks the actual
answer and two rejected requests. This is not an independent isolation audit.

### Compilation and differential execution in a container

On a trusted x86-64 Ubuntu 24.04 host with a local Docker daemon, a
merged userland, GCC, mold, Clang and LLVM 19 and a rustc sysroot,
build the release binary first. Use one of the following commands.

```sh
bash scripts/container-compile.sh check module.ll
bash scripts/container-compile.sh emit module.c > generated.rs
bash scripts/container-compile.sh verify examples/throw.cpp recover 4294967253
bash scripts/container-compile.sh run module.bc main
bash scripts/container-compile.sh verify examples/triangular.ll triangular 100
bash scripts/container-compile.sh verify-c examples/triangular.ll triangular 100
```

The launcher accepts one regular file up to 8 MiB. C and C++17
(`.cc`, `.cpp`, `.cxx`) are compiled inside the same offline container
at -O1, with no project headers mounted. The compiler emits LLVM IR.
No native C++ executable is linked. The [example](examples/throw.cpp)
uses a C-linkage entry point and a guest [exception](docs/exceptions.md).
Keep unsupported standard library calls and other dependencies out of
the input. The verify path runs the interpreter
and checks optimized generated Rust with rustc and mold inside the same
container. Treat all output, including diagnostics and emitted code, as
untrusted. A successful concrete comparison applies to the supplied
arguments. Review generated artifacts before storing or running them.

The `verify-c` mode also needs Python 3, GNU binutils and the C toolchain.
It accepts one eligible scalar export with integer arguments and an
integer or void result. The generated package builder, archive linker
and C application all run in the container. The harness compares one
unoptimized interpreter result with the checked, fresh-session and direct
optimized calls. It prints only a matching unsigned integer, or zero for
void. Errors, including any trap, fail the check. No archive or consumer
executable is copied back. The trusted helper is installed in the temporary
image. It needs no additional host bind mount.

The container has no network connection to the host or other services.
It runs as an unprivileged numeric user with no capabilities, a read-only
root, a 512 MiB scratch filesystem and a 3 GiB memory limit. It has two
CPUs of quota, up to 128 tasks and a 240-second client deadline. The
launcher mounts system compiler directories and the Rust library tree
read-only. Those directories must contain no secrets. The host kernel,
daemon, compiler toolchain and filesystem configuration remain trusted.
Use a dedicated disposable worker for untrusted workloads. The smaller
interpreter-only image reduces the visible toolchain surface when
compilation is unnecessary. Neither path has an independent isolation audit.

The Linux isolation workflow exercises both Docker launchers. It checks
the interpreter result and rejection cases, verifies C and bitcode input,
and compiles emitted Rust with unsafe code forbidden. That last compile
runs on the CI host with a fixed trusted fixture. The separate
`verify-c` checks exercise C source and bitcode and reject missing
functions, excess arguments and oversized integer inputs. The launchers
do not cover linked modules, arbitrary C consumers or custom build scripts. The client deadline applies to `docker run`.
Image preparation, snapshot creation and cleanup occur outside it.
