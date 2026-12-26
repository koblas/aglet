/* Runs a program and writes what it used to a file, for bench/run.py.
 *
 *     launch REPORT PROGRAM ARG...
 *
 * REPORT gets one line: wall seconds, CPU seconds (user + system), peak
 * resident memory in bytes, and the program's wait status.
 *
 * Linux counts the memory of the process that called fork in the peak of the
 * child, up to its exec. A child of Python then never shows less than Python's
 * own 19 MiB. This process is small, so what it adds is about 1 MiB. */
#include <stdio.h>
#include <sys/resource.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static double seconds(struct timeval t) { return t.tv_sec + t.tv_usec / 1e6; }

int main(int argc, char **argv) {
  if (argc < 3) return 125;
  struct timespec from, to;
  clock_gettime(CLOCK_MONOTONIC, &from);
  pid_t pid = fork();
  if (pid < 0) return 125;
  if (pid == 0) {
    execv(argv[2], argv + 2);
    _exit(127);
  }
  int status;
  struct rusage use;
  if (wait4(pid, &status, 0, &use) != pid) return 125;
  clock_gettime(CLOCK_MONOTONIC, &to);
  double wall = (to.tv_sec - from.tv_sec) + (to.tv_nsec - from.tv_nsec) / 1e9;
#ifdef __APPLE__
  long long peak = use.ru_maxrss;
#else
  long long peak = use.ru_maxrss * 1024LL;
#endif
  FILE *out = fopen(argv[1], "w");
  if (!out) return 125;
  fprintf(out, "%.6f %.6f %lld %d\n", wall, seconds(use.ru_utime) + seconds(use.ru_stime), peak, status);
  return fclose(out) ? 125 : 0;
}
