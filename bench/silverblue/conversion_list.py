# SPDX-License-Identifier: MIT OR Apache-2.0
"""The one list of the options of the conversions (`conversions/conversions.toml`): read by make_conversions.py for the series and by the app harness
(tests/apps, the key `conversion`), so that both convert an AppImage with the same entry, appended text, permissions and window class."""
import hashlib
import re
from pathlib import Path

try:
    import tomllib
except ImportError:  # Python before 3.11
    tomllib = None

HERE = Path(__file__).resolve().parent
LIST = HERE / 'conversions' / 'conversions.toml'
KEYS = {'id', 'name', 'permissions', 'wm_class', 'entry', 'append', 'versions'}
REQUIRED = {'id', 'name', 'permissions', 'wm_class', 'versions'}
VERSION_KEYS = {'version', 'file', 'sha256'}


class ListError(Exception):
    pass


class Conversion:
    def __init__(self, name, raw, folder):
        self.name = name
        self.id = raw['id']
        self.title = raw['name']
        self.permissions = folder / raw['permissions']
        self.wm_class = raw['wm_class']
        self.entry = raw.get('entry')
        self.appends = [(path, folder / text) for path, text in raw.get('append', {}).items()]
        self.versions = [(v['version'], v['file'], v['sha256']) for v in raw['versions']]

    def options(self):
        """The options of `panpak convert` that the list gives, for every version: name, permissions, window class, entry, appended text."""
        opts = ['--name', self.title, '--permissions', str(self.permissions), '--wm-class', self.wm_class]
        if self.entry:
            opts += ['--entry', self.entry]
        for path, text in self.appends:
            opts += ['--append', f'{path}={text}']
        return opts

    def version_of(self, file_name):
        """(version, SHA-256) of an AppImage of the list by its file name, or None."""
        for version, f, sha in self.versions:
            if f == file_name:
                return version, sha
        return None

    def gives_x11(self):
        """Do the permissions of the list give the X11 display (`x11 = true` in [permissions])?"""
        perms = tomllib.loads(self.permissions.read_text()).get('permissions', {})
        return perms.get('x11') is True

    def digest(self):
        """What a package converted with these options depends on besides the AppImage: the options and the files they name."""
        h = hashlib.sha256()
        for part in [*self.options(), self.permissions.read_text(), *(t.read_text() for _, t in self.appends)]:
            h.update(part.encode() + b'\0')
        return h.hexdigest()


def load(path=LIST):
    """{name: Conversion} of the list; a mistake in it is a ListError that names the app and the key."""
    if tomllib is None:
        raise ListError('Python 3.11 or newer is needed to read the list of conversions (tomllib)')
    path = Path(path)
    try:
        raw = tomllib.loads(path.read_text())
    except (OSError, tomllib.TOMLDecodeError) as e:
        raise ListError(f'{path}: {e}')
    out = {}
    for name, a in raw.items():
        where = f'{path.name}, [{name}]'
        if not isinstance(a, dict):
            raise ListError(f'{where}: not a table')
        if set(a) - KEYS:
            raise ListError(f'{where}: unknown key(s) {sorted(set(a) - KEYS)}')
        if REQUIRED - set(a):
            raise ListError(f'{where}: missing key(s) {sorted(REQUIRED - set(a))}')
        if not a['versions']:
            raise ListError(f'{where}: no versions')
        for v in a['versions']:
            if set(v) != VERSION_KEYS:
                raise ListError(f'{where}: a version has the keys {sorted(VERSION_KEYS)}, not {sorted(v)}')
            if not re.fullmatch(r'[0-9a-f]{64}', v['sha256']):
                raise ListError(f'{where}: sha256 of {v["file"]} must be 64 lowercase hex digits')
        c = Conversion(name, a, path.parent)
        for f in [c.permissions, *(t for _, t in c.appends)]:
            if not f.is_file():
                raise ListError(f'{where}: {f.name} is not a file next to the list')
        out[name] = c
    return out
