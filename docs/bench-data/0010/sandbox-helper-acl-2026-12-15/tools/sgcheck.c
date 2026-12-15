/* Prototype for the test of 15/12 (not Panpak code): a setgid program (root:panpak 2755) that reads the membership of the caller in the
   group panpak from the user database at each start, then drops the group. Prints what it saw. Argument "sleep N": waits N s first. */
#include <grp.h>
#define _GNU_SOURCE
#include <pwd.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(int argc, char **argv) {
    gid_t r, e, s;
    getresgid(&r, &e, &s);
    struct group *g = getgrnam("panpak");
    if (!g) { puts("sgcheck: no group panpak"); return 2; }
    gid_t pg = g->gr_gid;
    struct passwd *pw = getpwuid(getuid());
    int n = 64; gid_t list[64]; int member = 0;
    if (pw && getgrouplist(pw->pw_name, pw->pw_gid, list, &n) >= 0)
        for (int i = 0; i < n; i++) if (list[i] == pg) member = 1;
    printf("sgcheck: uid=%d user=%s rgid=%d egid=%d panpak=%d setgid-applied=%s member-in-db=%s\n", getuid(), pw ? pw->pw_name : "?",
           r, e, pg, e == pg ? "yes" : "no", member ? "yes" : "no");
    if (argc > 2 && !strcmp(argv[1], "sleep")) sleep(atoi(argv[2]));
    if (e != pg) { puts("sgcheck: REFUSED (the setgid bit did not apply: traced, no_new_privs, or no bit)"); return 1; }
    if (!member) { puts("sgcheck: REFUSED (not a member in the user database)"); return 1; }
    if (setresgid(r, r, r) != 0) { perror("setresgid"); return 1; }
    getresgid(&r, &e, &s);
    printf("sgcheck: ACCEPTED, group dropped: rgid=%d egid=%d sgid=%d\n", r, e, s);
    return 0;
}
