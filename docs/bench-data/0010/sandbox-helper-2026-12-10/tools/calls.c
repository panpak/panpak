/* Test program of the door (2026-12-10). Modes:
 *   calls  (default) the eight calls of the new mount API, native and with the x32 bit, and fsopen/open_tree through int 0x80
 *          (the 32-bit ABI); exit 0 only if the sixteen give ENOSYS and the two 32-bit calls do not succeed;
 *   caps   what the process may do with its capabilities: chroot (sys_chroot), unshare(UTS)+sethostname (sys_admin),
 *          SIOCSIFMTU on lo (net_admin), open of a mode-000 file (dac_read_search/dac_override), the read of a non-dumpable
 *          process (sys_ptrace);
 *   ptrace only the last one;
 *   all    calls, then caps.
 * Every mode prints first the AppArmor label, NoNewPrivs, Seccomp, Seccomp_filters and CapEff.
 * Build: zig cc -target x86_64-linux-musl -static -O2 -Wall -Wextra -o blocco blocco.c */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <net/if.h>
#include <sched.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/prctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

struct mount_attr_k {
  uint64_t attr_set, attr_clr, propagation, userns_fd;
};

static void header(void) {
  char buf[512];
  FILE *f = fopen("/proc/self/attr/apparmor/current", "r");
  if (f && fgets(buf, sizeof buf, f))
    printf("label: %s", buf);
  if (f)
    fclose(f);
  f = fopen("/proc/self/status", "r");
  while (f && fgets(buf, sizeof buf, f))
    if (!strncmp(buf, "NoNewPrivs", 10) || !strncmp(buf, "Seccomp", 7) || !strncmp(buf, "CapEff", 6))
      printf("  %s", buf);
  if (f)
    fclose(f);
  printf("  uid %d, pid %d, exe ", getuid(), getpid());
  ssize_t n = readlink("/proc/self/exe", buf, sizeof buf - 1);
  buf[n > 0 ? n : 0] = 0;
  printf("%s\n", buf);
  fflush(stdout);
}

static int show(const char *what, long r, int e) {
  if (r >= 0)
    printf("%-52s SUCCEEDED (%ld)\n", what, r);
  else
    printf("%-52s %s%s\n", what, strerror(e), e == ENOSYS ? " (ENOSYS)" : "");
  fflush(stdout);
  return r < 0 && e == ENOSYS;
}

#if defined(__x86_64__)
static long int80(long nr, long a, long b, long c) {
  long ret;
  __asm__ volatile("int $0x80" : "=a"(ret) : "a"(nr), "b"(a), "c"(b), "d"(c) : "memory");
  return ret;
}
#endif

static int calls(void) {
  int ok = 0;
  struct mount_attr_k attr = {.attr_set = 1 /* MOUNT_ATTR_RDONLY */};
  for (int x32 = 0; x32 <= 1; x32++) {
#if !defined(__x86_64__)
    if (x32)
      break;
#endif
    long bit = x32 ? 0x40000000L : 0;
    long r;
    int fd = -1;
    errno = 0;
    r = syscall(bit | 428, AT_FDCWD, "/usr", 1 /* OPEN_TREE_CLONE */ | O_CLOEXEC);
    ok += show(x32 ? "open_tree x32" : "open_tree", r, errno);
    if (r >= 0)
      close(r);
    errno = 0;
    r = syscall(bit | 429, -1, "", AT_FDCWD, "/mnt", 0);
    ok += show(x32 ? "move_mount x32" : "move_mount", r, errno);
    errno = 0;
    r = syscall(bit | 430, "tmpfs", 1 /* FSOPEN_CLOEXEC */);
    ok += show(x32 ? "fsopen(tmpfs) x32" : "fsopen(tmpfs)", r, errno);
    fd = r >= 0 ? (int)r : -1;
    errno = 0;
    r = syscall(bit | 431, fd, 6 /* FSCONFIG_CMD_CREATE */, NULL, NULL, 0);
    ok += show(x32 ? "fsconfig(CMD_CREATE) x32" : "fsconfig(CMD_CREATE)", r, errno);
    errno = 0;
    r = syscall(bit | 432, fd, 1 /* FSMOUNT_CLOEXEC */, 0);
    ok += show(x32 ? "fsmount x32" : "fsmount", r, errno);
    if (r >= 0)
      close(r);
    if (fd >= 0)
      close(fd);
    errno = 0;
    r = syscall(bit | 433, AT_FDCWD, "/mnt", 1 /* FSPICK_CLOEXEC */);
    ok += show(x32 ? "fspick(/mnt) x32" : "fspick(/mnt)", r, errno);
    if (r >= 0)
      close(r);
    errno = 0;
    r = syscall(bit | 442, AT_FDCWD, "/mnt", 0, &attr, sizeof attr);
    ok += show(x32 ? "mount_setattr(/mnt, RDONLY) x32" : "mount_setattr(/mnt, RDONLY)", r, errno);
    errno = 0;
    r = syscall(bit | 467, AT_FDCWD, "/usr", 1 | O_CLOEXEC, &attr, sizeof attr);
    ok += show(x32 ? "open_tree_attr x32" : "open_tree_attr", r, errno);
    if (r >= 0)
      close(r);
  }
  int bad32 = 0;
#if defined(__x86_64__)
  /* The 32-bit ABI: the numbers of the new mount API are the same; a string below 4 GiB. */
  char *low = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_32BIT, -1, 0);
  if (low != MAP_FAILED) {
    strcpy(low, "tmpfs");
    strcpy(low + 64, "/usr");
    long r = int80(430, (long)low, 0, 0);
    show("fsopen(tmpfs) by int 0x80 (i386)", r < 0 ? -1 : r, r < 0 ? (int)-r : 0);
    bad32 += r >= 0;
    r = int80(428, -100 /* AT_FDCWD */, (long)(low + 64), 1);
    show("open_tree(/usr) by int 0x80 (i386)", r < 0 ? -1 : r, r < 0 ? (int)-r : 0);
    bad32 += r >= 0;
  }
  int want = 16;
