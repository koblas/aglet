# G

## A

```agl reject=call-return-missing
module app

fn f(x: Int) -> Int {
  let y = x
  y
}
```

```text output
src/main.agl:5:3: error
```
