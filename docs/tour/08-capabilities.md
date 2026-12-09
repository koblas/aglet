# Capabilities

A function reaches the world only through a capability it receives as a
parameter. `Io` is the whole of it, and `main` is where it enters the
program. Its fields are narrower capabilities: `io.console` is a `Console`,
which prints, and `io.clock` is a `Clock`, which tells the time and sleeps.
You pass each function the narrowest one it needs.

The signature then says what a function can do. `greet` can print and
nothing else. `pause` can wait and cannot print. `greeting` takes no
capability, so it is pure: the same arguments give the same result, and it
touches nothing outside itself.

```rust title="AGL"
module app

import std.time

fn greeting(name: String) -> String { f"hello, {name}" }

fn greet(console: Console, name: String) -> Result<(), Cancelled> {
  console.print(greeting(name))
}

fn pause(clock: Clock; ms: Int) -> Result<(), Cancelled> {
  clock.sleep(time.ms(ms))
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  greet(io.console, "Ada")?
  pause(io.clock, ms: 20)?
  greet(io.console, "Grace")?
  return Ok(())
}
```

```text title="agl run"
hello, Ada
hello, Grace
```

## Change it

Change line 8 to `io.console.print(greeting(name))`, as if `io` were a
global, and run `agl check`:

<!-- agl: replace src/main.agl:8 `console.print(greeting(name))` with `io.console.print(greeting(name))` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:8:3-8:5: error[name-value-unknown] unknown name `io`: not a local, a parameter, an item of this module, or a module imported in this file
  docs: agl explain name-value-unknown
```

`io` is a parameter of `main` and of no other function. You change line 8
back, so that `greet` prints through the `Console` it was given.

The full rules are in [Capabilities](../language/capabilities.md).

Next: [Tests](09-tests.md)
