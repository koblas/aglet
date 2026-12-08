# G

## A

```agl reject=call-return-missing
module app

fn f(x: Int) -> Int {
  let y = x
  y
}

fn g() -> Int { "x" }
```
