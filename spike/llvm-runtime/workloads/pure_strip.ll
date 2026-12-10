; pure_sieve with the back-edge check strip-mined: each loop runs in strips
; of at most 4096 iterations with no check inside, and checks once per strip.
; The strip bodies stay vectorizable, and a strip of 4096 simple iterations
; bounds the time between checks to microseconds. This is the shape the
; compiler would give any loop whose body it can bound.

declare ptr @rt_preempt_flag()
declare void @rt_yield()
declare ptr @calloc(i64, i64)
declare void @free(ptr)
declare i64 @llvm.smin.i64(i64, i64)

define i64 @pure_sieve_strip(i64 %n) uwtable {
entry:
  %flag = call ptr @rt_preempt_flag()
  %mark = call ptr @calloc(i64 %n, i64 1)
  br label %outer

outer:
  %i = phi i64 [ 2, %entry ], [ %i1, %outer.next ]
  %ii = mul nsw i64 %i, %i
  %go = icmp slt i64 %ii, %n
  br i1 %go, label %outer.body, label %count.pre

outer.body:
  %mp = getelementptr inbounds i8, ptr %mark, i64 %i
  %mv = load i8, ptr %mp
  %isprime = icmp eq i8 %mv, 0
  br i1 %isprime, label %strip, label %outer.next

; marking: strips of 4096 iterations
strip:
  %s0 = phi i64 [ %ii, %outer.body ], [ %j.end, %strip.check ]
  %sin = icmp slt i64 %s0, %n
  br i1 %sin, label %strip.pre, label %outer.next

strip.pre:
  %span = mul nsw i64 %i, 4096
  %lim0 = add nsw i64 %s0, %span
  %lim = call i64 @llvm.smin.i64(i64 %lim0, i64 %n)
  br label %inner

inner:
  %j = phi i64 [ %s0, %strip.pre ], [ %j1, %inner ]
  %jp = getelementptr inbounds i8, ptr %mark, i64 %j
  store i8 1, ptr %jp
  %j1 = add nsw i64 %j, %i
  %jin = icmp slt i64 %j1, %lim
  br i1 %jin, label %inner, label %strip.end

strip.end:
  %j.end = phi i64 [ %j1, %inner ]
  %w1 = load atomic i8, ptr %flag monotonic, align 1
  %y1 = icmp ne i8 %w1, 0
  br i1 %y1, label %strip.yield, label %strip.check, !prof !0

strip.yield:
  call void @rt_yield()
  br label %strip.check

strip.check:
  br label %strip

outer.next:
  %i1 = add nsw i64 %i, 1
  br label %outer

; counting: strips of 4096 iterations
count.pre:
  br label %cstrip

cstrip:
  %c0 = phi i64 [ 2, %count.pre ], [ %cl, %cstrip.check ]
  %acc0 = phi i64 [ 0, %count.pre ], [ %acc.end, %cstrip.check ]
  %cin = icmp slt i64 %c0, %n
  br i1 %cin, label %cstrip.pre, label %fin

cstrip.pre:
  %cl0 = add nsw i64 %c0, 4096
  %cl = call i64 @llvm.smin.i64(i64 %cl0, i64 %n)
  br label %count

count:
  %c = phi i64 [ %c0, %cstrip.pre ], [ %c1, %count ]
  %acc = phi i64 [ %acc0, %cstrip.pre ], [ %acc1, %count ]
  %cp = getelementptr inbounds i8, ptr %mark, i64 %c
  %cv = load i8, ptr %cp
  %z = icmp eq i8 %cv, 0
  %ze = zext i1 %z to i64
  %acc1 = add nsw i64 %acc, %ze
  %c1 = add nsw i64 %c, 1
  %more = icmp slt i64 %c1, %cl
  br i1 %more, label %count, label %cstrip.end

cstrip.end:
  %acc.end = phi i64 [ %acc1, %count ]
  %w2 = load atomic i8, ptr %flag monotonic, align 1
  %y2 = icmp ne i8 %w2, 0
  br i1 %y2, label %cstrip.yield, label %cstrip.check, !prof !0

cstrip.yield:
  call void @rt_yield()
  br label %cstrip.check

cstrip.check:
  br label %cstrip

fin:
  call void @free(ptr %mark)
  ret i64 %acc0
}

!0 = !{!"branch_weights", i32 1, i32 4000}
