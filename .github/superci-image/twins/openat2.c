/* openat2(2) for x64 programs in containers of a Mac's x64 jobs: Rosetta has none (ENOSYS), and Ubuntu 26.04's GNU tar
 * extracts through it, with no way back ("Cannot mkdir: Function not implemented"), as actions/cache's tar does in a
 * container job. Preloaded in such containers by the job's runc: an openat2 that gets ENOSYS is done again as openat,
 * with its flags and mode (its resolve rules, which openat has none of, as tar before openat2 ran without them). */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <sys/syscall.h>
#include <unistd.h>

#ifndef SYS_openat2
#define SYS_openat2 437
#endif

struct how { uint64_t flags, mode, resolve; };

static long (*real_syscall)(long, ...);

long syscall(long n, ...) {
  va_list ap;
  va_start(ap, n);
  long a = va_arg(ap, long), b = va_arg(ap, long), c = va_arg(ap, long), d = va_arg(ap, long), e = va_arg(ap, long), f = va_arg(ap, long);
  va_end(ap);
  if (!real_syscall) real_syscall = (long (*)(long, ...))dlsym(RTLD_NEXT, "syscall");
  long r = real_syscall(n, a, b, c, d, e, f);
  if (n == SYS_openat2 && r == -1 && errno == ENOSYS && c) {
    const struct how *h = (const struct how *)c;
    return real_syscall(SYS_openat, a, b, (long)h->flags, (long)h->mode);
  }
  return r;
}

/* (glibc's own wrapper, where it has one: the same.) */
struct open_how;
int openat2(int dirfd, const char *path, const struct open_how *how, size_t size) {
  return (int)syscall(SYS_openat2, (long)dirfd, (long)path, (long)how, (long)size);
}
