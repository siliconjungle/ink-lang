module Draw;
import "std:random" as rng;

fn draw(seed:u32,slot:u32)->u32 {
    let stream=rng.stream_v1(seed,"draw");
    let choice=rng.weighted_v1(stream,slot,[50,30,15,5]);
    return choice.fold(fn(i)=>i+1,fn(u)=>0);
}
