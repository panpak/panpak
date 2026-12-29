#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""No rule for one app (docs/PRINCIPLES.md, point 7): the product code has no text with the name of a single app.

It looks for the names below in the strings of `panpak*/src`; comments and test modules may name apps. It knows only the names of the list, so it catches a slip and
proves nothing: the review looks at the rule. A name that stands for something else is allowed in ALLOWED, with the reason; a line there that is not needed is an error.

  tests/no_app_names.py [--self-test]
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NAMES = '''alacritty audacity azahar bauh bitwarden blender brave chrome chromium codium cryptomator cura discord etcher firefox flameshot freecad ghostty gimp heroic
hydrogen inkscape joplin kdenlive keepassxc kitty krita libreoffice logseq musescore nautilus neovim nextcloud nvim obsidian onlyoffice prismlauncher qbittorrent rawtherapee rpcs3
shotcut slack soffice spotify steam super-productivity superproductivity thorium thunderbird tldraw vivaldi vlc vscode vscodium whatsie xournalpp zettlr zulip'''.split()
ENGINE = 'the name of the web engine and of its files, the same in every app that carries it'
PROTECTED = 'a personal folder that no app may ask for: it protects from every app'
ALLOWED = {
    ('panpak/src/main.rs', 'chromium'): ENGINE,
    ('panpak-core/src/inner_sandbox.rs', 'chromium'): ENGINE,
    ('panpak-core/src/inner_sandbox.rs', 'chrome'): ENGINE,
    ('panpak-core/src/openurl.rs', 'chrome'): 'a scheme of addresses that no app may register',
    **{('panpak-core/src/validate.rs', n): PROTECTED for n in ('alacritty', 'chrome', 'chromium', 'kitty', 'nautilus', 'nvim')},
}
NAME = re.compile(r'(?<![A-Za-z0-9])(' + '|'.join(NAMES) + r')(?![A-Za-z0-9])', re.IGNORECASE)
# A test module with its body, up to the brace at the start of a line; `mod x;` names another file and ends nothing.
TESTS = re.compile(r'^#\[cfg\(test\)\]\n(?:pub(?:\(crate\))? )?mod \w+ \{\n.*?^\}\n', re.DOTALL | re.MULTILINE)
STRING = re.compile(r'"((?:[^"\\]|\\.)*)"')


def found(text):
    """(line, name) for each name in a string of the product code of one file."""
    text = TESTS.sub(lambda m: '\n' * m[0].count('\n'), text)
    for n, line in enumerate(text.split('\n'), 1):
        if line.lstrip().startswith('//'):
            continue
        for s in STRING.findall(line):
            yield from ((n, m[0].lower()) for m in NAME.finditer(s))


def main():
    if sys.argv[1:] == ['--self-test']:
        code = '// "krita"\nif id == "org.kde.krita" { a("GIMP") }\nlet x = "kritaria";\n'
        code = '#[cfg(test)]\nmod testutil;\n' + code + '#[cfg(test)]\nmod tests {\n    const A: &str = "krita";\n}\nlet y = "vlc";\n'
        assert list(found(code)) == [(4, 'krita'), (4, 'gimp'), (10, 'vlc')], list(found(code))
        print('self-test ok')
    files = sorted(ROOT.glob('panpak*/src/**/*.rs'))
    assert files, 'no product code found'
    bad, used = [], set()
    for f in files:
        rel = f.relative_to(ROOT).as_posix()
        for n, name in found(f.read_text(encoding='utf-8')):
            if (rel, name) in ALLOWED:
                used.add((rel, name))
            else:
                bad.append(f'{rel}:{n}: "{name}": a rule holds for every app made the same way, never for one app by name (docs/PRINCIPLES.md, point 7)')
    bad += [f'{rel}: "{name}" is allowed in tests/no_app_names.py and is not there any more' for rel, name in sorted(set(ALLOWED) - used)]
    print('\n'.join(bad) or f'no app is named in the product code ({len(files)} files)')
    return bool(bad)


if __name__ == '__main__':
    sys.exit(main())
