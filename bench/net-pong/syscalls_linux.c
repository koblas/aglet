// Counts the host calls a server makes, for bench/net-pong/run.sh (Linux).
// The Linux twin of syscalls.c: loaded with LD_PRELOAD, the same SIGUSR1
// line on stderr:
//   polls=N poll_ns=N blocks=N changes=N recvs=N sends=N
// A poll is an epoll_wait with a zero timeout, a block one with any other
// timeout, a change an epoll_ctl.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

static _Atomic long polls, poll_ns, blocks, changes, recvs, sends;

static long now_ns(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC_RAW, &t);
  return t.tv_sec * 1000000000L + t.tv_nsec;
}

int epoll_wait(int ep, struct epoll_event *ev, int max, int timeout) {
  static int (*real)(int, struct epoll_event *, int, int);
  if (!real) real = dlsym(RTLD_NEXT, "epoll_wait");
  long at = now_ns();
  int r = real(ep, ev, max, timeout);
  if (timeout == 0) {
    polls++;
    poll_ns += now_ns() - at;
  } else {
    blocks++;
  }
  return r;
}

int epoll_ctl(int ep, int op, int fd, struct epoll_event *ev) {
  static int (*real)(int, int, int, struct epoll_event *);
  if (!real) real = dlsym(RTLD_NEXT, "epoll_ctl");
  changes++;
  return real(ep, op, fd, ev);
}

ssize_t recv(int s, void *b, size_t n, int f) {
  static ssize_t (*real)(int, void *, size_t, int);
  if (!real) real = dlsym(RTLD_NEXT, "recv");
  recvs++;
  return real(s, b, n, f);
}

ssize_t send(int s, const void *b, size_t n, int f) {
  static ssize_t (*real)(int, const void *, size_t, int);
  if (!real) real = dlsym(RTLD_NEXT, "send");
  sends++;
  return real(s, b, n, f);
}

static void report(int sig) {
  (void)sig;
  char line[256];
  int n = snprintf(line, sizeof line,
                   "polls=%ld poll_ns=%ld blocks=%ld changes=%ld recvs=%ld "
                   "sends=%ld\n",
                   (long)polls, (long)poll_ns, (long)blocks, (long)changes,
                   (long)recvs, (long)sends);
  ssize_t w = write(2, line, (size_t)n);
  (void)w;
}

__attribute__((constructor)) static void start(void) { signal(SIGUSR1, report); }
