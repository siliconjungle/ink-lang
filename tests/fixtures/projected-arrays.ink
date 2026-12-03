module projected_array_history;
record Cell{value:f32,wide:f64,tag:u32,rows:List<u32>,}
state Count:u32=0;
state Last:Cell=Cell{value:0.0,wide:0.0f64,tag:0,rows:[0,0]};
event Observed:u32;

// The callee signatures follow this caller, including its fixed-array result.
change step(index:u32,value:f32,wide:f64,reject:Bool)->Result<Cell,String>
 reads(Count) writes(Count,Last) emits(Observed){
 let chosen=receive().at_or(choose_index(index),default_cell(value,wide));
 Last=chosen;
 if reject{return Err("rollback");}return Ok(chosen);
}
change receive()->Array<Cell,2> reads(Count) writes(Count) emits(Observed){
 Count=Count+1;emit Observed(Count);
 return array<Cell,2>([
  Cell{value:f32_from_bits(2147483648),wide:f64_from_bits(9223372036854775808),tag:Count,rows:[Count,1]},
  Cell{value:f32_from_bits(2141266757),wide:f64_from_bits(9218868437227409972),tag:Count+1,rows:[Count,2]}
 ]);
}
change choose_index(index:u32)->u32 reads(Count) writes(Count) emits(Observed){
 Count=Count*10+2;emit Observed(Count);return index;
}
change default_cell(value:f32,wide:f64)->Cell reads(Count) writes(Count) emits(Observed){
 Count=Count*10+3;emit Observed(Count);
 return Cell{value:value,wide:wide,tag:Count,rows:[Count,99]};
}
query count_calls()->u32 reads(Count){return Count;}
query last_bits()->List<u64> reads(Last){return bits(Last);}
query copy(values:List<Cell>,index:u32,fallback:Cell)->Cell{return values.at_or(index,fallback);}
fn bits(cell:Cell)->List<u64>{
 return [word_widen_u32_to_u64(f32_bits(cell.value)),f64_bits(cell.wide),
         word_widen_u32_to_u64(cell.tag),word_widen_u32_to_u64(cell.rows.at_or(0,0)),
         word_widen_u32_to_u64(cell.rows.at_or(1,0))];
}
