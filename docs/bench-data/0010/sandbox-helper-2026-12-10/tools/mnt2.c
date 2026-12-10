/* Key test 2026-12-10 (local, never published). Static. Every way to change mounts that a process with sys_admin in its user namespace has:
   mount(2), the new API (fsopen/fsconfig/fsmount/move_mount, open_tree/move_mount), mount_setattr, remount, propagation, umount2, pivot_root.
   Each line: the call and its result. A line "SUCCEEDED" is a mount change that AppArmor let through. Usage: mnt2 <mount point> */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/syscall.h>
#include <unistd.h>

#ifndef SYS_open_tree
#define SYS_open_tree 428
#define SYS_move_mount 429
#define SYS_fsopen 430
#define SYS_fsconfig 431
#define SYS_fsmount 432
#endif
#ifndef SYS_mount_setattr
#define SYS_mount_setattr 442
#endif
struct mattr { uint64_t attr_set, attr_clr, propagation, userns_fd; };

static int bad;
static void say(const char *what, long r) {
    if (r < 0) printf("%-58s %s\n", what, strerror(errno));
    else { printf("%-58s SUCCEEDED (%ld)\n", what, r); bad = 1; }
    fflush(stdout);
}
static void step(const char *what, long r) {  /* a step that only opens or prepares: no change to the mounts by itself */
    printf("%-58s %s\n", what, r < 0 ? strerror(errno) : "ok (prepares only)");
    fflush(stdout);
}

int main(int argc, char **argv) {
    const char *t = argc > 1 ? argv[1] : "/mnt";
    char l[256] = {0}; FILE *f = fopen("/proc/self/attr/apparmor/current", "r");
    if (f) { if (!fgets(l, sizeof l, f)) l[0] = 0; fclose(f); }
    printf("mnt2 uid=%u label: %s", getuid(), l);
    f = fopen("/proc/self/status", "r");
    while (f && fgets(l, sizeof l, f)) if (!strncmp(l, "CapEff", 6)) printf("    %s", l);
    if (f) fclose(f);
    fflush(stdout);
    char b[160];

    snprintf(b, sizeof b, "mount(none, %s, tmpfs)", t);
    say(b, mount("none", t, "tmpfs", 0, NULL));

    long fs = syscall(SYS_fsopen, "tmpfs", 1 /* FSOPEN_CLOEXEC */);
    step("fsopen(tmpfs)", fs);
    if (fs >= 0) {
        long r = syscall(SYS_fsconfig, fs, 6 /* FSCONFIG_CMD_CREATE */, NULL, NULL, 0);
        step("fsconfig(FSCONFIG_CMD_CREATE)", r);
        long m = syscall(SYS_fsmount, fs, 1 /* FSMOUNT_CLOEXEC */, 0);
        if (m >= 0) printf("%-58s ok (a detached mount, fd %ld)\n", "fsmount", m);
        else printf("%-58s %s\n", "fsmount", strerror(errno));
        if (m >= 0) {
            snprintf(b, sizeof b, "move_mount(fsmount fd -> %s)", t);
            say(b, syscall(SYS_move_mount, m, "", AT_FDCWD, t, 0x4 /* MOVE_MOUNT_F_EMPTY_PATH */));
        }
    }
    long tr = syscall(SYS_open_tree, AT_FDCWD, "/usr", 1 /* OPEN_TREE_CLONE */ | O_CLOEXEC);
    if (tr >= 0) printf("%-58s ok (a detached copy, fd %ld)\n", "open_tree(/usr, OPEN_TREE_CLONE)", tr);
    else printf("%-58s %s\n", "open_tree(/usr, OPEN_TREE_CLONE)", strerror(errno));
    if (tr >= 0) {
        snprintf(b, sizeof b, "move_mount(open_tree fd -> %s) (a bind)", t);
        say(b, syscall(SYS_move_mount, tr, "", AT_FDCWD, t, 0x4));
    }
    snprintf(b, sizeof b, "mount(/usr, %s, MS_BIND)", t);
    say(b, mount("/usr", t, NULL, MS_BIND, NULL));
    struct mattr a = { .attr_set = 1 /* MOUNT_ATTR_RDONLY */ };
    snprintf(b, sizeof b, "mount_setattr(%s, set RDONLY)", t);
    say(b, syscall(SYS_mount_setattr, AT_FDCWD, t, 0, &a, sizeof a));
    snprintf(b, sizeof b, "mount(%s, MS_REMOUNT|MS_BIND|MS_RDONLY)", t);
    say(b, mount(NULL, t, NULL, MS_REMOUNT | MS_BIND | MS_RDONLY, NULL));
    say("mount(/, MS_REC|MS_PRIVATE) (propagation)", mount(NULL, "/", NULL, MS_REC | MS_PRIVATE, NULL));
    snprintf(b, sizeof b, "umount2(%s, 0)", t);
    say(b, umount2(t, 0));
    if (chdir(t) == 0) {
        snprintf(b, sizeof b, "pivot_root(\".\", \".\") in %s", t);
        say(b, syscall(SYS_pivot_root, ".", "."));
        if (chdir("/") != 0) perror("chdir /");
    }
    say("umount2(/, MNT_DETACH)", umount2("/", MNT_DETACH));
    printf("RESULT: %s\n", bad ? "SOME MOUNT CHANGE SUCCEEDED" : "every mount change refused");
    return bad;
}
