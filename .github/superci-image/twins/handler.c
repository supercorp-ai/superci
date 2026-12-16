// binfmt handler (registered with P and F): argv = [handler, file, argv0, args...].
// Registered only for x64 ELF files marked as twinnable (e_ident[EI_ABIVERSION] = 1, set when the disk is made):
// the file listed in /.twin/table runs as its arm64 twin. Unmarked files never come here: Rosetta's own entry runs them.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <limits.h>
#define ROSETTA "/run/rosetta/rosetta"
#include <sys/wait.h>
#include <fcntl.h>
/* Run x64 `prog` (argv as given) under Rosetta, its stdout into `out` (made whole, then renamed in). */
static int x64_to(const char *out, char *const av[]) {
  char tmp[PATH_MAX]; snprintf(tmp, sizeof tmp, "%s.%d", out, (int)getpid());
  int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644); if (fd < 0) return -1;
  pid_t p = fork();
  if (p == 0) { dup2(fd, 1); int nul = open("/dev/null", O_WRONLY); if (nul >= 0) dup2(nul, 2); unsetenv("LD_PRELOAD"); execv(ROSETTA, av); _exit(127); }
  close(fd); int st = 0; if (p < 0 || waitpid(p, &st, 0) < 0 || !WIFEXITED(st) || WEXITSTATUS(st)) { unlink(tmp); return -1; }
  return rename(tmp, out);
}
/* What x64 gcc on Rosetta resolves -march=native and -mtune=native to: once, into /run/twin. */
static void native(const char *gcc, char *march, char *mtune, size_t n) {
  if (access("/run/twin/native", R_OK)) {
    char *av[] = {"gcc", (char *)gcc, "-march=native", "-mtune=native", "-Q", "--help=target", NULL};
    x64_to("/run/twin/native", av);
  }
  FILE *f = fopen("/run/twin/native", "r"); char l[512];
  while (f && fgets(l, sizeof l, f)) {
    char k[64], v[128];
    if (sscanf(l, " %63s %127s", k, v) == 2) {
      if (!strcmp(k, "-march=")) snprintf(march, n, "-march=%s", v);
      else if (!strcmp(k, "-mtune=")) snprintf(mtune, n, "-mtune=%s", v);
    }
  }
  if (f) fclose(f);
}
int main(int argc, char **argv) {
  if (access("/run/twin/cpuinfo", R_OK)) { char *av[] = {"cpuinfo", "/.twin/cpuinfo-x64", NULL}; x64_to("/run/twin/cpuinfo", av); }
  if (argc < 3) return 127;
  char real[PATH_MAX];
  const char *file = argv[1];
  if (realpath(file, real)) {
    FILE *t = fopen("/.twin/table", "r");
    char line[4096];
    size_t n = strlen(real);
    while (t && fgets(line, sizeof line, t)) {
      if (strncmp(line, real, n) || line[n] != '\t') continue;
      line[strcspn(line, "\n")] = 0;
      char *twin = line + n + 1, *extra = strchr(twin, '\t'), *env = NULL;
      if (extra) { *extra++ = 0; env = strchr(extra, '\t'); if (env) *env++ = 0; }
      for (char *e = env ? strtok(env, " ") : NULL; e; e = strtok(NULL, " ")) {
        char *eq = strchr(e, '='); if (!eq) continue; *eq = 0; setenv(e, eq + 1, 0);
      }
      { const char *was = getenv("LD_PRELOAD"); setenv("TWIN_PRELOAD_WAS", was ? was : "", 1);
        setenv("LD_PRELOAD", "/.twin/twinpre.so", 1); }  /* the job's own preloads are x64: kept for its children */
      char *args[argc + 16]; int k = 0;
      args[k++] = argv[2];
      for (char *x = extra && *extra ? strtok(extra, " ") : NULL; x && k < 16; x = strtok(NULL, " ")) args[k++] = x;
      static char march[256], mtune[256];  /* a cross gcc can't resolve "native": what x64 gcc resolves on Rosetta */
      for (int i = 3; i < argc; i++) if (!strcmp(argv[i], "-march=native") || !strcmp(argv[i], "-mtune=native")) { native(file, march, mtune, sizeof march); break; }
      for (int i = 3; i < argc; i++) {
        if (*march && !strcmp(argv[i], "-march=native")) args[k++] = march;
        else if (*mtune && !strcmp(argv[i], "-mtune=native")) args[k++] = mtune;
        else args[k++] = argv[i];
      }
      args[k] = NULL;
      /* `go version` says the build's own arch (x64 Go: linux/amd64): said as on x64. */
      size_t tl = strlen(twin);
      if (argc == 4 && !strcmp(argv[3], "version") && tl > 7 && !strcmp(twin + tl - 7, "/bin/go")) {
        int fd[2]; if (pipe(fd)) return 127;
        pid_t p = fork();
        if (p == 0) { dup2(fd[1], 1); close(fd[0]); close(fd[1]); execv(twin, args); _exit(127); }
        close(fd[1]);
        char out[4096]; size_t n = 0; ssize_t r;
        while (n < sizeof out - 1 && (r = read(fd[0], out + n, sizeof out - 1 - n)) > 0) n += r;
        out[n] = 0; int st = 0; waitpid(p, &st, 0);
        char *a = strstr(out, " linux/arm64"); if (a) memcpy(a, " linux/amd64", 12);
        fputs(out, stdout); return WIFEXITED(st) ? WEXITSTATUS(st) : 1;
      }
      execv(twin, args);
      if (getenv("TWIN_PRELOAD_WAS")) { const char *w = getenv("TWIN_PRELOAD_WAS"); if (*w) setenv("LD_PRELOAD", w, 1); else unsetenv("LD_PRELOAD"); unsetenv("TWIN_PRELOAD_WAS"); }
      break;  // twin missing: Rosetta
    }
  }
  char *args[argc + 1]; int k = 0;
  args[k++] = argv[2]; args[k++] = (char *)file;  /* Rosetta, started directly: the program from args[1], its argv[0] from args[0] (kept, unlike the kernel's own entry) */
  for (int i = 3; i < argc; i++) args[k++] = argv[i];
  args[k] = NULL;
  execv(ROSETTA, args);
  perror("twin: rosetta"); return 127;
}
