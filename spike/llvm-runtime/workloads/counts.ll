; #699: counted buffers, copy on write, and the atomic switch for storage
; that crosses tasks. Hand-written IR of what the compiler would emit.
;
; A buffer (the storage of a String, Bytes, List, or a Map/Set node) is
;   { i64 rc, i64 len, i64 cap, data... }
; rc's top bit is SHARED: set once the storage has crossed tasks. Below it
; is the count. While SHARED is clear the count is plain (only one task can
; reach the storage); once set, every change is an atomic read-modify-write.
; A count operation reads rc once and branches on the sign, so storage that
; never crosses tasks pays a load, a test and a predicted branch.
;
; List<Int> is used for copy on write; List<String> (a list of pointers to
; flat buffers) for marking, since marking must reach nested storage.

declare ptr @rt_buf_alloc(i64)
declare ptr @rt_buf_realloc(ptr, i64)
declare void @rt_buf_free(ptr)
declare void @rt_note_copy(i64)
declare void @rt_note_mark()
declare void @rt_trap(i32) noreturn
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)
declare i64 @llvm.umax.i64(i64, i64)

; ---- counts ----

define void @agl_retain(ptr %p) alwaysinline nounwind {
entry:
  %rc = load atomic i64, ptr %p monotonic, align 8
  %sh = icmp slt i64 %rc, 0
  br i1 %sh, label %atomic, label %plain, !prof !0
plain:
  %n = add i64 %rc, 1
  store i64 %n, ptr %p, align 8
  ret void
atomic:
  %old = atomicrmw add ptr %p, i64 1 monotonic, align 8
  ret void
}

; Release of flat storage (String, Bytes, List<Int>).
define void @agl_release(ptr %p) alwaysinline nounwind {
entry:
  %rc = load atomic i64, ptr %p monotonic, align 8
  %sh = icmp slt i64 %rc, 0
  br i1 %sh, label %atomic, label %plain, !prof !0
plain:
  %last = icmp eq i64 %rc, 1
  br i1 %last, label %free, label %dec
dec:
  %n = sub i64 %rc, 1
  store i64 %n, ptr %p, align 8
  ret void
atomic:
  %old = atomicrmw sub ptr %p, i64 1 release, align 8
  %cnt = and i64 %old, 9223372036854775807
  %alast = icmp eq i64 %cnt, 1
  br i1 %alast, label %afree, label %done
afree:
  fence acquire
  br label %free
free:
  call void @rt_buf_free(ptr %p)
  ret void
done:
  ret void
}

; Release of a List<String>: the last release releases every element.
define void @agl_release_ls(ptr %p) nounwind {
entry:
  %rc = load atomic i64, ptr %p monotonic, align 8
  %sh = icmp slt i64 %rc, 0
  br i1 %sh, label %atomic, label %plain, !prof !0
plain:
  %last = icmp eq i64 %rc, 1
  br i1 %last, label %free, label %dec
dec:
  %n = sub i64 %rc, 1
  store i64 %n, ptr %p, align 8
  ret void
atomic:
  %old = atomicrmw sub ptr %p, i64 1 release, align 8
  %cnt = and i64 %old, 9223372036854775807
  %alast = icmp eq i64 %cnt, 1
  br i1 %alast, label %afree, label %done
afree:
  fence acquire
  br label %free
free:
  %lp = getelementptr i64, ptr %p, i64 1
  %len = load i64, ptr %lp, align 8
  br label %loop
loop:
  %i = phi i64 [ 0, %free ], [ %i1, %body ]
  %more = icmp ult i64 %i, %len
  br i1 %more, label %body, label %end
body:
  %ep = getelementptr i64, ptr %p, i64 3
  %slot = getelementptr ptr, ptr %ep, i64 %i
  %e = load ptr, ptr %slot, align 8
  call void @agl_release(ptr %e)
  %i1 = add i64 %i, 1
  br label %loop
end:
  call void @rt_buf_free(ptr %p)
  ret void
done:
  ret void
}

