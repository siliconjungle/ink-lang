module Fill;
import "std:random" as rng;

record Row { key:u32, words:List<u32>, }
record Port { rows:List<Row>, }
record Request { seed:u32, layer:u32, x:u32, y:u32, z:u32, ports:List<Port>, }

// Preserve supplied rows exactly. Generate a weighted alternative only in
// empty cells. A caller can change the sampling table in an ordinary package.
fn generate(request:Request)->List<Row> {
    let authored=request.ports.at_or(0,Port{rows:[]}).rows;
    if length(authored)>0 { return authored; }
    let seed=rng.stream_v1(request.seed,"fill");
    let cell=rng.spatial_v1(seed,request.x,request.y,request.z);
    let choice=rng.weighted_v1(cell,0,[50,30,15,5]);
    return choice.fold(fn(i)=>[Row{key:1,words:[i]}],fn(u)=>[]);
}
