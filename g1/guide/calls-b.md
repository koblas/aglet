**Every argument is labelled with its parameter's name, at every call.** Two
parameters may share a type, since the labels tell them apart, and a `Bool` parameter is
labelled like every other. At a call, a label left out is
`call-label-missing` and a label that names no parameter is `call-label-unknown`; `agl fix`
repairs both. Arguments keep the declared order, and a method's receiver is not an argument:
`xs.push(item: x)`, `s.slice(from: 2, to: 5)`. For example:

```agl file=src/moves.agl
module app

type Point = { x: Int, y: Int }

fn move(p: Point, dx: Int, dy: Int) -> Point {
  Point(x: p.x + dx, y: p.y + dy)
}

fn scale(p: Point, factor: Int) -> Point {
  Point(x: p.x * factor, y: p.y * factor)
}

fn render(p: Point, verbose: Bool) -> String {
  if verbose {
    f"Point(x: {p.x}, y: {p.y})"
  } else {
    f"{p.x},{p.y}"
  }
}

fn demo() -> String {
  let p = move(p: Point(x: 1, y: 1), dx: 2, dy: 0)
  let q = scale(p: p, factor: 3)
  return render(p: q, verbose: false)
}
```
