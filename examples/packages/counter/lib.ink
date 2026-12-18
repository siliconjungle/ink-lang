module Counter;
record Count { value:u32, }
state Current:Count = Count{value:0};
event changed:Count;
fn cap()->u32 { return 100; }
fn clamp(n:u32)->u32 { if n > cap() { return cap(); } return n; }
change add(n:u32)->Count reads(Current) writes(Current) emits(changed) {
    Current = Count { value:clamp(Current.value+n) };
    emit changed(Current);
    return Current;
}
