module two_root_word_join;
enum Error { Cancelled, }
event edited:u64;
record Summary { left:u64, right:u64, joined:u64, }
record Row { identity:u64, amount:u64, channel:u64, enabled:Bool, }
state Left:Table<u64,Row> = Table.empty();
state Right:Table<u64,Row> = Table.empty();
fn group_sum(rows:List<Row>,key:u64)->u64{return sum(rows.filter(fn(row)=>row.enabled && row.channel==key).map(fn(row)=>row.amount));}
fn joined_total(left:List<Row>,right:List<Row>)->u64{return sum(left.filter(fn(row)=>row.enabled).map(fn(row)=>sum(right.filter(fn(other)=>other.enabled && row.channel==other.channel).map(fn(other)=>row.amount*other.amount+row.identity*3+other.identity*5))));}
keep total:u64=joined_total(Left.values(),Right.values());
query leftGroup(key:u64)->u64 reads(Left){return group_sum(Left.values(),key);}
query rightGroup(key:u64)->u64 reads(Right){return group_sum(Right.values(),key);}
query joined()->u64 reads(total){return total;}
change leftPut(key:u64,row:Row,cancel:Bool)->Result<Unit,Error> writes(Left) emits(edited){Left.put(key,row);emit edited(key);if cancel{return Err(Error.Cancelled);}return Ok(());}
change rightPut(key:u64,row:Row,cancel:Bool)->Result<Unit,Error> writes(Right) emits(edited){Right.put(key,row);emit edited(key);if cancel{return Err(Error.Cancelled);}return Ok(());}
change leftRemove(key:u64)->Unit writes(Left){Left.remove(key);return ();}
change rightRemove(key:u64)->Unit writes(Right){Right.remove(key);return ();}

change both(key:u64,a:Row,b:Row,cancel:Bool)->Result<u64,Error> writes(Left,Right) reads(total) emits(edited){
 Left.put(key,a);let intermediate=joined();Right.put(key,b);emit edited(key);if cancel {return Err(Error.Cancelled);}return Ok(intermediate);
}

query leftTotal()->u64 reads(Left){return sum(Left.values().filter(fn(row)=>row.enabled).map(fn(row)=>row.amount));}
query rightTotal()->u64 reads(Right){return sum(Right.values().filter(fn(row)=>row.enabled).map(fn(row)=>row.amount));}
query stats()->Summary reads(Left,Right,total){return Summary{left:leftTotal(),right:rightTotal(),joined:joined()};}
