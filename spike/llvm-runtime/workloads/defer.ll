; #699: `defer` together with `?` and a trap (DOC-SPEC 10 "Defer").
;
;   fn defer_demo(files: Fs; mode: Int) -> Result<Int, E> {
;     let s = counted(3)                  // a counted value the frame holds
;     let w = files.create(...)?          // a resource that requires finish
;     defer w.finish()?
;     var i = 0
;     while true {
;       i += 1
;       if mode == 1 && i == 3 { break }  // normal exit: the defer runs
;       if mode == 2 { step(i)? }         // failure exit: abandon, no defer
;       if mode == 3 { trap(9) }          // failure exit: landing pad
;       if i == 5 { return Ok(i) }        // normal exit: the defer runs
;     }
;     return Ok(i)
;   }
;
; Mode 4 is mode 0 with a finish that fails: the deferred call's `?` turns
; its Err into the function's result. Mode 5 is mode 0 with a finish that
; traps after it has taken (and closed) the resource: the trap reaches
; lp_taken, which must release `s` and must not abandon `w` again.
;
; The lowering: the deferred call is emitted inline at each normal exit
; (here two: after the `break`, and at the `return`), in reverse order of
; the defers. A `?` exit is an ordinary `ret` in IR but a failure exit in
; the language, so it gets the abandon action instead. A trap reaches the
; cleanup landing pad, which runs the abandon action too. No list of
; deferred calls exists at run time.
;
; Landing pads differ by region: while `w` is open the pad abandons it and
; releases `s`; the deferred finish itself takes `w`, so a trap inside it
; reaches a pad that releases only `s`.
;
; Result<Int, E> is { i64 tag, i64 payload } (tag 0 = Ok); the return trace
; is left out here and shown in trace.ll.

declare ptr @rt_counted_new(i64)
declare void @rt_counted_release(ptr)
declare ptr @rt_resource_open()
declare void @rt_resource_abandon(ptr)
declare i64 @rt_resource_finish(ptr, i64)
declare void @rt_trap(i32) noreturn
declare i32 @__gcc_personality_v0(...)

; How the deferred finish behaves: mode 4 makes it fail, mode 5 makes it
; trap after it has closed the resource; otherwise it succeeds.
define i64 @finish_mode(i64 %mode) alwaysinline {
  %m4 = icmp eq i64 %mode, 4
  %m5 = icmp eq i64 %mode, 5
  %a = select i1 %m5, i64 2, i64 0
  %r = select i1 %m4, i64 1, i64 %a
  ret i64 %r
}

; A step that fails with error 40 + i.
define { i64, i64 } @defer_step(i64 %i) noinline {
  %e = add i64 %i, 40
  %r0 = insertvalue { i64, i64 } { i64 1, i64 undef }, i64 %e, 1
  ret { i64, i64 } %r0
}

define { i64, i64 } @defer_demo(i64 %mode) uwtable personality ptr @__gcc_personality_v0 {
entry:
  %s = call ptr @rt_counted_new(i64 3)
  %w = call ptr @rt_resource_open()
  br label %loop

loop:
  %i = phi i64 [ 0, %entry ], [ %i1, %next ]
  %i1 = add i64 %i, 1
  %m1 = icmp eq i64 %mode, 1
  %at3 = icmp eq i64 %i1, 3
  %brk = and i1 %m1, %at3
  br i1 %brk, label %exit_break, label %c1

c1:
  %m2 = icmp eq i64 %mode, 2
  br i1 %m2, label %q, label %c2

q:
  %r = invoke { i64, i64 } @defer_step(i64 %i1) to label %qret unwind label %lp_open
qret:
  %tag = extractvalue { i64, i64 } %r, 0
  %iserr = icmp ne i64 %tag, 0
  br i1 %iserr, label %exit_question, label %c2

exit_question:
  ; `?` failure exit: the abandon action, then the counted release. The
  ; deferred finish does not run.
  call void @rt_resource_abandon(ptr %w)
  call void @rt_counted_release(ptr %s)
  ret { i64, i64 } %r

c2:
  %m3 = icmp eq i64 %mode, 3
  br i1 %m3, label %t, label %c3
t:
  invoke void @rt_trap(i32 9) to label %unreach unwind label %lp_open
unreach:
  unreachable

c3:
  %at5 = icmp eq i64 %i1, 5
  br i1 %at5, label %exit_return, label %next
next:
  br label %loop

exit_break:
  ; Normal exit 1 (after `break`, then `return Ok(i)`): the deferred call,
  ; emitted inline.
  %fail1 = call i64 @finish_mode(i64 %mode)
  %f1 = invoke i64 @rt_resource_finish(ptr %w, i64 %fail1) to label %fin1 unwind label %lp_taken
fin1:
  %ferr1 = icmp ne i64 %f1, 0
  call void @rt_counted_release(ptr %s)
  br i1 %ferr1, label %ret_finish_err, label %ret_ok

exit_return:
  ; Normal exit 2 (`return Ok(i)` inside the loop): its own inline copy.
  %fail2 = call i64 @finish_mode(i64 %mode)
  %f2 = invoke i64 @rt_resource_finish(ptr %w, i64 %fail2) to label %fin2 unwind label %lp_taken
fin2:
  %ferr2 = icmp ne i64 %f2, 0
  call void @rt_counted_release(ptr %s)
  br i1 %ferr2, label %ret_finish_err, label %ret_ok

ret_ok:
  %okv = phi i64 [ %i1, %fin1 ], [ %i1, %fin2 ]
  %ok = insertvalue { i64, i64 } { i64 0, i64 undef }, i64 %okv, 1
  ret { i64, i64 } %ok

ret_finish_err:
  ; `defer w.finish()?`: the finish's Err becomes the function's result.
  %fe = phi i64 [ %f1, %fin1 ], [ %f2, %fin2 ]
  %err = insertvalue { i64, i64 } { i64 1, i64 undef }, i64 %fe, 1
  ret { i64, i64 } %err

lp_open:
  %e1 = landingpad { ptr, i32 } cleanup
  call void @rt_resource_abandon(ptr %w)
  call void @rt_counted_release(ptr %s)
  resume { ptr, i32 } %e1

lp_taken:
  %e2 = landingpad { ptr, i32 } cleanup
  call void @rt_counted_release(ptr %s)
  resume { ptr, i32 } %e2
}
