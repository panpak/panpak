/* Test 5 of the maintainer's test plan for libglvnd: a program that needs only libOpenGL.so.0 opens libGL.so.1 with dlopen, then prints the path of every
   loaded object whose name starts with libGL, libOpenGL or libEGL, as the loader mapped it. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <link.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <limits.h>
extern const unsigned char *glGetString(unsigned int);
static int show(struct dl_phdr_info *i, size_t s, void *d) {
  (void)s; (void)d;
  const char *b = strrchr(i->dlpi_name, '/');
  b = b ? b + 1 : i->dlpi_name;
  if (!strncmp(b, "libGL", 5) || !strncmp(b, "libOpenGL", 9) || !strncmp(b, "libEGL", 6)) { char r[PATH_MAX]; printf("loaded %s -> %s\n", i->dlpi_name, realpath(i->dlpi_name, r) ? r : "(realpath failed)"); }
  return 0;
}
int main(void) {
  /* A reference to libOpenGL, so that it is in DT_NEEDED and loaded. */
  volatile void *p = (void *)glGetString;
  (void)p;
  void *h = dlopen("libGL.so.1", RTLD_NOW);
  printf("dlopen libGL.so.1: %s\n", h ? "ok" : dlerror());
  dl_iterate_phdr(show, NULL);
  return h ? 0 : 1;
}
