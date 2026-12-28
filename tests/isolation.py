# SPDX-License-Identifier: MIT OR Apache-2.0
"""Guards for the test and bench scripts that create, move or delete files.

Those scripts hand a HOME to panpak and to the applications they start. Every
file they create or delete MUST stay inside their own work directory:

- `require_isolated_home(home, work)`: the script stops unless `home` is inside
  `work`, `home` is not the real home of the user (from the password database,
  not from $HOME) and `work` is neither the real home nor a directory that
  contains it. Only this check can be skipped, on purpose, with the environment
  variable PANPAK_ALLOW_REAL_HOME=1 (a warning is printed).
- `remove_owned`: `safe_rmtree` of a runtime folder, repeated until it is gone.
- `safe_rmtree` and `safe_unlink`: delete only inside the work directory, or a
  runtime directory made by `owned_mkdtemp`. There is no way to turn this off.
- `require_inside(path, work, what)`: stop unless `path` is inside `work`.
- `stop_group(pgid, proc, grace)`: end a process group started by a script.
  It sends SIGTERM, waits for the group to exit and sends SIGKILL only to
  what is left after the grace time, so applications can flush their data.
  Note: Joplin keeps a `lock` file in its profile and does not remove it on
  SIGTERM either. A start after such an end quits at once, with or without
  panpak. Scripts that start Joplin again on the same profile MUST remove
  that file first.
"""
import atexit
import hashlib
import os
import pwd
import shutil
import sys
import signal
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import limits  # noqa: E402

CI_VAR = 'PANPAK_CI'


def in_ci():
    """True in the CI (the workflow sets PANPAK_CI=1): a test must not skip there."""
    return os.environ.get(CI_VAR) == '1'


ALLOWED = Path(__file__).resolve().parent / 'allowed-skips.txt'


def skip_part(name, reason):
    """A part of a test that cannot run here; the test goes on. In the CI the part must be named in tests/allowed-skips.txt, and it is written to the file
    PANPAK_SKIP_LOG, which tests/check_skips.py compares with that list at the end of the job (the same as testsupport/skip.rs for the Rust tests)."""
    if in_ci():
        named = [l.split(' | ')[1].strip() for l in ALLOWED.read_text().splitlines() if l.count(' | ') == 3 and not l.startswith('#')]
        if name not in named:
            print(f'FAIL: {name}: it cannot run here, and tests/allowed-skips.txt does not name it: {reason}')
            sys.exit(1)
        if os.environ.get('PANPAK_SKIP_LOG'):
            with open(os.environ['PANPAK_SKIP_LOG'], 'a') as f:
                f.write(name + '\n')
    print(f'skipped: {name}: {reason}')


def skip(reason):
    """A test that cannot run here says why and ends with success. In the CI (PANPAK_CI=1) it fails with the reason instead: a skip there is
    a test that passes without having run."""
    if in_ci():
        print(f'FAIL: cannot run here and {CI_VAR}=1 forbids a skip: {reason}')
        sys.exit(1)
    print(f'SKIP: {reason}')
    sys.exit(0)


def _inside_limits():
    """Done when this module is imported, before anything else: on the computer of a person a test runs inside limits of memory, processes and time, and not beside another
    heavy command. A command that nothing limits starts itself again through tests/limits.py. Not in the CI, nor where the user has no systemd (a container)."""
    if in_ci() or os.environ.get('GITHUB_ACTIONS') or sys.argv[0] in ('', '-', '-c') or not limits.MANAGER.exists() or not shutil.which('systemd-run') or limits.limited():
        return
    sys.stdout.flush()
    os.execv(sys.executable, [sys.executable, limits.__file__, '--seconds', '7200', '--', *sys.orig_argv])


_inside_limits()


def _leave_the_desktop():
    """Done when this module is imported, so every test script does it before it starts anything: the display, the Wayland socket, the session bus and the runtime
    folder of the person at the keyboard are not in the environment of the test or of what it starts. The runner (`tests/with_timeout.py`) has done it already, and puts
    a canary bus in place; a script that is run by hand gets an address that leads nowhere and a runtime folder of its own (empty, mode 0700, left for the system to clear).
    A test that needs a display, a bus or a runtime folder makes its own and puts it in the environment it hands to the program."""
    for name in ('DISPLAY', 'WAYLAND_DISPLAY', 'WAYLAND_SOCKET', 'XAUTHORITY'):
        os.environ.pop(name, None)
    if os.environ.get('PANPAK_CANARY_BUS') == '1':
        return
    os.environ['DBUS_SESSION_BUS_ADDRESS'] = 'unix:path=/nonexistent/panpak-test-no-bus'
    os.environ['XDG_RUNTIME_DIR'] = tempfile.mkdtemp(prefix='panpak-test-run-')
    os.chmod(os.environ['XDG_RUNTIME_DIR'], 0o700)
    atexit.register(lambda d=os.environ['XDG_RUNTIME_DIR']: shutil.rmtree(d, ignore_errors=True))


