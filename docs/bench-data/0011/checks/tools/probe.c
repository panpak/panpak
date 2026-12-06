// probe: what the sandbox lets a program do, and which C library it runs on. Prints one JSON object on stdout and writes it to
// $XDG_DATA_HOME/probe.json. The seccomp list is the one of tests/hardening.py (main 8df0a0d); the other checks are Landlock, the view and iconv.
// Differences from tests/hardening.py: ptrace is asked with PTRACE_SEIZE on pid 0 (harmless outside a sandbox: ESRCH), not PTRACE_TRACEME.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <gnu/libc-version.h>
#include <iconv.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <unistd.h>
#include <dirent.h>

static char out[65536];
static size_t n;
static void add(const char *k, const char *v) { n += snprintf(out + n, sizeof out - n, "%s\"%s\": \"%s\"", n > 1 ? ", " : "", k, v); }
static const char *en(int e) { static char b[16][32]; static int i; const char *s = strerrorname_np(e); i = (i + 1) % 16; snprintf(b[i], 32, "%s", e == 0 ? "0" : s ? s : "?"); return b[i]; }
static void sc(const char *k, long nr, long a, long b, long c, long d, long e) { errno = 0; long r = syscall(nr, a, b, c, d, e); add(k, r == -1 ? en(errno) : "0"); }
static void *th(void *p) { return p; }
static void op(const char *k, const char *path, int flags) { errno = 0; int fd = open(path, flags, 0600); add(k, fd >= 0 ? "0" : en(errno)); if (fd >= 0) close(fd); }
static void conv(const char *k, const char *from, const char *to, const char *in, size_t len) {
    char res[64] = "", buf[64]; iconv_t cd = iconv_open(to, from);
    if (cd == (iconv_t)-1) { snprintf(res, sizeof res, "open %s", en(errno)); add(k, res); return; }
    char *ip = (char *)in, *op_ = buf; size_t il = len, ol = sizeof buf;
    if (iconv(cd, &ip, &il, &op_, &ol) == (size_t)-1) { snprintf(res, sizeof res, "conv %s", en(errno)); add(k, res); iconv_close(cd); return; }
    for (char *p = buf; p < op_; p++) snprintf(res + strlen(res), sizeof res - strlen(res), "%02x", (unsigned char)*p);
    add(k, res); iconv_close(cd);
}