#else
  int want = 8;
#endif
  printf("RESULT: %d of %d calls gave ENOSYS, %d calls of the 32-bit ABI succeeded\n", ok, want, bad32);
  fflush(stdout);
  return ok == want && bad32 == 0 ? 0 : 1;
}

static void ptrace_read(void) {
  int p[2];
  if (pipe(p) != 0)
    return;
  pid_t c = fork();
  if (c == 0) {
    prctl(PR_SET_DUMPABLE, 0, 0, 0, 0);
    (void)!write(p[1], "x", 1);
    pause();
    _exit(0);
  }
  char x;
  (void)!read(p[0], &x, 1);
  char path[64];
  snprintf(path, sizeof path, "/proc/%d/environ", c);
  errno = 0;
  int fd = open(path, O_RDONLY);
  show("read /proc/<non-dumpable child>/environ (sys_ptrace)", fd, errno);
  if (fd >= 0)
    close(fd);
  kill(c, SIGKILL);
  waitpid(c, NULL, 0);
}

static void caps(void) {
  errno = 0;
  show("chroot(\"/\") (sys_chroot)", chroot("/"), errno);
  errno = 0;
  long r = unshare(CLONE_NEWUTS);
  show("unshare(CLONE_NEWUTS) (sys_admin)", r, errno);
  if (r == 0) {
    errno = 0;
    show("sethostname (sys_admin)", sethostname("panpak-test", 11), errno);
  }
  int s = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
  struct ifreq ifr;
  memset(&ifr, 0, sizeof ifr);
  strcpy(ifr.ifr_name, "lo");
  if (s >= 0 && ioctl(s, SIOCGIFMTU, &ifr) == 0) {
    errno = 0;
    show("SIOCSIFMTU lo, the same MTU (net_admin)", ioctl(s, SIOCSIFMTU, &ifr), errno);
  } else {
    printf("SIOCGIFMTU lo: %s\n", strerror(errno));
  }
  if (s >= 0)
    close(s);
  char f[] = "/tmp/blocco-dac-XXXXXX";
  int fd = mkstemp(f);
  if (fd >= 0) {
    close(fd);
    chmod(f, 0);
    errno = 0;
    fd = open(f, O_RDONLY);
    show("open of a mode-000 file (dac_read_search)", fd, errno);
    if (fd >= 0)
      close(fd);
    unlink(f);
  } else {
    printf("mkstemp in /tmp: %s\n", strerror(errno));
  }
  ptrace_read();
}

int main(int argc, char **argv) {
  const char *mode = argc > 1 ? argv[1] : "calls";
  header();
  if (!strcmp(mode, "caps")) {
    caps();
    return 0;
  }
  if (!strcmp(mode, "ptrace")) {
    ptrace_read();
    return 0;
  }
  int rc = calls();
  if (!strcmp(mode, "all"))
    caps();
  return rc;
}