; A mutating operation may update in place when the count is one (shared
; or not: a SHARED buffer whose other owners have all released is unique
; again). Acquire, so the other tasks' writes before their release are seen.
define i1 @agl_unique(ptr %p) alwaysinline nounwind {
  %rc = load atomic i64, ptr %p acquire, align 8
  %cnt = and i64 %rc, 9223372036854775807
  %u = icmp eq i64 %cnt, 1
  ret i1 %u
}

; ---- List<Int> ----

define ptr @agl_list_new(i64 %cap) nounwind {
  %c = call i64 @llvm.umax.i64(i64 %cap, i64 4)
  %b8 = shl i64 %c, 3
  %bytes = add i64 %b8, 24
  %p = call ptr @rt_buf_alloc(i64 %bytes)
  store i64 1, ptr %p, align 8
  %lp = getelementptr i64, ptr %p, i64 1
  store i64 0, ptr %lp, align 8
  %cp = getelementptr i64, ptr %p, i64 2
  store i64 %c, ptr %cp, align 8
  ret ptr %p
}

; A fresh buffer holding the first %len elements of %b, with capacity %cap.
; This is the one copy that "mutating a value that has several owners" makes.
define ptr @agl_list_copy(ptr %b, i64 %len, i64 %cap) nounwind {
  %nb = call ptr @agl_list_new(i64 %cap)
  %src = getelementptr i64, ptr %b, i64 3
  %dst = getelementptr i64, ptr %nb, i64 3
  %bytes = shl i64 %len, 3
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %src, i64 %bytes, i1 false)
  call void @rt_note_copy(i64 %bytes)
  %lp = getelementptr i64, ptr %nb, i64 1
  store i64 %len, ptr %lp, align 8
  call void @agl_release(ptr %b)
  ret ptr %nb
}

; xs.push(v) with `mut xs`: the parameter is the address of the caller's
; slot, so a copy or a growth can replace the buffer the caller sees.
define void @agl_list_push(ptr %slot, i64 %v) nounwind {
entry:
  %b = load ptr, ptr %slot, align 8
  %lp = getelementptr i64, ptr %b, i64 1
  %len = load i64, ptr %lp, align 8
  %cp = getelementptr i64, ptr %b, i64 2
  %cap = load i64, ptr %cp, align 8
  %u = call i1 @agl_unique(ptr %b)
  br i1 %u, label %own, label %copy, !prof !1
own:
  %full = icmp eq i64 %len, %cap
  br i1 %full, label %grow, label %write
grow:
  %nc = shl i64 %cap, 1
  %nb8 = shl i64 %nc, 3
  %nbytes = add i64 %nb8, 24
  %g = call ptr @rt_buf_realloc(ptr %b, i64 %nbytes)
  %gcp = getelementptr i64, ptr %g, i64 2
  store i64 %nc, ptr %gcp, align 8
  store ptr %g, ptr %slot, align 8
  br label %write
copy:
  %l2 = shl i64 %len, 1
  %c2 = call i64 @llvm.umax.i64(i64 %l2, i64 4)
  %c = call ptr @agl_list_copy(ptr %b, i64 %len, i64 %c2)
  store ptr %c, ptr %slot, align 8
  br label %write
write:
  %w = phi ptr [ %b, %own ], [ %g, %grow ], [ %c, %copy ]
  %d = getelementptr i64, ptr %w, i64 3
  %e = getelementptr i64, ptr %d, i64 %len
  store i64 %v, ptr %e, align 8
  %wl = getelementptr i64, ptr %w, i64 1
  %len1 = add i64 %len, 1
  store i64 %len1, ptr %wl, align 8
  ret void
}

