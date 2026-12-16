// Run under Rosetta: /proc/cpuinfo as x64 programs see it, to stdout.
#include <fcntl.h>
#include <unistd.h>
int main(void) { char b[8192]; int f = open("/proc/cpuinfo", O_RDONLY); ssize_t n; while (f >= 0 && (n = read(f, b, sizeof b)) > 0) write(1, b, n); return f < 0; }
