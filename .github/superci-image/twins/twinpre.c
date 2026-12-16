// Preloaded into twins only: answers as the x64 machine the job believes it is on, then leaves LD_PRELOAD as it was
// so x64 children never try to load it.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/utsname.h>
static const char *CPUINFO = "/run/twin/cpuinfo";
extern char **environ;
// In place: bash and others read main's envp, the same array, not a copy setenv would make.
__attribute__((constructor)) static void leave(void) {
  const char *keep = NULL;
  for (char **e = environ; *e; e++) if (!strncmp(*e, "TWIN_PRELOAD_WAS=", 17)) keep = *e + 17;
  if (!keep) return;
  char *restored = NULL;
  if (*keep) { restored = malloc(strlen(keep) + 12); strcpy(restored, "LD_PRELOAD="); strcat(restored, keep); }
  char **out = environ;
  for (char **e = environ; *e; e++) {
    if (!strncmp(*e, "TWIN_PRELOAD_WAS=", 17)) continue;
    if (!strncmp(*e, "LD_PRELOAD=", 11)) { if (restored) *out++ = restored; continue; }
    *out++ = *e;
  }
  *out = NULL;
}
int uname(struct utsname *u) {
  static int (*real)(struct utsname *);
  if (!real) real = dlsym(RTLD_NEXT, "uname");
  int r = real(u);
  if (r == 0) strcpy(u->machine, "x86_64");
  return r;
}
static const char *swap(const char *p) { return p && strcmp(p, "/proc/cpuinfo") == 0 ? CPUINFO : p; }
#define OPEN(name) int name(const char *p, int f, ...) { static int (*real)(const char *, int, ...); \
  if (!real) real = dlsym(RTLD_NEXT, #name); va_list a; va_start(a, f); int m = va_arg(a, int); va_end(a); return real(swap(p), f, m); }
OPEN(open) OPEN(open64)
#define OPENAT(name) int name(int d, const char *p, int f, ...) { static int (*real)(int, const char *, int, ...); \
  if (!real) real = dlsym(RTLD_NEXT, #name); va_list a; va_start(a, f); int m = va_arg(a, int); va_end(a); return real(d, swap(p), f, m); }
OPENAT(openat) OPENAT(openat64)
FILE *fopen(const char *p, const char *m) { static FILE *(*real)(const char *, const char *); if (!real) real = dlsym(RTLD_NEXT, "fopen"); return real(swap(p), m); }
FILE *fopen64(const char *p, const char *m) { static FILE *(*real)(const char *, const char *); if (!real) real = dlsym(RTLD_NEXT, "fopen64"); return real(swap(p), m); }
