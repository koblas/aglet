; #699: return traces (DOC-SPEC 9 "Return traces").
;
; A Result<Int, E> carries its trace inline:
;   { i64 tag, i64 payload, i32 n, [16 x i32] sites }     88 bytes
; tag 0 = Ok. `n` counts every position recorded; the first 16 are kept and
; n - 16 were dropped. A site is an index into @agl_trace_sites, a table the
; compiler emits (file, line, column, what stood there). Recording is two
; stores and never allocates, so it is legal under @noalloc.
;
; The value is too big for registers, so it is returned through `sret`.
; A `?` that passes an Err up writes into the caller's own result slot:
; the callee was handed that slot, so nothing is copied on the way up.
; On the Ok path only tag and payload are written.
;
;   fn origin(x: Int) -> Result<Int, E> {
;     if x < 0 { return Err(E(x)) }     // site 1: the trace starts here
;     return Ok(x * 2)
;   }
;   fn hop(x: Int, depth: Int) -> Result<Int, E> {
;     if depth == 0 { return origin(x) }
;     let v = hop(x, depth - 1)?        // site 2: appended when Err passes
;     return Ok(v + 1)
;   }

%Res = type { i64, i64, i32, [16 x i32] }
%Site = type { ptr, i32, i32, ptr }

@f.src = private constant [17 x i8] c"quotes/quote.agl\00"
@t.err = private constant [10 x i8] c"Err(E(x))\00"
@t.q = private constant [2 x i8] c"?\00"

@agl_trace_sites = constant [3 x %Site] [
  %Site { ptr null, i32 0, i32 0, ptr null },
  %Site { ptr @f.src, i32 2, i32 23, ptr @t.err },
  %Site { ptr @f.src, i32 7, i32 29, ptr @t.q }
]

define void @trace_origin(ptr sret(%Res) align 8 %out, i64 %x) noinline nounwind {
entry:
  %neg = icmp slt i64 %x, 0
  br i1 %neg, label %err, label %ok
err:
  store i64 1, ptr %out, align 8
  %pp = getelementptr %Res, ptr %out, i32 0, i32 1
  store i64 %x, ptr %pp, align 8
  %np = getelementptr %Res, ptr %out, i32 0, i32 2
  store i32 1, ptr %np, align 4
  %s0 = getelementptr %Res, ptr %out, i32 0, i32 3, i32 0
  store i32 1, ptr %s0, align 4
  ret void
ok:
  store i64 0, ptr %out, align 8
  %v = shl i64 %x, 1
  %pp2 = getelementptr %Res, ptr %out, i32 0, i32 1
  store i64 %v, ptr %pp2, align 8
  ret void
}

; Appends `site` to the trace in %r: kept if fewer than 16, always counted.
define void @trace_append(ptr %r, i32 %site) alwaysinline nounwind {
entry:
  %np = getelementptr %Res, ptr %r, i32 0, i32 2
  %n = load i32, ptr %np, align 4
  %room = icmp ult i32 %n, 16
  br i1 %room, label %keep, label %count
keep:
  %sp = getelementptr %Res, ptr %r, i32 0, i32 3, i32 %n
  store i32 %site, ptr %sp, align 4
  br label %count
count:
  %n1 = add i32 %n, 1
  store i32 %n1, ptr %np, align 4
  ret void
}

define void @trace_hop(ptr sret(%Res) align 8 %out, i64 %x, i64 %depth) noinline nounwind {
entry:
  %base = icmp eq i64 %depth, 0
  br i1 %base, label %leaf, label %rec
leaf:
  call void @trace_origin(ptr sret(%Res) align 8 %out, i64 %x)
  ret void
rec:
  %d1 = sub i64 %depth, 1
  call void @trace_hop(ptr sret(%Res) align 8 %out, i64 %x, i64 %d1)
  %tag = load i64, ptr %out, align 8
  %iserr = icmp ne i64 %tag, 0
  br i1 %iserr, label %question, label %okpath, !prof !0
question:
  ; `?` passes the Err up: it is already in our result slot.
  call void @trace_append(ptr %out, i32 2)
  ret void
okpath:
  %pp = getelementptr %Res, ptr %out, i32 0, i32 1
  %v = load i64, ptr %pp, align 8
  %v1 = add i64 %v, 1
  store i64 %v1, ptr %pp, align 8
  ret void
}

; ---- Ok-path cost: the same hot call with and without the inline trace ----

define { i64, i64 } @plain_origin(i64 %x) noinline nounwind {
  %neg = icmp slt i64 %x, 0
  %v = shl i64 %x, 1
  %pl = select i1 %neg, i64 %x, i64 %v
  %tag = zext i1 %neg to i64
  %r0 = insertvalue { i64, i64 } undef, i64 %tag, 0
  %r1 = insertvalue { i64, i64 } %r0, i64 %pl, 1
  ret { i64, i64 } %r1
}

; sum over i < n of origin(i)? : n calls, all Ok.
define i64 @bench_result_plain(i64 %n) noinline nounwind {
entry:
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %i1, %body ]
  %acc = phi i64 [ 0, %entry ], [ %acc1, %body ]
  %more = icmp slt i64 %i, %n
  br i1 %more, label %call, label %done
call:
  %r = call { i64, i64 } @plain_origin(i64 %i)
  %tag = extractvalue { i64, i64 } %r, 0
  %iserr = icmp ne i64 %tag, 0
  br i1 %iserr, label %fail, label %body, !prof !0
body:
  %v = extractvalue { i64, i64 } %r, 1
  %acc1 = add i64 %acc, %v
  %i1 = add i64 %i, 1
  br label %loop
fail:
  ret i64 -1
done:
  ret i64 %acc
}

define i64 @bench_result_traced(i64 %n) noinline nounwind {
entry:
  %slot = alloca %Res, align 8
  br label %loop
loop:
  %i = phi i64 [ 0, %entry ], [ %i1, %body ]
  %acc = phi i64 [ 0, %entry ], [ %acc1, %body ]
  %more = icmp slt i64 %i, %n
  br i1 %more, label %call, label %done
call:
  call void @trace_origin(ptr sret(%Res) align 8 %slot, i64 %i)
  %tag = load i64, ptr %slot, align 8
  %iserr = icmp ne i64 %tag, 0
  br i1 %iserr, label %fail, label %body, !prof !0
body:
  %pp = getelementptr %Res, ptr %slot, i32 0, i32 1
  %v = load i64, ptr %pp, align 8
  %acc1 = add i64 %acc, %v
  %i1 = add i64 %i, 1
  br label %loop
fail:
  ret i64 -1
done:
  ret i64 %acc
}

!0 = !{!"branch_weights", i32 1, i32 2000}
