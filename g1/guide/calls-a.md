**Parameters before `;` are positional; after `;` they are labelled by name at every
call.** Two positional parameters cannot share a type (`call-positional-type-duplicate`), and a `Bool`
parameter is always labelled (`call-bool-label-missing`). At a call, a label left out is
`call-label-missing` and a label on a positional argument is `call-label-forbidden`; `agl fix`
repairs both. Arguments keep the declared order, and a method's receiver is not an argument:
`xs.push(x)`, `s.slice(from: 2, to: 5)`. For example:

```agl file=src/moves.agl
module app

type Point = { x: Int, y: Int }

fn move(p: Point; dx: Int, dy: Int) -> Point {
  Point(x: p.x + dx, y: p.y + dy)
}

fn scale(p: Point, factor: Int) -> Point {
  Point(x: p.x * factor, y: p.y * factor)
}

fn render(p: Point; verbose: Bool) -> String {
  if verbose {
    f"Point(x: {p.x}, y: {p.y})"
  } else {
    f"{p.x},{p.y}"
  }
}

fn demo() -> String {
  let p = move(Point(x: 1, y: 1), dx: 2, dy: 0)
  let q = scale(p, 3)
  return render(q, verbose: false)
}
```
