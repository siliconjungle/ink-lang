record Pair{left:f32,right:f32,}
record Owners{left:Buffer<u32>,right:Buffer<u32>,}
state Stored:Pair=Pair{left:-0.0,right:f32_from_bits(2141266757)};
state Sequence:List<u32>=[];
event Seen:u32;
change operand(value:f32,side:u32)->f32 reads(Sequence) writes(Sequence) emits(Seen){Sequence=Sequence.concat([side]);emit Seen(side);return value;}
change base(value:f32)->Pair reads(Sequence) writes(Sequence) emits(Seen){let left=operand(value,1);return Pair{left:left,right:2.0};}
change step(value:f32,reject:Bool)->Result<List<u32>,String> reads(Sequence) writes(Sequence,Stored) emits(Seen){
 let changed=Pair{..base(value),right:operand(value,2)};
 if reject{return Err("reject");}Stored=changed;return Ok([f32_bits(changed.left),f32_bits(changed.right)]);
}
query words()->List<u32> reads(Stored){return [f32_bits(Stored.left),f32_bits(Stored.right)];}
query order()->List<u32> reads(Sequence){return Sequence;}
fn owned_values()->List<u32>{let original=Owners{left:buffer([1,2]),right:buffer([3])};let changed=Owners{..original,left:buffer([8])};return changed.left.freeze().concat(changed.right.freeze());}
query owners()->List<u32>{return owned_values();}
