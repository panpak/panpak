#![no_main]
// SPDX-License-Identifier: MIT OR Apache-2.0
use libfuzzer_sys::fuzz_target;

/// The host of every https address that the rules of PANPAK-FORMAT.md section 3.1.15 accept (zsync, electron-builder generic) is a name for the
/// URL Standard too: the parser of the `url` crate reads the same host, as a domain, never as an IP address.
fn same_host_for_the_url_standard(u: &str) {
    let url = match panpak_core::updinfo::parse(u) {
        Ok(panpak_core::updinfo::UpdateInfo::Zsync { url })
        | Ok(panpak_core::updinfo::UpdateInfo::ElectronBuilderGeneric { url }) => url,
        _ => return,
    };
    {
        let ours = url["https://".len()..]
            .split(['/', '?', '#'])
            .next()
            .unwrap()
            .to_ascii_lowercase();
        if let Ok(parsed) = url::Url::parse(&url) {
            match parsed.host() {
                Some(url::Host::Domain(d)) => assert_eq!(d, ours, "{url:?}"),
                other => panic!("{url:?}: the URL Standard reads the host as {other:?}"),
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        same_host_for_the_url_standard(s);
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
            // The update information of the AppImage: a text out of the rules is kept in an accepted manifest and ignored, and the line
            // shown for it is plain ASCII without control characters; a text by the rules is printable ASCII, and a known type has an https address with a
            // name for the URL Standard, or plain names.
            if let Some(u) = man.origin.as_ref().and_then(|o| o.update_info.as_deref()) {
                same_host_for_the_url_standard(u);
                let line = panpak_core::updinfo::shown(u);
                match panpak_core::updinfo::parse(u) {
                    Ok(info) => {
                        assert!(
                            u.len() <= panpak_core::updinfo::MAX_LEN
                                && u.bytes().all(|b| (0x21..=0x7e).contains(&b))
                        );
                        match info {
                            panpak_core::updinfo::UpdateInfo::Zsync { url } => {
                                assert!(url.starts_with("https://"))
                            }
                            panpak_core::updinfo::UpdateInfo::GithubReleasesZsync {
                                owner,
                                repo,
                                tag,
                                file,
                            } => {
                                for n in [&owner, &repo, &tag, &file] {
                                    assert!(!n.contains('/') && !n.starts_with('.'));
                                }
                            }
                            panpak_core::updinfo::UpdateInfo::ElectronBuilderGithub {
                                owner,
                                repo,
                            } => {
                                for n in [&owner, &repo] {
                                    assert!(!n.contains('/') && !n.starts_with('.'));
                                }
                            }
                            panpak_core::updinfo::UpdateInfo::ElectronBuilderGeneric { url } => {
                                assert!(url.starts_with("https://"))
                            }
                            panpak_core::updinfo::UpdateInfo::Other { .. } => {}
                        }
                    }
                    Err(_) => assert!(line.is_ascii() && !line.bytes().any(|b| b < 0x20)),
                }
            }
        }
        // The id rule alone agrees with the manifest rule.
        if panpak_core::validate_app_id(&man.app.id).is_err() {
            assert!(panpak_core::validate_manifest(&man).is_err());
        }
    }
});