_leave_the_desktop()

OVERRIDE = 'PANPAK_ALLOW_REAL_HOME'
OWNED_MARK = '.panpak-test-owned'


def _real(p):
    return Path(os.path.realpath(p))


def real_home():
    return _real(pwd.getpwuid(os.getuid()).pw_dir)


def _inside(path, root):
    path, root = _real(path), _real(root)
    return path == root or root in path.parents


def require_isolated_home(home, work):
    # A test that does not exercise the daily background job keeps the stub from starting it (the job would outlive the test folder).
    os.environ.setdefault('PANPAK_NO_BACKGROUND', '1')
    # No test reaches the session bus of the person at the keyboard (a notification would arrive on the real desktop): the address that the test and what it starts
    # inherit leads nowhere. A test that needs a bus gives itself one (tests/dbus_lab.py) in the environment it hands out. The runner `tests/with_timeout.py` also
    # puts a canary in the runtime folder (`$XDG_RUNTIME_DIR/bus`) and fails the run if anything connects to it.
    os.environ['DBUS_SESSION_BUS_ADDRESS'] = 'unix:path=/nonexistent/panpak-test-no-bus'
    os.environ.setdefault('PANPAK_RECOVERY', 'blake3:' + '5a' * 32)
    if os.environ.get(OVERRIDE) == '1':
        print(f'warning: {OVERRIDE}=1: HOME isolation check skipped for {home}', file=sys.stderr)
        return
    home, work, real = _real(home), _real(work), real_home()
    problems = []
    if home == real:
        problems.append('HOME is your real home')
    if work == real or work in real.parents:
        problems.append('the work directory is, or contains, your real home')
    if not _inside(home, work):
        problems.append(f'HOME {home} is not inside the work directory {work}')
    if problems:
        raise SystemExit(f'refusing to start: {"; ".join(problems)} (override: {OVERRIDE}=1)')


def require_inside(path, work, what='path'):
    if not _inside(path, work):
        raise SystemExit(f'refusing to start: {what} {path} is not inside the work directory {work}')


def owned_mkdtemp(prefix, dir=None):
    """A short-path temporary directory (Unix socket paths are limited to 108
    bytes) that `safe_rmtree` may delete from any process; in `dir` when given."""
    d = tempfile.mkdtemp(prefix=prefix, dir=dir)
    (Path(d) / OWNED_MARK).write_text(str(os.getpid()))
    return d


def short_runtime_dir(prefix):
    """A runtime folder for a test outside /tmp and outside its home, as on a real system, and short enough for the sockets that Panpak makes
    in it: the folder of an app there is `panpak/<32 hex>`, the longest socket below it has 25 bytes and a Unix socket path holds 107, so the
    runtime folder has at most 42. In the checkout when its path is short enough (as on the CI), otherwise in `/run/user/<uid>` when that is a
    private folder of this user. Mode 0700; returned as a string; the caller removes it with `remove_owned(d, Path(d).parent)`."""
    root = Path(__file__).resolve().parents[1]
    uid = os.getuid()
    places = [root]
    run = Path(f'/run/user/{uid}')
    try:
        st = run.stat()
        if st.st_uid == uid and st.st_mode & 0o077 == 0 and os.access(run, os.W_OK):
            places.append(run)
    except OSError:
        pass
    for base in places:
        # mkdtemp adds a `/` and 8 letters to the prefix.
        if len(str(base).encode()) + 1 + len(prefix) + 8 <= 42:
            d = owned_mkdtemp(prefix, dir=base)
            os.chmod(d, 0o700)
            return d
    raise SystemExit(f'no short place for the runtime folder of the test: the checkout {root} is too long and /run/user/{uid} cannot be used')


def app_runtime_dir(runtime, app_id):
    """The folder of an app in the runtime folder, as panpak_core::stalelocks::app_runtime_dir names it: `<runtime>/panpak/<32 hex>`."""
    h = hashlib.sha256(b'panpak app runtime folder\0' + app_id.encode()).hexdigest()[:32]
    return Path(runtime) / 'panpak' / h


