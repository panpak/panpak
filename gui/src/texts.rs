// SPDX-License-Identifier: MIT OR Apache-2.0
//! The fixed texts of the window. Every sentence about an app comes from `panpak`. They move to `po/` with the package of the app.

const ITALIAN: &[(&str, &str)] = &[
    ("Your apps", "Le tue app"),
    ("Main menu", "Menu principale"),
    ("About Panpak", "Informazioni su Panpak"),
    ("Updates", "Aggiornamenti"),
    ("Updates from", "Aggiornamenti da"),
    ("Protection", "Protezione"),
    ("What it can do", "Cosa può fare"),
    ("Waiting for your answer", "Serve una tua risposta"),
    ("No apps yet", "Non c'è ancora nessuna app"),
    (
        "Panpak needs to be updated",
        "Panpak deve essere aggiornato",
    ),
    (
        "Follow the instructions at panpak.org/update",
        "Segui le istruzioni su panpak.org/update",
    ),
    (
        "The installation of Panpak is incomplete",
        "L'installazione di Panpak è incompleta",
    ),
    (
        "Install Panpak again: the instructions are at panpak.org/update",
        "Reinstalla Panpak: le istruzioni sono su panpak.org/update",
    ),
    ("Panpak is not responding", "Panpak non risponde"),
    (
        "Your apps have not changed. Wait a moment, then press Try again.",
        "Le tue app non sono cambiate. Aspetta un momento, poi premi Riprova.",
    ),
    ("Try again", "Riprova"),
    ("Close", "Chiudi"),
    ("Copy the details", "Copia i dettagli"),
];

/// Whether the person reads Italian, by the rules of gettext: `LANGUAGE` counts only when there is a language at all.
fn italian(var: impl Fn(&str) -> Option<String>) -> bool {
    let set = |v: &str| var(v).filter(|s| !s.is_empty());
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|v| set(v))
    else {
        return false;
    };
    if locale == "C" || locale == "POSIX" || locale.starts_with("C.") {
        return false;
    }
    let first = set("LANGUAGE").unwrap_or(locale);
    first == "it" || first.starts_with("it_") || first.starts_with("it:")
}

pub fn tr(text: &'static str) -> &'static str {
    if !italian(|v| std::env::var(v).ok()) {
        return text;
    }
    ITALIAN.iter().find(|t| t.0 == text).map_or(text, |t| t.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_is_the_one_of_gettext() {
        let with = |vars: &[(&str, &str)]| {
            italian(|v| (vars.iter().find(|x| x.0 == v)).map(|x| x.1.to_string()))
        };
        assert!(with(&[("LANG", "it_IT.UTF-8")]));
        assert!(with(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "it:en")]));
        assert!(!with(&[
            ("LANG", "it_IT.UTF-8"),
            ("LC_ALL", "C.UTF-8"),
            ("LANGUAGE", "it")
        ]));
        assert!(!with(&[("LANG", "it_IT.UTF-8"), ("LANGUAGE", "de:it")]));
        assert!(!with(&[]));
    }
}
