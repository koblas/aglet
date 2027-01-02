# 10. Values, memory and resources

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

Every plain value behaves as its own copy. Assigning, passing or storing a value never creates a second name for the same mutable thing.

| Kind | Types | Copied freely | Stored in data | Crosses tasks |
| --- | --- | --- | --- | --- |
| Plain data | Built-in types, records, sums, newtypes, refinements, tuples, collections, function values | Yes | Yes | Yes |
| Handle | `Sender`, `Receiver`, `Locked`, `Reply`, service handles | Yes; copies name one object | Yes | Yes |
| Resource | Any `resource type`, such as `stream.Reader, net.Listener`, `sql.Tx` | No; linear | Only in another resource type | When a spawned task takes it, or inside the library as in net.serve |
| Second-class | Capabilities, `Task` | Passed, never stored | No | No |

**Memory.** There is no tracing collector. Storage is reference counted.

1. A value is released when its last reference goes. That happens no later than the end of the scope of the last binding that holds it. An implementation may release at last use, except a value whose release a program can see, such as a channel handle (a channel closes when its last `Sender` is released, section 11): that is released at the end of the scope of its last binding, never earlier. A handle that an assignment overwrites is released at that assignment, through a `mut` parameter included, since no binding holds it after.
2. A program cannot observe the release. Plain values have no finalizers, no identity and no weak references.
3. A mutating operation on a value with exactly one reference must update it in place. A copy is made only when the value is shared at that moment. A Map or Set that was shared may still copy the tree nodes on a path it shares with a former owner, as the Copies table says. `xs.push(x)` in a loop is therefore amortized constant time.
4. A value that crosses tasks, as a closure capture, a message, a task result, a value stored into or read out of a Locked cell (with, read, locked()), or an input or result of par\_map, is moved when it has one owner and shared otherwise. It is not deep-copied.

**No cycles.** Reference counting is complete because values cannot form cycles. Three rules guarantee it:

- A plain value is immutable once built, so it can refer only to values that already existed.
- The contents of a `Locked<T>` must hold no handles and no function values (task-locked-contents-invalid).
- A channel's message type must hold no `Receiver` and no function values (task-message-type-invalid). In generic code a type parameter counts as holding a handle or a function unless it is bounded by `Data`, for `Locked` contents (task-locked-contents-invalid) and for a message (task-message-type-invalid) alike.

**Copies.** Storage is shared wherever sharing cannot be observed, and copied only where this specificationle says. A buffer is the storage of one `String`, `Bytes`, `List`, `Map` or `Set`. Records, sums and tuples sit inline in whatever holds them, so moving one moves a fixed number of bytes.

| Operation | Buffers copied |
| --- | --- |
| Passing an argument in any mode, or returning a value | None |
| Binding with `let` or `var`, storing in a field or a collection, capturing in a closure | None. The buffer gains an owner |
| Mutating a value that has one owner | None |
| Mutating a value that has several owners | That value's own buffer, once. Buffers nested inside it are shared, not copied |
| Mutating a Map or Set that has had several owners and now has one | The tree nodes on the written path that are still shared with a former owner, each at most once. The total never exceeds one copy of the tree |
| `update` | What the rows above say for a change to the collection, and for each change the body makes to the item. None when the index, key or id is missing |
| `update_all` | What the rows above say for one change to the collection, and for each change the body makes to an item. None when the collection is empty |
| `slice`, `trim`, `split` and `lines` on `String`; `slice` on `Bytes`; `to_bytes` and `to_string` | None. The result is a view that shares the source buffer |
| `List.slice`, `compact`, `string.concat`, interpolation, eager `List` methods | The result is a new buffer |
| A `Seq` pipeline | None per step. Only the consumer's result is built |
| Crossing tasks with one owner | None. The value is moved |
| Crossing tasks with several owners | None for a buffer of 256 bytes or more: it is shared between the tasks. Smaller pieces may be copied |
| `read_into` on a buffer that has one owner | None. The buffer's storage is reused |

An implementation must not copy a buffer in a row marked "None".

