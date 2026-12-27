// SPDX-License-Identifier: MIT OR Apache-2.0
//! The icon of an app that has none: a coloured square with its initial. `desktop::point_icon` writes it in the store of who installs, never in a package. It is an SVG
//! of two shapes, so the desktop draws it at every size; only a letter of the table and a colour go into it, never the name.

/// Letters and digits, each with its lines and arcs in a box of 60 by 72, drawn for this: no font.
const SHAPES: &str = "\
A M4 70L30 2L56 70M14 46H46;B M8 2V70H34A18 18 0 0 0 34 34H8M34 34A16 16 0 0 0 34 2H8;C M54 16A28 34 0 1 0 54 56;\
D M8 2V70H24A32 34 0 0 0 24 2Z;E M50 2H10V70H50M10 35H44;F M50 2H10V70M10 36H44;\
G M53 15A28 34 0 1 0 56 40H34;H M7 2V70M53 2V70M7 36H53;I M30 2V70;\
J M42 2V50A17 20 0 0 1 8 50;K M10 2V70M52 2L10 42M25 28L54 70;L M12 2V70H50;\
M M4 70V2L30 44L56 2V70;N M7 70V2L53 70V2;O M30 2A27 34 0 0 1 30 70A27 34 0 0 1 30 2Z;\
P M10 70V2H34A19 19 0 0 1 34 40H10;Q M30 2A27 34 0 0 1 30 70A27 34 0 0 1 30 2ZM38 52L56 72;R M10 70V2H34A18.500 18.500 0 0 1 34 39H10M32 39L54 70;\
S M50 14C44 0 12 -2 11 18C10 40 51 30 51 52C51 75 14 74 8 57;T M4 2H56M30 2V70;U M7 2V44A23 26 0 0 0 53 44V2;\
V M4 2L30 70L56 2;W M0 2L15 70L30 22L45 70L60 2;X M7 2L53 70M53 2L7 70;\
Y M5 2L30 38L55 2M30 38V70;Z M8 2H52L8 70H52;0 M30 2A23 34 0 0 1 30 70A23 34 0 0 1 30 2Z;\
1 M14 16L32 2V70;2 M10 20A20 20 0 1 1 46 32L9 70H52;3 M12 8C28 -4 50 4 48 20C47 30 38 34 26 34C40 34 51 40 51 52C50 72 22 76 9 62;\
4 M42 70V2L6 50H54;5 M48 2H15L12 34C28 24 51 30 51 49C50 72 22 76 9 62;6 M44 4C22 8 9 28 9 48A21 21.500 0 1 0 30 27C20 27 11 35 9 46;\
7 M8 2H52L24 70;8 M30 34A16 16 0 0 1 30 2A16 16 0 0 1 30 34A19 18 0 0 1 30 70A19 18 0 0 1 30 34Z;9 M16 68C38 64 51 44 51 24A21 21.500 0 1 0 30 45C40 45 49 37 51 26";
/// A circle, for a name and an id with none of those.
const NONE: &str = "M30 16A20 20 0 0 1 30 56A20 20 0 0 1 30 16Z";
/// White on each of them has a contrast of 5.4 or more.
const GROUNDS: &str =
    "#1c62c4 #0b7285 #1f7a3d #5f6b12 #a04a00 #b3261e #a8246b #7a3fb0 #4b53b8 #5a6472";

/// The letters that an accent changes in the languages of western Europe, each after its plain one.
const ACCENTS: &str = "AÀÁÂÃÄÅ CÇ EÈÉÊË IÌÍÎÏ NÑ OÒÓÔÕÖØ UÙÚÛÜ YÝ";

fn shape(c: char) -> Option<&'static str> {
    let c = c.to_uppercase().next()?;
    let c = (ACCENTS.split(' ').find(|a| a.contains(c))).map_or(c, |a| a.as_bytes()[0].into());
    (SHAPES.split(';')).find_map(|l| l.strip_prefix(c))
}

/// The SVG for an app: the first letter or digit of its name or, when that is of another alphabet, the first one of the last part of the id, which has
/// only plain letters. The colour comes from the id: it is always the same.
pub fn svg(name: &str, app_id: &str) -> String {
    let first = name.chars().find(|c| c.is_alphanumeric()).and_then(shape);
    let shape = first
        .or_else(|| app_id.rsplit('.').next()?.chars().find_map(shape))
        .unwrap_or(NONE);
    let n = usize::from(blake3::hash(app_id.as_bytes()).as_bytes()[0]) % 10;
    let ground = GROUNDS.split(' ').nth(n).unwrap();
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"128\" height=\"128\" viewBox=\"0 0 128 128\"><rect x=\"8\" y=\"8\" width=\"112\" height=\"112\" rx=\"26\" fill=\"{ground}\"/><path d=\"{shape}\" fill=\"none\" stroke=\"#ffffff\" stroke-width=\"10\" stroke-linecap=\"round\" stroke-linejoin=\"round\" transform=\"translate(39.5 34) scale(0.816 0.834)\"/></svg>\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_has_an_icon_and_nothing_of_the_name_goes_into_it() {
        for c in ('A'..='Z').chain('0'..='9') {
            assert!(
                shape(c).is_some_and(|s| s.trim_start().starts_with('M')),
                "{c}"
            );
        }
        let path = |c| format!("<path d=\"{}\"", shape(c).unwrap());
        for (name, id, c) in [
            ("krita", "org.kde.x", 'K'),
            ("  \"0 A.D.", "com.play0ad", '0'),
            ("\u{c9}cole", "org.x.school", 'E'),
            ("\u{df}", "org.x.y", 'S'),
            ("\u{5fae}\u{4fe1}", "com.tencent.-wechat", 'W'),
        ] {
            assert!(svg(name, id).contains(&path(c)), "{name}");
        }
        let s = svg("\"/><script>", "org.x.\u{fc}");
        assert!(!s.contains("script") || s.contains(&path('S')), "{s}");
        assert_eq!(s.matches('<').count(), 4, "svg, rect, path, /svg: {s}");
        assert!(svg("\u{5fae}", "\u{5fae}").contains(NONE));
        assert_eq!(svg("A", "org.x"), svg("A", "org.x"));
    }
}
