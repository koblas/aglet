; Question 3: a trap in a task releases its frames' counted values and runs
; abandon actions. Each frame that holds a counted value or a resource calls
; through `invoke`; its cleanup landing pad releases what the frame holds
; and resumes the unwind. The trap itself is `rt_trap`, a Rust panic that
; stops at the task's entry (the isolation boundary).
;
;   fn trap_task(io: Io) {
;     let a = counted(1)
;     let r = open_resource()            // a resource with an abandon action
;     level(3)
;     r.close()
;   }
;   fn level(depth: Int) {
;     let b = counted(2)
;     if depth == 0 { trap(7) } else { level(depth - 1) }
;   }

declare ptr @rt_counted_new(i64)
declare void @rt_counted_release(ptr)
declare ptr @rt_resource_open()
declare void @rt_resource_close(ptr)
declare void @rt_resource_abandon(ptr)
declare void @rt_trap(i32) noreturn
declare i32 @__gcc_personality_v0(...)

define void @trap_task(ptr %arg) uwtable personality ptr @__gcc_personality_v0 {
entry:
  %a = call ptr @rt_counted_new(i64 1)
  %r = call ptr @rt_resource_open()
  invoke void @trap_level(i64 3) to label %ok unwind label %lp

ok:
  call void @rt_resource_close(ptr %r)
  call void @rt_counted_release(ptr %a)
  ret void

lp:
  %e = landingpad { ptr, i32 } cleanup
  ; Failure exit: the resource's abandon action, then the counted release.
  call void @rt_resource_abandon(ptr %r)
  call void @rt_counted_release(ptr %a)
  resume { ptr, i32 } %e
}

define void @trap_level(i64 %depth) uwtable personality ptr @__gcc_personality_v0 {
entry:
  %b = call ptr @rt_counted_new(i64 2)
  %bottom = icmp eq i64 %depth, 0
  br i1 %bottom, label %trap, label %recurse

trap:
  invoke void @rt_trap(i32 7) to label %unreach unwind label %lp

recurse:
  %d1 = sub i64 %depth, 1
  invoke void @trap_level(i64 %d1) to label %ok unwind label %lp

ok:
  call void @rt_counted_release(ptr %b)
  ret void

unreach:
  unreachable

lp:
  %e = landingpad { ptr, i32 } cleanup
  call void @rt_counted_release(ptr %b)
  resume { ptr, i32 } %e
}

; The same work with no trap: the normal exits release.
define void @notrap_task(ptr %arg) uwtable personality ptr @__gcc_personality_v0 {
entry:
  %a = call ptr @rt_counted_new(i64 1)
  %r = call ptr @rt_resource_open()
  %b = call ptr @rt_counted_new(i64 2)
  call void @rt_counted_release(ptr %b)
  call void @rt_resource_close(ptr %r)
  call void @rt_counted_release(ptr %a)
  ret void
}
