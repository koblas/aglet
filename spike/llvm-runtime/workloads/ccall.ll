; A dummy foreign function for the stack-switch measurement: the cheapest
; possible C call, so the switch cost is what shows.
define i64 @c_dummy(i64 %x) noinline uwtable {
  %r = add i64 %x, 1
  ret i64 %r
}