- **Views.** A view keeps its whole source buffer alive. `compact()` returns a value whose storage is exactly its own size. Call it on a small slice that will outlive a large source.
- **Sharing between tasks.** Storage shared between tasks is counted atomically. It is still updated in place when it has one owner and copied on write otherwise, so sharing can never be observed.
- **Buffer reuse.** `source.read_into(mut chunk, max: n)` replaces the contents of `chunk` with up to `n` bytes. It allocates only when `chunk` is shared or too small.

```text
fn copy_file(files: Fs; from: String, to: String) -> Result<(), fs.Error | stream.Error | Cancelled> {
  let source = files.open(from)?           // a reader; it releases itself at scope exit
  let target = files.create(to)?
  defer target.finish()?                   // on normal exit: flushes and reports
  var chunk = Bytes.empty()
  while let Some(_) = source.read_into(mut chunk, max: 65536)? {
    target.write(chunk)?                   // lends chunk: no copy
  }
  return Ok(())
}
```

These tools make copies visible:

| Tool | Reports |
| --- | --- |
| `agl query copies` | Writes in the package, outside its tests, found to copy a whole collection when a loop reaches them, with the other owner |
| `agl query copies <fn>` | Every mutation in the function where the checker cannot prove the value has one owner, and every chain of eager `List` methods that builds a list only to consume it. It may list a site that never copies. It must not miss one that can |
| `agl test --copies` | For each test, a `copies` list of `{ span, cause, bytes, count }`. `cause` is `shared-write` or `task-crossing`. The figures are exact, and deterministic under simulation |
| `@budget(copied: 0) on a bench` | Fails when the bench copies more bytes than the budget allows |

**Copies in loops.** `agl query copies` with no function lists a write to a `List`, `Map`, `Set`, `Deque`, `Slots` or `Lru` when, after the loop’s first pass, the collection has a second owner whenever the loop reaches the write. After `m.get(k).or(d)` this holds only for a key that is present. It leaves out a write whose other owner the compiled program has already released, and a change that is part of a shape `format-element-copy-redundant` reports. It describes `agl build`; `agl run` may hold a value longer and copy at more lines. It can miss a copy, so an empty list is not a proof. A listed line is not an error: a program that keeps both values needs the copy.

**Allocation contract.** A function marked `@noalloc` (section 5) must not allocate, directly or through anything it calls (contract-allocation-forbidden). These allocate: building or growing a `List`, `Map`, `Set`, `String` or `Bytes`; a closure that captures; a value of a recursive sum type; and a call to a function not marked `@noalloc`. Library functions that never allocate are marked `@noalloc`.

**Resources.** A `resource type` owns something outside the heap. Its values are linear. A resource is also the authority to act on the one thing it owns, so its methods take no capability (section 8).

