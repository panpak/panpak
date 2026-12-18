#![no_main]
// SPDX-License-Identifier: MIT OR Apache-2.0
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let Ok(man) = toml::from_str::<panpak_core::Manifest>(s) else {
            return;
        };
        // Whatever the manifest says, an accepted one has fields that are safe as
        // file names, paths, .desktop text and terminal text.
        if panpak_core::validate_manifest(&man).is_ok() {
            let id = &man.app.id;
            assert!(id.len() <= panpak_core::MAX_APP_ID_LEN && id.is_ascii() && id.contains('.'));
            assert!(
                !id.starts_with('.')
                    && !id.ends_with('.')
                    && !id.contains("..")
                    && !id.contains('/')
            );
            assert!(id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_'));
            assert!(
                id.split('.').all(|s| !s.is_empty()
                    && !s.as_bytes()[0].is_ascii_digit()
                    && s.as_bytes()[0] != b'-'),
                "segment starts with a digit or '-': {id:?}"
            );
            let base = std::path::Path::new("/base");
            assert_eq!(
                base.join(id).parent(),
                Some(base),
                "id is not one path component: {id:?}"
            );
            assert!(
                !man.app.name.chars().any(char::is_control),
                "control character in name"
            );
            assert!(!man.app.version.is_empty() && !man.app.version.contains('/'));
            let entry =
                panpak_core::safe_path(&man.app.entry).expect("accepted entry must be a safe path");
            assert!(base.join(entry).starts_with(base));
            // An accepted update information of the AppImage is printable ASCII, and a known type has an https address or plain names.
            if let Some(u) = man.origin.as_ref().and_then(|o| o.update_info.as_deref()) {
                assert!(u.len() <= panpak_core::updinfo::MAX_LEN && u.bytes().all(|b| (0x21..=0x7e).contains(&b)));
                match panpak_core::updinfo::parse(u).expect("accepted update_info must parse") {
                    panpak_core::updinfo::UpdateInfo::Zsync { url } => assert!(url.starts_with("https://")),
                    panpak_core::updinfo::UpdateInfo::GithubReleasesZsync { owner, repo, tag, file } => {
                        for n in [&owner, &repo, &tag, &file] {
                            assert!(!n.contains('/') && !n.starts_with('.'));
                        }
                    }
                    panpak_core::updinfo::UpdateInfo::Other { .. } => {}
                }
            }
        }
        // The id rule alone agrees with the manifest rule.
        if panpak_core::validate_app_id(&man.app.id).is_err() {
            assert!(panpak_core::validate_manifest(&man).is_err());
        }
    }
});