def runtime_dir(prefix):
    """A runtime folder for a test outside its home, as a session has one (`/run/user/<uid>`): the isolated view does not make a runtime
    folder that is in the home (PANPAK-E3003). Mode 0700; removed when the test ends."""
    d = owned_mkdtemp(prefix)
    os.chmod(d, 0o700)
    atexit.register(lambda: remove_owned(d, tempfile.gettempdir()))
    return Path(d)


def _may_delete(path, work):
    p = Path(path)
    parent, work = _real(p.parent), _real(work)
    if parent == work or work in parent.parents:  # below the work directory, final link not followed
        return not (parent == work and p.name in ('', '.', '..'))
    if parent == _real(tempfile.gettempdir()):  # a runtime directory made by owned_mkdtemp
        return not p.is_symlink() and (p / OWNED_MARK).is_file()
    return False


def _make_removable(path):
    """Give the owner write and search rights on every folder below `path` (the store makes its trees read-only, and a folder without them cannot be
    emptied). Links are not followed and not changed: a link in a work folder never reaches outside it this way."""
    for root, dirs, _ in os.walk(path, followlinks=False):
        for d in [root] + [os.path.join(root, x) for x in dirs]:
            try:
                if not os.path.islink(d):
                    os.chmod(d, os.stat(d).st_mode | 0o700)
            except OSError:
                pass


def safe_rmtree(path, work, ignore_errors=True):
    if not _may_delete(path, work):
        raise SystemExit(f'refusing to delete {path}: outside the work directory {work}')
    # A run that was interrupted leaves read-only trees; without this the folder stays and the next run stops on it ("File exists").
    if Path(path).is_dir() and not Path(path).is_symlink():
        _make_removable(path)
    shutil.rmtree(path, ignore_errors=ignore_errors)


def remove_owned(path, work, wait=5.0):
    """Delete a runtime folder made by `owned_mkdtemp`, and keep trying while it comes back: a helper
    of the session (dconf, for one) may create files in it just after the first attempt. Returns True
    when the folder is gone; otherwise prints what is left and returns False."""
    if not Path(path).exists():
        return True
    # Checked once, while the marker file is still there: a first attempt may remove it and leave the rest.
    if not _may_delete(path, work):
        raise SystemExit(f'refusing to delete {path}: outside the work directory {work}')
    deadline = time.monotonic() + wait
    while True:
        shutil.rmtree(path, ignore_errors=True)
        if not Path(path).exists():
            return True
        if time.monotonic() > deadline:
            left = sorted(p.name for p in Path(path).iterdir()) if Path(path).is_dir() else ['(not a folder)']
            print(f'warning: {path} was not removed; left: {left}', file=sys.stderr)
            return False
        time.sleep(0.2)


def safe_unlink(path, work):
    if not _may_delete(path, work):
        raise SystemExit(f'refusing to delete {path}: outside the work directory {work}')
    Path(path).unlink(missing_ok=True)


def stop_group(pgid, proc=None, grace=15.0):
    """SIGTERM the process group, wait up to `grace` seconds, then SIGKILL
    what is still there. `proc` is the Popen of the group leader, if any: it
    is reaped so the leader does not stay a zombie."""
    def alive():
        if proc is not None:
            proc.poll()
        try:
            os.killpg(pgid, 0)
            return True
        except (ProcessLookupError, PermissionError):
            return False

    try:
        os.killpg(pgid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        return
    deadline = time.monotonic() + grace
    while alive() and time.monotonic() < deadline:
        time.sleep(0.1)
    if alive():
        try:
            os.killpg(pgid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
    if proc is not None:
        proc.wait(timeout=10)


def set_floor(appdir, floor):
    """Put a floor in the trust record of an installed app (`floor=` of `apps/<id>/trust`), as if a release with that floor had been seen."""
    path = Path(appdir) / 'trust'
    lines = path.read_text().splitlines() if path.exists() else []
    lines = [l for l in lines if not l.startswith('floor=')] + [f'floor={floor}']
    path.write_text('\n'.join(lines) + '\n')


def read_floor(appdir):
    """The floor in the trust record of an app, as a number."""
    for l in (Path(appdir) / 'trust').read_text().splitlines():
        if l.startswith('floor='):
            return int(l[6:])
    return 0
