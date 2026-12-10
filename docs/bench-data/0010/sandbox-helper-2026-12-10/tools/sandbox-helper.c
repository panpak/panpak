/* PROTOTYPE of 2026-12-10, never published: Panpak's sandbox helper, /usr/libexec/panpak/sandbox-helper (named "the door" until 2026-12-10, door.c), installed by root.
 * The only program an AppArmor profile of Panpak attaches to. In this order, and exit 1 if a step fails:
 *   1. prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
 *   2. a fixed seccomp filter: the new mount API (open_tree, move_mount, fsopen, fsconfig, fsmount, fspick, mount_setattr,
 *      open_tree_attr) gets ENOSYS, also with the x32 bit on x86_64. A call of another architecture (the 32-bit ABI) gets EPERM,
 *      as in Panpak's own filter (panpak-core/src/seccomp.rs). Everything else is allowed. ENOSYS and not EPERM: bubblewrap
 *      0.13 uses mount_setattr and goes back to mount(2) only on ENOSYS;
 *   3. execve("/usr/bin/bwrap", argv, envp): a constant path, the arguments as they are.
 * Build: zig cc -target x86_64-linux-musl -static -O2 -Wall -Wextra -o sandbox-helper sandbox-helper.c */
#include <errno.h>
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <unistd.h>

#if defined(__x86_64__)
#define NATIVE_ARCH AUDIT_ARCH_X86_64
#define X32_BIT 0x40000000u
#elif defined(__aarch64__)
#define NATIVE_ARCH AUDIT_ARCH_AARCH64
#else
#error "the sandbox helper covers x86_64 and aarch64 only"
#endif

/* The numbers are the same on every architecture since Linux 5.1 (the common table from 424 on). */
#define NR_OPEN_TREE 428u
#define NR_MOVE_MOUNT 429u
#define NR_FSOPEN 430u
#define NR_FSCONFIG 431u
#define NR_FSMOUNT 432u
#define NR_FSPICK 433u
#define NR_MOUNT_SETATTR 442u
#define NR_OPEN_TREE_ATTR 467u

#define LD_ARCH BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, arch))
#define LD_NR BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr))
/* A compare at position i (0-based, of N) jumps to the ENOSYS return, which is 1 + (N - 1 - i) further on. */
#define IS(nr, i, n) BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, (nr), (unsigned char)(1 + (n) - 1 - (i)), 0)

#if defined(__x86_64__)
#define N 16
#else
#define N 8
#endif

static struct sock_filter prog[] = {
    LD_ARCH,
    BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, NATIVE_ARCH, 1, 0),
    BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EPERM),
    LD_NR,
    IS(NR_OPEN_TREE, 0, N),
    IS(NR_MOVE_MOUNT, 1, N),
    IS(NR_FSOPEN, 2, N),
    IS(NR_FSCONFIG, 3, N),
    IS(NR_FSMOUNT, 4, N),
    IS(NR_FSPICK, 5, N),
    IS(NR_MOUNT_SETATTR, 6, N),
    IS(NR_OPEN_TREE_ATTR, 7, N),
#if defined(__x86_64__)
    IS(X32_BIT | NR_OPEN_TREE, 8, N),
    IS(X32_BIT | NR_MOVE_MOUNT, 9, N),
    IS(X32_BIT | NR_FSOPEN, 10, N),
    IS(X32_BIT | NR_FSCONFIG, 11, N),
    IS(X32_BIT | NR_FSMOUNT, 12, N),
    IS(X32_BIT | NR_FSPICK, 13, N),
    IS(X32_BIT | NR_MOUNT_SETATTR, 14, N),
    IS(X32_BIT | NR_OPEN_TREE_ATTR, 15, N),
#endif
    BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
    BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | ENOSYS),
};

static void fail(const char *what) {
  const char *e = strerror(errno);
  const char *p = "panpak sandbox-helper: ";
  (void)!write(2, p, strlen(p));
  (void)!write(2, what, strlen(what));
  (void)!write(2, ": ", 2);
  (void)!write(2, e, strlen(e));
  (void)!write(2, "\n", 1);
}

int main(int argc, char **argv, char **envp) {
  (void)argc;
  struct sock_fprog fprog = {.len = sizeof(prog) / sizeof(prog[0]), .filter = prog};
  if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0) {
    fail("cannot set no_new_privs");
    return 1;
  }
  if (syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER, 0, &fprog) != 0) {
    fail("cannot add the seccomp filter");
    return 1;
  }
  execve("/usr/bin/bwrap", argv, envp);
  fail("cannot run /usr/bin/bwrap");
  return 1;
}
