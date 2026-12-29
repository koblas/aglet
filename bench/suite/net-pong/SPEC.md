# net-pong: a TCP server that answers PING

A server that answers every request of a Redis client with `+PONG`. It is not run like the other
benchmarks: `bench/run.py` starts it, loads it with `redis-benchmark`, and measures the requests per
second and the latency from outside. Of the shared rules, those on the size argument, the output
line, the exit code and the random numbers do not apply.

## Starting and stopping

- The first command-line argument is the TCP port, an integer from 1 to 65535. There is no size.
- Listen on `127.0.0.1` at that port, and accept connections within 5 seconds of the start. If the
  port cannot be listened on, end with a message on stderr and a non-zero exit code.
- Print nothing to stdout, and nothing to stderr while all is well.
- Run until killed. The server never ends by itself, whatever its clients do. `run.py` stops it with
  SIGKILL, so there is nothing to do at the end. Install no signal handlers: `run.py` uses SIGUSR1
  for itself.

## Protocol

A request is a RESP array of strings: `*`, the number of strings, `\r\n`, then for each string `$`,
its length, `\r\n`, its bytes, `\r\n`. A PING is these 14 bytes:

    *1\r\n$4\r\nPING\r\n

The server does not parse requests. The rule is one of bytes: **for each byte `*` (42) received on a
connection, send the 7 bytes `+PONG\r\n` on that connection.** All other bytes are ignored. That is
one reply for each request, since no request sent here has a `*` elsewhere.

- The rule holds for every command. `redis-benchmark` opens with two `CONFIG GET` requests, and gets
  `+PONG` for each.
- Requests are pipelined: many can arrive at once, and a read can end anywhere inside a request.
- Read at most 4,096 bytes at a time. Send the replies to everything in one read together, before
  waiting for the next read. A reply is never held back until more input arrives.

## Connections

- Each connection is served by a task of its own (a goroutine, task or thread), concurrently with
  all others and with accepting new ones. Splitting the work of one connection over more tasks is
  allowed and not required.
- At least 1,000 connections can be open at once. The server sets no limit of its own.
- A connection stays open until the client closes it. It can stay silent for any length of time
  while others are busy: there is no idle timeout.
- When the client closes, or a read or write fails, close that connection and end its task. Nothing
  else is affected. A client that connects and closes without sending anything is normal: `run.py`
  does that to see whether the server is up.

## What is measured

`redis-benchmark` sends PING from 1, 50, 400 and 1,000 clients that each wait for their reply, from
50 clients with 16 requests in flight each, and from 50 clients beside 400 connections that were
answered once and then stay silent. Each load gets a server started for it. Peak memory is measured
as well.

## Checks

| Sent on one connection | Received |
| --- | --- |
| `*1\r\n$4\r\nPING\r\n` | `+PONG\r\n` |
| the same three times, in one write | `+PONG\r\n` three times |
| `*1\r\n$4`, a pause, then `\r\nPING\r\n` | `+PONG\r\n` once |
| `*3\r\n$6\r\nCONFIG\r\n$3\r\nGET\r\n$4\r\nsave\r\n` | `+PONG\r\n` |
| `PING\r\n` | nothing |

By hand, with the server on port 6392:

    redis-benchmark -p 6392 -t ping_mbulk -c 50 -n 100000 --csv

It warns that it could not fetch the server's CONFIG. That is expected.
