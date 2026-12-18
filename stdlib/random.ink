module ink.std.random;

// Sequence format 1. This is reproducible procedural randomness, never secret
// key material. Keep versioned entry points stable when adding new sequences.
fn version()->u32 { return 1; }
fn mix_v1(x:u32)->u32 {
    let a=(x ^ wrapping_shr(x,16))*2246822507;
    let b=(a ^ wrapping_shr(a,13))*3266489909;
    return b ^ wrapping_shr(b,16);
}
fn word_v1(seed:u32,counter:u32)->u32 {
    return mix_v1(seed+2654435769*(counter+1));
}
fn stream_v1(seed:u32,name:String)->u32 {
    let start:u32=2166136261 ^ mix_v1(seed);
    let h=repeat_until(string_byte_len(name),start,fn(h)=>false,
        fn(i,h)=>(h ^ string_byte_at(name,i).fold(fn(b)=>b,fn(u)=>0))*16777619);
    return mix_v1(h);
}
// Coordinates use the low 32 bits of each signed grid coordinate.
fn spatial_v1(seed:u32,x:u32,y:u32,z:u32)->u32 {
    return word_v1(word_v1(word_v1(seed,x),y),z);
}

record Trial { word:u32, ready:Bool, }
fn try_word_v1(key:u32,counter:u32,threshold:u32)->Trial {
    let word=word_v1(key,counter);
    return Trial{word:word,ready:word>=threshold};
}
// The slot identifies a draw. Rejection within it cannot shift any other draw.
// Return None instead of introducing modulo bias on exhaustion.
fn below_v1(seed:u32,slot:u32,bound:u32)->Option<u32> {
    if bound==0 { return None; }
    let key=word_v1(seed,slot);
    let threshold=rem_or(0-bound,bound,0);
    let trial=repeat_until(64,Trial{word:0,ready:false},fn(t)=>t.ready,
        fn(i,t)=>try_word_v1(key,i,threshold));
    if trial.ready { return Some(rem_or(trial.word,bound,0)); }
    return None;
}
fn weighted_v1(seed:u32,slot:u32,weights:List<u32>)->Option<u32> {
    var total:u32=0;
    var overflow:Bool=false;
    for weight in weights {
        overflow=overflow || total+weight<total;
        total=total+weight;
    }
    if overflow || total==0 { return None; }
    let draw=below_v1(seed,slot,total).fold(fn(i)=>i,fn(u)=>total);
    var left:u32=0;
    var i:u32=0;
    var answer:Option<u32>=None;
    for weight in weights {
        if draw>=left && draw<left+weight { answer=Some(i); }
        left=left+weight;
        i=i+1;
    }
    return answer;
}
// Partial Fisher-Yates shuffle. Return positions so duplicate values are safe.
record Sample { pool:Buffer<u32>, valid:Bool, }
fn sample_step_v1(seed:u32,i:u32,size:u32,s:Sample)->Sample {
    let offset=below_v1(seed,i,size-i).fold(fn(n)=>n,fn(u)=>size);
    return Sample{pool:s.pool.swap(i,choose(offset<size,i+offset,i)),valid:offset<size};
}
fn sample_v1(seed:u32,size:u32,take:u32)->Option<List<u32>> {
    if take>size || size>1048576 { return None; }
    if take==0 { return Some([]); }
    let buffer0:Buffer<u32>=buffer_fill(size,0);
    let initial=Sample{pool:buffer0.map_indexed(fn(i,v)=>i),valid:true};
    let draw=repeat_until(take,initial,fn(s)=>!s.valid,fn(i,s)=>sample_step_v1(seed,i,size,s));
    if draw.valid { return Some(draw.pool.freeze().take(take)); }
    return None;
}
