module composed_word_graph;
enum Error { Cancelled, }
record Row { amount:u64, channel:u64, enabled:Bool, }
record Summary { left:u64, right:u64, joined:u64, }
state Left:Table<u64,Row> = Table.empty();
state Right:Table<u64,Row> = Table.empty();
keep leftA:u64=sum(Left.values().filter(fn(r)=>r.enabled && r.channel==0).map(fn(r)=>r.amount));
keep leftB:u64=sum(Left.values().filter(fn(r)=>r.enabled && r.channel==1).map(fn(r)=>r.amount));
keep rightA:u64=sum(Right.values().filter(fn(r)=>r.enabled && r.channel==0).map(fn(r)=>r.amount));
keep rightB:u64=sum(Right.values().filter(fn(r)=>r.enabled && r.channel==1).map(fn(r)=>r.amount));
event edited:u64;

change leftPut(key:u64,row:Row,cancel:Bool)->Result<Unit,Error> writes(Left) emits(edited) {
 Left.put(key,row);emit edited(key);if cancel {return Err(Error.Cancelled);}return Ok(());
}
change rightPut(key:u64,row:Row,cancel:Bool)->Result<Unit,Error> writes(Right) emits(edited) {
 Right.put(key,row);emit edited(key);if cancel {return Err(Error.Cancelled);}return Ok(());
}
change leftRemove(key:u64)->Unit writes(Left) {Left.remove(key);return ();}
change rightRemove(key:u64)->Unit writes(Right) {Right.remove(key);return ();}
change both(key:u64,a:Row,b:Row,cancel:Bool)->Result<Summary,Error>
 writes(Left,Right) reads(leftA,leftB,rightA,rightB) emits(edited) {
 leftPut(key,a,false);let intermediate=stats();rightPut(key,b,cancel);return Ok(intermediate);
}
query stats()->Summary reads(leftA,leftB,rightA,rightB) {
 return Summary{left:leftA+leftB,right:rightA+rightB,joined:leftA*rightA+leftB*rightB};
}
query joined()->u64 reads(leftA,leftB,rightA,rightB) {return leftA*rightA+leftB*rightB;}
query leftTotal()->u64 reads(leftA,leftB) {return leftA+leftB;}
query rightTotal()->u64 reads(rightA,rightB) {return rightA+rightB;}
