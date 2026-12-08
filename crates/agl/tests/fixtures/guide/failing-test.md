# G

## A

```agl
module app

fn one() -> Int { 1 }
```

```agl file=src/main_test.agl
module app

fn test_one(t: Test) {
  t.equal(one(), want: 2)
}
```
