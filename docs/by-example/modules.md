# Modules

A module is a directory of `.agl` files under `src/`. An item is private
to its module unless it is marked `pub`, and another module reaches it
with `import`.

```rust title="AGL"
module app

// `import` names a module by its path: the package, then the directory.
// The standard library is imported the same way, as in `import std.string`.
import app.shop

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // Everything from the other module is written through its qualifier,
  // the last part of the import path: `shop.Item`, `shop.with_vat`.
  let basket = [shop.Item(name: "tea", pence: 250), shop.Item(name: "mug", pence: 600)]
  for item in basket {
    io.console.print(f"{item.name}: {shop.with_vat(item)}p")?
  }
  io.console.print(f"VAT is {shop.vat_percent}%")?
  return Ok(())
}
```

The second module is the directory `src/shop/`. Every file in it starts
with `module app.shop`: the package name, then the directory.

```rust title="src/shop/prices.agl"
module app.shop

// `pub` makes an item visible to other modules.
pub type Item = { name: String, pence: Int }

pub let vat_percent: Int = 20

pub fn with_vat(item: Item) -> Int {
  item.pence + vat(item.pence)
}

// No `pub`: only files of `app.shop` can call this.
fn vat(pence: Int) -> Int {
  pence * vat_percent / 100
}
```

```text title="agl run"
tea: 300p
mug: 720p
VAT is 20%
```

## Notes

- The file name plays no part. All the files of a directory share one
  namespace, and `prices.agl` is never written in an `import`.
- There is one import form. Every use carries the qualifier:
  `shop.with_vat`, never a bare `with_vat`. A selective import in the
  style of Python's `from x import y` is `foreign-from-import`.
- Calling `shop.vat` from `main.agl` is `name-member-private`.
- A `pub` function cannot show a private type in its signature
  (`name-private-type-exposed`), which is why `Item` is `pub`.
- In Go a package is also a directory, and a name is exported by its
  capital first letter: `shop.WithVat`. AGL writes `pub` and leaves
  capitals to types. A Go import path can name a repository; an AGL
  import names only a module, and where a dependency comes from is in
  `agl.toml`.

More: [Modules and packages](../language/modules.md).

Back to [AGL by Example](index.md).
