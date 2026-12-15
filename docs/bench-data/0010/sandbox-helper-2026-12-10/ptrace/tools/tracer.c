// SPDX-License-Identifier: MIT OR Apache-2.0
// The minimal tracer check of 2026-12-10. Forks; the child asks to be traced by its parent (PTRACE_TRACEME) and runs the
// target; the parent waits for the stop that follows a successful exec, prints the label and the state of the child read
// from /proc, then kills it. With --stops N the parent lets the child go on (PTRACE_CONT, no signal) to the next exec stop,
// up to N stops. It never reads or writes the memory or the registers of the child.
// Usage: tracer [--stops N] <target> [arguments...]
#define _GNU_SOURCE
#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ptrace.h>
#include <sys/wait.h>
#include <unistd.h>

static void show_file(pid_t pid, const char *name) {
  char path[64], buf[4096];
  snprintf(path, sizeof path, "/proc/%d/%s", pid, name);
  FILE *f = fopen(path, "r");
  if (!f) { printf("  %s: cannot open: %s\n", name, strerror(errno)); return; }
  size_t n = fread(buf, 1, sizeof buf - 1, f);
  fclose(f);
  buf[n] = 0;
  if (n && buf[n - 1] == '\n') buf[n - 1] = 0;
  printf("  %s: %s\n", name, buf);
}

static void show_state(pid_t pid) {
  char path[64], line[512];
  snprintf(path, sizeof path, "/proc/%d/exe", pid);
  ssize_t k = readlink(path, line, sizeof line - 1);
  printf("  exe: %s\n", k < 0 ? strerror(errno) : (line[k] = 0, line));
  show_file(pid, "attr/apparmor/current");
  snprintf(path, sizeof path, "/proc/%d/status", pid);
  FILE *f = fopen(path, "r");
  if (!f) { printf("  status: cannot open: %s\n", strerror(errno)); return; }
  while (fgets(line, sizeof line, f))
    if (!strncmp(line, "Uid:", 4) || !strncmp(line, "CapEff:", 7) || !strncmp(line, "NoNewPrivs:", 11) ||
        !strncmp(line, "Seccomp:", 8) || !strncmp(line, "Seccomp_filters:", 16) || !strncmp(line, "TracerPid:", 10))
      printf("  %s", line);
  fclose(f);
}

int main(int argc, char **argv) {
  int stops = 1, first = 1;
  if (argc > 2 && !strcmp(argv[1], "--stops")) { stops = atoi(argv[2]); first = 3; }
  if (first >= argc || stops < 1) { fprintf(stderr, "usage: tracer [--stops N] <target> [arguments...]\n"); return 2; }
  setvbuf(stdout, NULL, _IONBF, 0);
  printf("tracer %d, target %s\n", getpid(), argv[first]);
  pid_t pid = fork();
  if (pid < 0) { perror("fork"); return 1; }
  if (pid == 0) {
    if (ptrace(PTRACE_TRACEME, 0, NULL, NULL) != 0) { printf("child: PTRACE_TRACEME: %s\n", strerror(errno)); _exit(126); }
    execv(argv[first], &argv[first]);
    printf("child: execv: %s (errno %d)\n", strerror(errno), errno);
    _exit(127);
  }
  for (int seen = 0;;) {
    int st;
    if (waitpid(pid, &st, 0) < 0) { perror("waitpid"); return 1; }
    if (WIFEXITED(st)) { printf("child %d exited with %d (no exec stop: the exec failed or the program ended)\n", pid, WEXITSTATUS(st)); return 0; }
    if (WIFSIGNALED(st)) { printf("child %d killed by signal %d\n", pid, WTERMSIG(st)); return 0; }
    if (!WIFSTOPPED(st)) continue;
    int sig = WSTOPSIG(st);
    if (sig != SIGTRAP) { printf("child %d stopped by signal %d, passed on\n", pid, sig); ptrace(PTRACE_CONT, pid, NULL, (void *)(long)sig); continue; }
    seen++;
    printf("exec stop %d of child %d:\n", seen, pid);
    show_state(pid);
    if (seen >= stops) break;
    if (ptrace(PTRACE_CONT, pid, NULL, NULL) != 0) { perror("PTRACE_CONT"); break; }
  }
  kill(pid, SIGKILL);
  int st;
  waitpid(pid, &st, 0);
  printf("child %d killed by the tracer\n", pid);
  return 0;
}