1. A resource is never copied. Passing it by read lends it. Passing it with `take` gives it away, and the old name is then dead (resource-value-consumed). A lent resource, a read `self` included, and any resource field reached through one, may be used but not finished or given away, by `take`, by a `let` or by a `return` (resource-loan-consumed); the fix takes the parameter with `take`.
2. Every resource type has one abandon action, and may have finishing methods, which take `take self`. For a writer the abandon action closes without flushing. For a transaction it rolls back.
3. A resource releases itself. When one reaches the end of its scope unfinished, on any path, the runtime runs its abandon action. A reader or a listener holds nothing unsent, so nothing is lost.
4. A type that can lose data says so in its declaration, with `requires` and the names of its finishing methods: `resource type Writer<K: Sink> requires finish`, or `resource type Tx requires commit | rollback`. On every path that falls off the end of a scope or uses `return`, a value of such a type must already be finished by one of the named methods, returned or given away (resource-value-not-finished). A `defer` of a named method counts. A name after `requires` that is not a `take self` method of the type is error resource-requires-method-unknown or resource-requires-method-invalid. A resource type with a field whose type declares `requires` must declare `requires` itself (resource-requires-missing); a tuple, `Option` or `Result` that holds such a value carries the obligation with no declaration. A `take self` method that `requires` does not name, such as `tx.detach()`, gives the value away when it is called: inside it, `self` must in turn be finished by a named method, returned or given away (resource-value-not-finished).
5. On a path that leaves through `?`, a trap or cancellation, the runtime runs the abandon action, whatever the type declares.
6. A resource may be a parameter, a `let` binding, a function result (alone or inside `Result` or `Option`), a tuple element (each element is finished on its own), a field of another resource type, or a type argument of another resource type or of a function, where it is treated as a field: a resource type that declares no `requires` rejects a type argument that declares one (resource-requires-missing, at the argument), and one that declares `requires` tracks a value of that parameter as one to finish. A std resource type accepts a type argument that declares `requires` only when its own finishing method runs every name the argument requires: `stream.Writer.finish` runs its sink's `finish`, so `Writer<fs.File>` is accepted, but `stream.Reader` runs nothing, so a `Reader` over a source that requires `close` is resource-storage-forbidden. A function or method's type parameter may take a resource when every use of it in the signature, receiver and result included, sits inside a resource type's arguments, as in `fn count_lines<S: stream.Source>(source: stream.Reader<S>)`, or when it is a parameter of `the resource type that owns the function`, as in `Reader.over(source: take S)`. Elsewhere it may not: `fn keep<S>(s: take S) -> List<S>` with a resource for `S` is resource-storage-forbidden. It must not be in a collection, a `var`, a message, a field of a type that is not a resource, or a type argument of anything else (resource-storage-forbidden).
7. A function literal may use a resource from its surroundings only when the literal is written directly as the argument of `group`, `within`, `shielded` or `spawn`. In the first three the literal runs once, in the calling task: a resource it only uses is lent for the call, and one it finishes or gives away is taken, so the outer name is dead afterwards. In `spawn` the new task takes it, so two tasks never share one resource. Any other capture is error closure-resource-capture-forbidden. A `Task` captured by a `within` or `shielded` literal (section 8) follows the same rule: joining or cancelling it takes it.
8. A resource method takes `self` when the state it changes lives outside the heap, and `mut self` when the type keeps state in its own fields, such as a count. A `let` binding of a resource may call a `mut self` method, because a resource has exactly one owner.

```text
fn save(files: Fs, path: String; content: String) -> Result<(), fs.Error | stream.Error | Cancelled> {
  let out = files.create(path)?
  defer out.finish()?                      // on normal exit: flushes and reports
  out.write_string(content)?               // on Err, the runtime abandons out, and finish does not run
  return Ok(())
}
```

A package builds its own resource types from library ones, as in `resource type Upload requires finish = { out: stream.Writer<fs.File>, name: String }`. Its writer requires `finish`, so `Upload` must declare `requires` too (resource-requires-missing). Its abandon action abandons the fields in reverse order. A `take self` method in its module finishes it by finishing each resource field.

**Defer.** `defer` states a finishing call where the resource is acquired, as `save` does above.

- `defer` takes one call. The call runs when the enclosing block exits normally: by reaching its end, or by `return`, `break` or `continue`. Deferred calls run in reverse order. Anything else after `defer` is error resource-defer-target-invalid.
- A deferred call does not run on a failure exit, which is leaving through `?`, a trap or cancellation. The abandon action runs then. A half-written file is closed and never committed.
- With a trailing `?`, an `Err` from the deferred call becomes the function's result, so the error from a flush or a close is never dropped.

**Cleanup after a failure.** A failure is a returned value, and that includes cancellation, which arrives as `Err(Cancelled)`. So cleanup that must do I/O is ordinary code at the place where the result comes back, and there is no failure form of `defer`. An abandon action may run in a scope that is already cancelled, so it must not wait: for a transaction it drops the connection, and the database rolls back. A rollback that has to be confirmed is written as below. `io.shielded` (section 11) lets that code run although the scope is cancelled.

```text
let outcome = apply_changes(tx)          // tx is lent; every ? is inside this call
match outcome {
  Ok(_) => { tx.commit()? },
  Err(e) => {
    // the literal finishes tx, so it takes it. The first error is the one reported
    let _ = io.shielded(time.seconds(2), fn(inner) { tx.rollback().is_ok() })
    return Err(e)
  },
}
```

`Task` follows rule 1, and rule 7 for the capture section 8 allows: `join` and `cancel` take it, and a task left unjoined is handled by its group (section 11). A function that only borrows a task may not join or cancel it (resource-loan-consumed).
