// Counts the host calls a server makes, for bench/net-pong/run.sh (macOS).
// Loaded with DYLD_INSERT_LIBRARIES; SIGUSR1 prints one line to stderr:
//   polls=N poll_ns=N blocks=N changes=N recvs=N sends=N
// A poll is a kevent with no changes and a zero timeout, a block one with
// no changes and any other timeout, a change one that registers filters.
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/event.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#define INTERPOSE(mine, theirs)                                              \
  __attribute__((used)) static struct {                                      \
    const void *m;                                                           \
    const void *t;                                                           \
  } interpose_##theirs __attribute__((section("__DATA,__interpose"))) = {    \
      (const void *)&mine, (const void *)&theirs};

static _Atomic long polls, poll_ns, blocks, changes, recvs, sends;

static long now_ns(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC_RAW, &t);
  return t.tv_sec * 1000000000L + t.tv_nsec;
}

static int counted_kevent(int kq, const struct kevent *ch, int nch,
                          struct kevent *ev, int nev,
                          const struct timespec *to) {
  long at = now_ns();
  int r = kevent(kq, ch, nch, ev, nev, to);
  if (nch > 0) {
    changes++;
  } else if (to && to->tv_sec == 0 && to->tv_nsec == 0) {
    polls++;
    poll_ns += now_ns() - at;
  } else {
    blocks++;
  }
  return r;
}
INTERPOSE(counted_kevent, kevent)

static ssize_t counted_recv(int s, void *b, size_t n, int f) {
  recvs++;
  return recv(s, b, n, f);
}
INTERPOSE(counted_recv, recv)

static ssize_t counted_send(int s, const void *b, size_t n, int f) {
  sends++;
  return send(s, b, n, f);
}
INTERPOSE(counted_send, send)

static void report(int sig) {
  (void)sig;
  char line[256];
  int n = snprintf(line, sizeof line,
                   "polls=%ld poll_ns=%ld blocks=%ld changes=%ld recvs=%ld "
                   "sends=%ld\n",
                   (long)polls, (long)poll_ns, (long)blocks, (long)changes,
                   (long)recvs, (long)sends);
  write(2, line, (size_t)n);
}

__attribute__((constructor)) static void start(void) { signal(SIGUSR1, report); }
