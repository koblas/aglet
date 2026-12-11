; #699: two open risks from #697.
;
; 1. Stack probes. A frame larger than the guard page can move sp past the
;    guard and write into whatever mapping lies below. With
;    "probe-stack"="inline-asm" LLVM touches each page of a large frame in
;    order, so the guard page is always hit first. The two functions below
;    are the same 64 KiB frame (more than a 4 KiB or a 16 KiB guard page),
;    with and without the attribute.
;
; 2. A switch point on a cleanup path. A landing pad that reaches a switch
;    point while a trap unwinds is a compiler bug; the runtime detects it.

declare void @probe_sink(ptr)
declare void @rt_yield()
declare void @rt_trap(i32) noreturn
declare ptr @rt_counted_new(i64)
declare void @rt_counted_release(ptr)
declare i32 @__gcc_personality_v0(...)

define void @big_frame_probed() noinline "probe-stack"="inline-asm" {
  %a = alloca [65536 x i8], align 16
  store volatile i8 1, ptr %a, align 16
  call void @probe_sink(ptr %a)
  ret void
}

define void @big_frame_unprobed() noinline {
  %a = alloca [65536 x i8], align 16
  store volatile i8 1, ptr %a, align 16
  call void @probe_sink(ptr %a)
  ret void
}

; A task whose landing pad (wrongly) yields while the trap unwinds.
define void @unwind_switch_task(ptr %arg) uwtable personality ptr @__gcc_personality_v0 {
entry:
  %c = call ptr @rt_counted_new(i64 5)
  invoke void @rt_trap(i32 11) to label %unreach unwind label %lp
unreach:
  unreachable
lp:
  %e = landingpad { ptr, i32 } cleanup
  call void @rt_yield()
  call void @rt_counted_release(ptr %c)
  resume { ptr, i32 } %e
}