; xs[i] = v with `mut xs`. An index out of range traps (code 2).
define void @agl_list_set(ptr %slot, i64 %i, i64 %v) {
entry:
  %b = load ptr, ptr %slot, align 8
  %lp = getelementptr i64, ptr %b, i64 1
  %len = load i64, ptr %lp, align 8
  %in = icmp ult i64 %i, %len
  br i1 %in, label %ok, label %oob, !prof !1
oob:
  call void @rt_trap(i32 2)
  unreachable
ok:
  %u = call i1 @agl_unique(ptr %b)
  br i1 %u, label %write, label %copy, !prof !1
copy:
  %cp = getelementptr i64, ptr %b, i64 2
  %cap = load i64, ptr %cp, align 8
  %c = call ptr @agl_list_copy(ptr %b, i64 %len, i64 %cap)
  store ptr %c, ptr %slot, align 8
  br label %write
write:
  %w = phi ptr [ %b, %ok ], [ %c, %copy ]
  %d = getelementptr i64, ptr %w, i64 3
  %e = getelementptr i64, ptr %d, i64 %i
  store i64 %v, ptr %e, align 8
  ret void
}

; xs[i] with a read parameter: a borrow, so no count operation at all.
define i64 @agl_list_get(ptr %b, i64 %i) {
entry:
  %lp = getelementptr i64, ptr %b, i64 1
  %len = load i64, ptr %lp, align 8
  %in = icmp ult i64 %i, %len
  br i1 %in, label %ok, label %oob, !prof !1
oob:
  call void @rt_trap(i32 2)
  unreachable
ok:
  %d = getelementptr i64, ptr %b, i64 3
  %e = getelementptr i64, ptr %d, i64 %i
  %v = load i64, ptr %e, align 8
  ret i64 %v
}

; ---- crossing tasks ----

; Marks flat storage SHARED. Called only while every owner is in the
; sending task, so the plain store cannot race.
define void @agl_mark(ptr %p) alwaysinline nounwind {
entry:
  %rc = load atomic i64, ptr %p monotonic, align 8
  %sh = icmp slt i64 %rc, 0
  br i1 %sh, label %done, label %mark
mark:
  %m = or i64 %rc, -9223372036854775808
  store i64 %m, ptr %p, align 8
  call void @rt_note_mark()
  br label %done
done:
  ret void
}

; A flat value about to cross tasks: moved when unique (nothing to do),
; otherwise marked.
define void @agl_share(ptr %p) nounwind {
  %rc = load atomic i64, ptr %p monotonic, align 8
  %one = icmp eq i64 %rc, 1
  br i1 %one, label %done, label %mark
mark:
  call void @agl_mark(ptr %p)
  br label %done
done:
  ret void
}

; A List<String> about to cross tasks. Already SHARED: its elements are
; SHARED too (marked with it, and agl_ls_push marks any added since). Unique: the list moves, but an element can still have
; an owner in this task, so each element is shared on its own. Several
; owners: the list and every element are marked.
define void @agl_share_ls(ptr %p) nounwind {
entry:
  %rc = load atomic i64, ptr %p monotonic, align 8
  %sh = icmp slt i64 %rc, 0
  br i1 %sh, label %done, label %which
which:
  %one = icmp eq i64 %rc, 1
  br i1 %one, label %walk, label %markself
markself:
  call void @agl_mark(ptr %p)
  br label %walk
walk:
  %lp = getelementptr i64, ptr %p, i64 1
  %len = load i64, ptr %lp, align 8
  br label %loop
loop:
  %i = phi i64 [ 0, %walk ], [ %i1, %next ]
  %more = icmp ult i64 %i, %len
  br i1 %more, label %body, label %done
body:
  %ep = getelementptr i64, ptr %p, i64 3
  %slot = getelementptr ptr, ptr %ep, i64 %i
  %e = load ptr, ptr %slot, align 8
  br i1 %one, label %el_share, label %el_mark
el_share:
  call void @agl_share(ptr %e)
  br label %next
el_mark:
  call void @agl_mark(ptr %e)
  br label %next
next:
  %i1 = add i64 %i, 1
  br label %loop
done:
  ret void
}

