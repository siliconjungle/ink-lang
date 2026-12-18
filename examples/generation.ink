module generation_examples;
import "std:random" as rng;
import "std:generation" as gen;

// Every named stream and draw can be reproduced without a global cursor.
fn stream(seed:u32,name:String)->u32 { return rng.stream_v1(seed,name); }
fn word(seed:u32,slot:u32)->u32 { return rng.word_v1(seed,slot); }
fn space(seed:u32,x:u32,y:u32,z:u32)->u32 { return rng.spatial_v1(seed,x,y,z); }
fn below(seed:u32,slot:u32,bound:u32)->Option<u32> { return rng.below_v1(seed,slot,bound); }
fn pick(seed:u32,slot:u32,weights:List<u32>)->Option<u32> {
    return rng.weighted_v1(seed,slot,weights);
}
fn sample(seed:u32,size:u32,take:u32)->Option<List<u32>> {
    return rng.sample_v1(seed,size,take);
}
fn select(visits:u32,keep:u32)->Option<gen.Report> {
    let rules:List<gen.Constraint>=[
        gen.Constraint{id:10,hard:true,weight:0},
        gen.Constraint{id:20,hard:false,weight:4294967295},
        gen.Constraint{id:30,hard:false,weight:1}
    ];
    let candidates:List<gen.Candidate>=[
        gen.Candidate{key:8,passes:[true,true,true]},
        gen.Candidate{key:2,passes:[false,true,true]},
        gen.Candidate{key:4,passes:[true,true,true]},
        gen.Candidate{key:9,passes:[true,false,true]},
        gen.Candidate{key:1,passes:[true,true]}
    ];
    return gen.search(rules,candidates,visits,keep);
}
fn reserve(remaining:u32,depth:u32,want:u32)->gen.Split {
    return gen.reserve(gen.Budget{remaining:remaining,depth:depth},want);
}
