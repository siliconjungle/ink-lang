module Mosaic;

record Row { key:u32, words:List<u32>, }
record Port { rows:List<Row>, }
record Request { seed:u32, layer:u32, x:u32, y:u32, z:u32, ports:List<Port>, }

// A word outside the four-color palette never matches a candidate.
fn color(port:Port)->u32 {
    return port.rows.at_or(0,Row{key:0,words:[]}).words.at_or(0,4);
}

// Keep only the winner. Equal scores favor the lowest key, then source order.
record Pick { key:u32, allowed:Bool, points:u64, }
fn best(candidates:List<Pick>,visits:u32)->Option<u32> {
    if visits>4096 { return None; }
    var chosen:Pick=Pick{key:0,allowed:false,points:0};
    for v in candidates.take(visits) {
        if v.allowed && (!chosen.allowed || v.points>chosen.points ||
            (v.points==chosen.points && v.key<chosen.key)) {
            chosen=v;
        }
    }
    if chosen.allowed { return Some(chosen.key); }
    return None;
}
// The package decides how to score the host-provided values.
fn points(k:u32,preferred:u32,left:u32,above:u32)->u64 {
    return choose(k==preferred,3,0)+choose(k==left,2,0)+choose(k==above,2,0);
}

fn generate(request:Request)->List<Row> {
    let empty=Port{rows:[]};
    let authored=request.ports.at_or(0,empty).rows;
    if length(authored)>0 { return authored; }

    let excluded=color(request.ports.at_or(1,empty));
    let preferred=color(request.ports.at_or(2,empty));
    let left=color(request.ports.at_or(3,empty));
    let above=color(request.ports.at_or(4,empty));
    let palette:List<u32>=[0,1,2,3];
    let candidates=palette.map(fn(k)=>Pick{
        key:k, allowed:k!=excluded, points:points(k,preferred,left,above)
    });
    return best(candidates,4).fold(fn(k)=>[Row{key:1,words:[k]}],fn(u)=>[]);
}