; xs.push(e) on a List<String> with `mut xs`; the list takes over the
; caller's reference to `e`. Invariant: every element of SHARED storage is
; SHARED, which is what lets agl_share_ls stop at a marked list. A SHARED
; list whose other owners have released is unique again and updated in
; place, so an element stored into it is marked first. A shared list is
; copied first; the copy is fresh and unmarked, and each element gains an
; owner.
define void @agl_ls_push(ptr %slot, ptr %e) nounwind {
entry:
  %b = load ptr, ptr %slot, align 8
  %lp = getelementptr i64, ptr %b, i64 1
  %len = load i64, ptr %lp, align 8
  %cp = getelementptr i64, ptr %b, i64 2
  %cap = load i64, ptr %cp, align 8
  %u = call i1 @agl_unique(ptr %b)
  br i1 %u, label %own, label %copy, !prof !1
own:
  %rc = load atomic i64, ptr %b monotonic, align 8
  %sh = icmp slt i64 %rc, 0
  br i1 %sh, label %mark, label %room
mark:
  call void @agl_mark(ptr %e)
  br label %room
room:
  %full = icmp eq i64 %len, %cap
  br i1 %full, label %grow, label %write
grow:
  %nc = shl i64 %cap, 1
  %nb8 = shl i64 %nc, 3
  %nbytes = add i64 %nb8, 24
  %g = call ptr @rt_buf_realloc(ptr %b, i64 %nbytes)
  %gcp = getelementptr i64, ptr %g, i64 2
  store i64 %nc, ptr %gcp, align 8
  store ptr %g, ptr %slot, align 8
  br label %write
copy:
  %l2 = shl i64 %len, 1
  %c2 = call i64 @llvm.umax.i64(i64 %l2, i64 4)
  %c = call ptr @agl_list_new(i64 %c2)
  %src = getelementptr i64, ptr %b, i64 3
  %dst = getelementptr i64, ptr %c, i64 3
  %bytes = shl i64 %len, 3
  call void @llvm.memcpy.p0.p0.i64(ptr %dst, ptr %src, i64 %bytes, i1 false)
  call void @rt_note_copy(i64 %bytes)
  br label %retain
retain:
  %i = phi i64 [ 0, %copy ], [ %i1, %retain_body ]
  %more = icmp ult i64 %i, %len
  br i1 %more, label %retain_body, label %copied
retain_body:
  %ep = getelementptr ptr, ptr %dst, i64 %i
  %el = load ptr, ptr %ep, align 8
  call void @agl_retain(ptr %el)
  %i1 = add i64 %i, 1
  br label %retain
copied:
  %clp = getelementptr i64, ptr %c, i64 1
  store i64 %len, ptr %clp, align 8
  call void @agl_release_ls(ptr %b)
  store ptr %c, ptr %slot, align 8
  br label %write
write:
  %w = phi ptr [ %b, %room ], [ %g, %grow ], [ %c, %copied ]
  %d = getelementptr i64, ptr %w, i64 3
  %slotp = getelementptr ptr, ptr %d, i64 %len
  store ptr %e, ptr %slotp, align 8
  %wl = getelementptr i64, ptr %w, i64 1
  %len1 = add i64 %len, 1
  store i64 %len1, ptr %wl, align 8
  ret void
}

; Plain count operations with no SHARED test: what a backend that skipped
; marking would emit. Used only by the negative control.
define void @agl_retain_plain(ptr %p) nounwind {
  %rc = load i64, ptr %p, align 8
  %n = add i64 %rc, 1
  store i64 %n, ptr %p, align 8
  ret void
}

define void @agl_release_plain_nofree(ptr %p) nounwind {
  %rc = load i64, ptr %p, align 8
  %n = sub i64 %rc, 1
  store i64 %n, ptr %p, align 8
  ret void
}

!0 = !{!"branch_weights", i32 1, i32 2000}
!1 = !{!"branch_weights", i32 2000, i32 1}