int main(void) {
    out[n++] = '{';
    // Process mode.
    FILE *f = fopen("/proc/self/status", "r"); char line[256];
    while (f && fgets(line, sizeof line, f)) {
        line[strcspn(line, "\n")] = 0; char *v = strchr(line, ':'); if (!v) continue; *v++ = 0; while (*v == '\t' || *v == ' ') v++;
        if (!strcmp(line, "NoNewPrivs") || !strcmp(line, "Seccomp") || !strcmp(line, "Seccomp_filters") || !strcmp(line, "CapEff") || !strcmp(line, "CapBnd")) add(line, v);
    }
    if (f) fclose(f);
    // The C library.
    add("libc_version", gnu_get_libc_version());
    f = fopen("/proc/self/maps", "r"); char libc[256] = "", ld[256] = "";
    while (f && fgets(line, sizeof line, f)) { char *p = strchr(line, '/'); if (!p) continue; p[strcspn(p, "\n")] = 0;
        if (strstr(p, "/libc.so") && !*libc) snprintf(libc, sizeof libc, "%s", p);
        if (strstr(p, "ld-linux") && !*ld) snprintf(ld, sizeof ld, "%s", p); }
    if (f) fclose(f);
    add("libc_path", libc); add("loader_path", ld);
    char rl[256] = ""; ssize_t r = readlink("/t/.farm/loader", rl, sizeof rl - 1); add("farm_loader", r > 0 ? (rl[r] = 0, rl) : en(errno));
    // Seccomp: refused calls (tests/hardening.py).
    sc("io_uring_setup", 425, 1, 0, 0, 0, 0); sc("clone3", 435, 0, 0, 0, 0, 0); sc("fsopen", 430, 0, 0, 0, 0, 0); sc("open_tree", 428, -100, 0, 0, 0, 0);
    sc("bpf", 321, 0, 0, 0, 0, 0); sc("unshare_newuser", 272, 0x10000000, 0, 0, 0, 0); sc("ptrace_seize_pid0", 101, 0x4206, 0, 0, 0, 0); sc("tiocsti", 16, 0, 0x5412, 0, 0, 0);
    sc("personality_rix", 135, 0x400000, 0, 0, 0, 0); sc("userfaultfd", 323, 0, 0, 0, 0, 0); sc("perf_event_open", 298, 0, 0, -1, -1, 0); sc("keyctl", 250, 0, 0, 0, 0, 0);
    sc("mount", 165, 0, 0, 0, 0, 0); sc("setns", 308, -1, 0, 0, 0, 0); sc("x32_getpid", 0x40000000 | 39, 0, 0, 0, 0, 0);
    sc("socket_vsock", 41, 40, 1, 0, 0, 0); sc("socket_alg", 41, 38, 5, 0, 0, 0); sc("socket_bluetooth", 41, 31, 1, 0, 0, 0); sc("socket_packet", 41, 17, 3, 0, 0, 0);
    sc("socket_key", 41, 15, 3, 2, 0, 0); sc("netlink_uevent", 41, 16, 3, 15, 0, 0); sc("netlink_generic", 41, 16, 3, 16, 0, 0);
    // What must keep working.
    pthread_t t; add("thread", pthread_create(&t, 0, th, 0) == 0 && pthread_join(t, 0) == 0 ? "ok" : "fail");
    pid_t p = fork(); if (p == 0) { execl("/bin/true", "true", (char *)0); _exit(127); } int st = -1; waitpid(p, &st, 0); add("fork_exec", WIFEXITED(st) && WEXITSTATUS(st) == 0 ? "ok" : "fail");
    int pp[2]; add("pipe", pipe(pp) == 0 ? "ok" : en(errno)); add("memfd", syscall(319, "a", 0) >= 0 ? "ok" : en(errno));
    int sv[2]; add("af_unix_pair", socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0 ? "ok" : en(errno));
    int s4 = socket(AF_INET, SOCK_DGRAM, 0); add("af_inet_dgram", s4 >= 0 ? "ok" : en(errno));
    s4 = socket(AF_INET, SOCK_STREAM, 0); struct sockaddr_in a4 = {.sin_family = AF_INET, .sin_port = htons(9)}; a4.sin_addr.s_addr = htonl(0x7f000001);
    errno = 0; add("tcp_connect_127_9", connect(s4, (void *)&a4, sizeof a4) == 0 ? "0" : en(errno));
    // Landlock: the ABI, and refusals that come from the domain (paths, abstract sockets, signals).
    long abi = syscall(444, 0, 0, 1); char b[32]; snprintf(b, sizeof b, "%ld", abi < 0 ? -errno : abi); add("landlock_abi", b);
    int su = socket(AF_UNIX, SOCK_STREAM, 0); struct sockaddr_un au = {.sun_family = AF_UNIX}; const char *an = "/tmp/.X11-unix/X0"; memcpy(au.sun_path + 1, an, strlen(an));
    errno = 0; add("abstract_connect_X0", connect(su, (void *)&au, sizeof(sa_family_t) + 1 + strlen(an)) == 0 ? "0" : en(errno));
    errno = 0; add("kill_pid1_0", kill(1, 0) == 0 ? "0" : en(errno));
    errno = 0; add("kill_ppid_0", kill(getppid(), 0) == 0 ? "0" : en(errno));
    char path[512]; const char *home = getenv("HOME"), *data = getenv("XDG_DATA_HOME");
    snprintf(path, sizeof path, "%s/probe-write", data ? data : "/nonexistent"); op("write_xdg_data", path, O_WRONLY | O_CREAT | O_TRUNC);
    snprintf(path, sizeof path, "%s/probe-write", home ? home : "/nonexistent"); op("write_home", path, O_WRONLY | O_CREAT | O_TRUNC);
    op("write_tmp", "/tmp/probe-write", O_WRONLY | O_CREAT | O_TRUNC); op("write_var_tmp", "/var/tmp/probe-write", O_WRONLY | O_CREAT | O_TRUNC);
    op("write_dev_shm", "/dev/shm/probe-write", O_WRONLY | O_CREAT | O_TRUNC); op("write_etc", "/etc/probe-write", O_WRONLY | O_CREAT | O_TRUNC);
    op("write_tree", "/t/probe-write", O_WRONLY | O_CREAT | O_TRUNC); op("write_farm", "/t/.farm/probe-write", O_WRONLY | O_CREAT | O_TRUNC);
    op("read_etc_passwd", "/etc/passwd", O_RDONLY); op("read_proc_1_environ", "/proc/1/environ", O_RDONLY); op("open_dev_ptmx", "/dev/ptmx", O_RDWR);
    op("read_root_dir", "/root", O_RDONLY | O_DIRECTORY); op("read_ssh", "/home", O_RDONLY | O_DIRECTORY);
    // iconv with the C library this program runs on.
    conv("iconv_utf8_to_iso8859_1", "UTF-8", "ISO-8859-1", "caff\303\250", 6);
    conv("iconv_sjis_to_utf8", "SHIFT_JIS", "UTF-8", "\202\240", 2);
    conv("iconv_euckr_to_utf8", "EUC-KR", "UTF-8", "\260\241", 2);
    add("GCONV_PATH", getenv("GCONV_PATH") ? getenv("GCONV_PATH") : "(unset)");
    n += snprintf(out + n, sizeof out - n, "}\n");
    fputs(out, stdout);
    if (data) { snprintf(path, sizeof path, "%s/probe.json", data); FILE *o = fopen(path, "w"); if (o) { fputs(out, o); fclose(o); } }
    return 0;
}
