; Fan-in through select (evaluation plan, group D): P producers each send M
; values on their own channel; one consumer selects over all of them plus a
; periodic timer, until every producer has closed.
;
;   loop {
;     select {
;       v = from_k.recv(io) => sum = sum + v
;       _ = tick.recv(io)   => { ticks = ticks + 1; tick = io.after(period) }
;     }
;   }
;
; A select is one runtime call over the listed receive arms (DOC-SPEC 15,
; select row). A closed arm is swapped out of the arm array.

declare ptr @rt_chan_new(i64)
declare void @rt_chan_retain(ptr)
declare void @rt_chan_release(ptr)
declare i32 @rt_chan_send(ptr, i64)
declare void @rt_chan_close(ptr)
declare void @rt_spawn(ptr, ptr)
declare i64 @rt_select_recv(ptr, i64, ptr, ptr)
declare ptr @rt_timer_chan(i64)
declare ptr @malloc(i64)
declare void @free(ptr)

; env: { ptr ch, i64 base, i64 m }
define void @fanin_producer(ptr %env) uwtable {
entry:
  %ch = load ptr, ptr %env
  %bp = getelementptr inbounds i64, ptr %env, i64 1
  %base = load i64, ptr %bp
  %mp = getelementptr inbounds i64, ptr %env, i64 2
  %m = load i64, ptr %mp
  call void @free(ptr %env)
  br label %loop

loop:
  %k = phi i64 [ 0, %entry ], [ %k1, %sent ]
  %more = icmp slt i64 %k, %m
  br i1 %more, label %send, label %done

send:
  %v = add i64 %base, %k
  %r = call i32 @rt_chan_send(ptr %ch, i64 %v)
  %closed = icmp ne i32 %r, 0
  %k1 = add i64 %k, 1
  br i1 %closed, label %done, label %sent

sent:
  br label %loop

done:
  call void @rt_chan_close(ptr %ch)
  call void @rt_chan_release(ptr %ch)
  ret void
}

; args: { i64 p, i64 m, i64 cap, i64 tick_ns, i64 sum, i64 count, i64 ticks }
define void @fanin_main(ptr %args) uwtable {
entry:
  %p = load i64, ptr %args
  %mp = getelementptr inbounds i64, ptr %args, i64 1
  %m = load i64, ptr %mp
  %capp = getelementptr inbounds i64, ptr %args, i64 2
  %cap = load i64, ptr %capp
  %tickp = getelementptr inbounds i64, ptr %args, i64 3
  %tick = load i64, ptr %tickp
  %arms = alloca [32 x ptr]
  %val = alloca i64
  %ok = alloca i32
  br label %spawn

spawn:
  %i = phi i64 [ 0, %entry ], [ %i1, %spawn.body ]
  %sp = icmp slt i64 %i, %p
  br i1 %sp, label %spawn.body, label %start

spawn.body:
  %ch = call ptr @rt_chan_new(i64 %cap)
  call void @rt_chan_retain(ptr %ch)
  %slot = getelementptr inbounds ptr, ptr %arms, i64 %i
  store ptr %ch, ptr %slot
  %env = call ptr @malloc(i64 24)
  store ptr %ch, ptr %env
  %e1 = getelementptr inbounds i64, ptr %env, i64 1
  %base = mul i64 %i, %m
  store i64 %base, ptr %e1
  %e2 = getelementptr inbounds i64, ptr %env, i64 2
  store i64 %m, ptr %e2
  call void @rt_spawn(ptr @fanin_producer, ptr %env)
  %i1 = add i64 %i, 1
  br label %spawn

start:
  %t0 = call ptr @rt_timer_chan(i64 %tick)
  %tslot0 = getelementptr inbounds ptr, ptr %arms, i64 %p
  store ptr %t0, ptr %tslot0
  br label %loop

loop:
  %open = phi i64 [ %p, %start ], [ %open, %on_tick ], [ %open, %on_value ], [ %last, %on_closed ]
  %timer = phi ptr [ %t0, %start ], [ %t1, %on_tick ], [ %timer, %on_value ], [ %timer, %on_closed ]
  %sum = phi i64 [ 0, %start ], [ %sum, %on_tick ], [ %sum1, %on_value ], [ %sum, %on_closed ]
  %count = phi i64 [ 0, %start ], [ %count, %on_tick ], [ %count1, %on_value ], [ %count, %on_closed ]
  %ticks = phi i64 [ 0, %start ], [ %ticks1, %on_tick ], [ %ticks, %on_value ], [ %ticks, %on_closed ]
  %anyopen = icmp sgt i64 %open, 0
  br i1 %anyopen, label %select, label %done

select:
  %n = add i64 %open, 1
  %arm = call i64 @rt_select_recv(ptr %arms, i64 %n, ptr %val, ptr %ok)
  %istick = icmp eq i64 %arm, %open
  br i1 %istick, label %on_tick, label %producer

on_tick:
  %ticks1 = add i64 %ticks, 1
  call void @rt_chan_release(ptr %timer)
  %t1 = call ptr @rt_timer_chan(i64 %tick)
  %tslot = getelementptr inbounds ptr, ptr %arms, i64 %open
  store ptr %t1, ptr %tslot
  br label %loop

producer:
  %okv = load i32, ptr %ok
  %got = icmp ne i32 %okv, 0
  br i1 %got, label %on_value, label %on_closed

on_value:
  %v = load i64, ptr %val
  %sum1 = add i64 %sum, %v
  %count1 = add i64 %count, 1
  br label %loop

on_closed:
  %aslot = getelementptr inbounds ptr, ptr %arms, i64 %arm
  %dead = load ptr, ptr %aslot
  call void @rt_chan_release(ptr %dead)
  %last = sub i64 %open, 1
  %lslot = getelementptr inbounds ptr, ptr %arms, i64 %last
  %lch = load ptr, ptr %lslot
  store ptr %lch, ptr %aslot
  store ptr %timer, ptr %lslot
  br label %loop

done:
  call void @rt_chan_release(ptr %timer)
  %o4 = getelementptr inbounds i64, ptr %args, i64 4
  store i64 %sum, ptr %o4
  %o5 = getelementptr inbounds i64, ptr %args, i64 5
  store i64 %count, ptr %o5
  %o6 = getelementptr inbounds i64, ptr %args, i64 6
  store i64 %ticks, ptr %o6
  ret void
}
