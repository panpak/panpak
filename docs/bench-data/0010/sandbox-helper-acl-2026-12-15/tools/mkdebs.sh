#!/bin/bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Builds the test packages of 2026-12-15: panpak-acltest 1, 2, 3 and 4 (the sandbox helper and its profile file; 1 and 2 ship the folder
# /usr/libexec/panpak with mode 0750, 3 with 0755, 4 as below) and panpak-grouptest(2) (no files; the postinst records its environment, makes the
# group panpak and adds $SUDO_USER to it). Usage: mkdebs.sh <sandbox helper> <profile file> <build folder> <output folder>
set -eu
helper=$1 profile=$2 B=$3 out=$4
mk_acl() { v=$1; dmode=$2; d=$B/acl-$v; mkdir -p $d/DEBIAN $d/usr/libexec/panpak $d/etc/apparmor.d
  cp "$helper" $d/usr/libexec/panpak/sandbox-helper; chmod 0755 $d/usr/libexec/panpak/sandbox-helper
  cp "$profile" $d/etc/apparmor.d/panpak-sandbox-helper; chmod 0644 $d/etc/apparmor.d/panpak-sandbox-helper
  chmod $dmode $d/usr/libexec/panpak; chmod 0755 $d/usr/libexec $d/usr $d/etc $d/etc/apparmor.d
  printf 'Package: panpak-acltest\nVersion: %s\nArchitecture: amd64\nMaintainer: test <test@invalid>\nDescription: test of 15/12, sandbox helper in a folder with an ACL\n' $v > $d/DEBIAN/control
  printf '#!/bin/sh\nset -e\napparmor_parser -r /etc/apparmor.d/panpak-sandbox-helper\n' > $d/DEBIAN/postinst
  printf '#!/bin/sh\nset -e\n[ "$1" = remove ] && apparmor_parser -R /etc/apparmor.d/panpak-sandbox-helper || true\n' > $d/DEBIAN/prerm
  chmod 0755 $d/DEBIAN/postinst $d/DEBIAN/prerm
  dpkg-deb --root-owner-group -Zxz --build $d $out/panpak-acltest_${v}_amd64.deb >/dev/null; }
mk_acl 1 0750; mk_acl 2 0750; mk_acl 3 0755
# Version 4 (second round, built with the sandbox helper of that round): the file 0750, the folder 0700, and a postinst that copies the
# ACL of the folder to the file.
d=$B/acl-4; mkdir -p $d/DEBIAN $d/usr/libexec/panpak $d/etc/apparmor.d
cp "$helper" $d/usr/libexec/panpak/sandbox-helper; chmod 0750 $d/usr/libexec/panpak/sandbox-helper
cp "$profile" $d/etc/apparmor.d/panpak-sandbox-helper; chmod 0644 $d/etc/apparmor.d/panpak-sandbox-helper
chmod 0700 $d/usr/libexec/panpak; chmod 0755 $d/usr/libexec $d/usr $d/etc $d/etc/apparmor.d
printf 'Package: panpak-acltest\nVersion: 4\nArchitecture: amd64\nMaintainer: test <test@invalid>\nDescription: test of 15/12, the entries of the folder copied to the file\n' > $d/DEBIAN/control
printf '#!/bin/sh\nset -e\napparmor_parser -r /etc/apparmor.d/panpak-sandbox-helper\ngetfacl -p --access /usr/libexec/panpak | setfacl --set-file=- /usr/libexec/panpak/sandbox-helper\n' > $d/DEBIAN/postinst
printf '#!/bin/sh\nset -e\n[ "$1" = remove ] && apparmor_parser -R /etc/apparmor.d/panpak-sandbox-helper || true\n' > $d/DEBIAN/prerm
chmod 0755 $d/DEBIAN/postinst $d/DEBIAN/prerm
dpkg-deb --root-owner-group -Zxz --build $d $out/panpak-acltest_4_amd64.deb >/dev/null
mk_grp() { n=$1; d=$B/$n; mkdir -p $d/DEBIAN
  printf 'Package: %s\nVersion: 1\nArchitecture: all\nMaintainer: test <test@invalid>\nDescription: test of 15/12, group panpak and the user of the installation\n' $n > $d/DEBIAN/control
  cat > $d/DEBIAN/postinst <<EOT
#!/bin/sh
set -e
{ echo "postinst \$*"; echo "SUDO_USER=\${SUDO_USER:-} PKEXEC_UID=\${PKEXEC_UID:-} USER=\${USER:-} LOGNAME=\${LOGNAME:-}"; ps -o pid,ppid,user,comm -p \$PPID 2>/dev/null; } > /var/log/$n.env
getent group panpak >/dev/null || groupadd --system panpak
if [ -n "\${SUDO_USER:-}" ] && [ "\${SUDO_USER}" != root ]; then usermod -aG panpak "\$SUDO_USER"; echo "added \$SUDO_USER" >> /var/log/$n.env; fi
EOT
  chmod 0755 $d/DEBIAN/postinst; dpkg-deb --root-owner-group --build $d $out/${n}_1_all.deb >/dev/null; }
mk_grp panpak-grouptest; mk_grp panpak-grouptest2
