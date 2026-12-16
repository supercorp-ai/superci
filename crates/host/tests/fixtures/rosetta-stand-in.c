/* A stand-in for a Mac's Rosetta, for the host's tests on an x64 computer: superci-init registers it as it registers
 * Rosetta (binfmt, flags POCF), so every x64 program (EI_ABIVERSION 0) is handed to it. It runs each one natively: a
 * copy with EI_ABIVERSION 2, which neither Rosetta's entry (0) nor the twins' (1) matches, so the copy is not handed
 * back. The copy is a file of the program's own name (programs such as uutils' coreutils check the name they run as),
 * made once per file in a memory filesystem (/run's or /dev/shm's), never on a disk (a disk being made, whose tools
 * run in a chroot); else in memory alone. Built static, and marked 2 itself, by the test.
 *   argv: this program, the program's path, its own argv[0], its arguments (P); its file open at AT_EXECFD (O). */
#define _GNU_SOURCE
#include <sys/auxv.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/vfs.h>
#include <fcntl.h>
#include <libgen.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

extern char **environ;

/* A folder for the copies, on a memory filesystem: none (empty) where neither is one. */
static const char *copies(void) {
  struct statfs fs;
  if (statfs("/run", &fs) == 0 && fs.f_type == 0x01021994) return "/run/rosetta-stand-in";
  if (statfs("/dev/shm", &fs) == 0 && fs.f_type == 0x01021994) return "/dev/shm/rosetta-stand-in";
  return "";
}

static int put(int to, const char *bytes, off_t size) {
  for (off_t at = 0; at < size;) {
    ssize_t n = write(to, bytes + at, size - at);
    if (n <= 0) return -1;
    at += n;
  }
  return 0;
}

int main(int argc, char **argv) {
  if (argc < 3) { fprintf(stderr, "rosetta stand-in: no program\n"); return 127; }
  int fd = (int)getauxval(AT_EXECFD);
  struct stat st;
  if (fstat(fd, &st) != 0) { perror("rosetta stand-in: its file"); return 127; }
  char *bytes = mmap(NULL, st.st_size, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0);
  if (bytes == MAP_FAILED) { perror("rosetta stand-in: read"); return 127; }
  bytes[8] = 2;
  char name[4096], dir[4096], path[8192];
  strncpy(name, argv[1], sizeof name - 1);
  name[sizeof name - 1] = 0;
  const char *top = copies();
  snprintf(dir, sizeof dir, "%s/%llx-%llx-%llx", top, (unsigned long long)st.st_dev, (unsigned long long)st.st_ino, (unsigned long long)st.st_mtime);
  snprintf(path, sizeof path, "%s/%s", dir, basename(name));
  struct stat made;
  int ready = *top && stat(path, &made) == 0 && made.st_size == st.st_size;
  if (*top && !ready) {
    mkdir(top, 0755);
    mkdir(dir, 0755);
    char part[8300];
    snprintf(part, sizeof part, "%s.%d", path, getpid());
    int to = open(part, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0755);
    ready = to >= 0 && put(to, bytes, st.st_size) == 0 && close(to) == 0 && rename(part, path) == 0;
  }
  if (!ready) {
    /* (No memory filesystem to write in: a copy in memory alone.) */
    int copy = memfd_create(basename(name), 0);
    if (put(copy, bytes, st.st_size) != 0) { perror("rosetta stand-in: copy"); return 127; }
    fexecve(copy, argv + 2, environ);
    perror("rosetta stand-in: exec");
    return 127;
  }
  execve(path, argv + 2, environ);
  perror("rosetta stand-in: exec");
  return 127;
}
