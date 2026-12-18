module Mosaic;
import "std:generation" as gen;

record Row { key:u32, words:List<u32>, }
record Port { rows:List<Row>, }
record Request { seed:u32, layer:u32, x:u32, y:u32, z:u32, ports:List<Port>, }

// A word outside the four-color palette never matches a candidate.
fn color(port:Port)->u32 {
    return port.rows.at_or(0,Row{key:0,words:[]}).words.at_or(0,4);
}

fn generate(request:Request)->List<Row> {
    let empty=Port{rows:[]};
    let authored=request.ports.at_or(0,empty).rows;
    if length(authored)>0 { return authored; }

    let excluded=color(request.ports.at_or(1,empty));
    let preferred=color(request.ports.at_or(2,empty));
    let left=color(request.ports.at_or(3,empty));
    let above=color(request.ports.at_or(4,empty));
    let rules:List<gen.Constraint>=[
        gen.Constraint{id:1,hard:true,weight:0},
        gen.Constraint{id:2,hard:false,weight:3},
        gen.Constraint{id:3,hard:false,weight:2},
        gen.Constraint{id:4,hard:false,weight:2}
    ];
    let palette:List<u32>=[0,1,2,3];
    let candidates=palette.map(fn(i)=>gen.Candidate{
        key:i,passes:[i!=excluded,i==preferred,i==left,i==above]
    });
    let best=gen.search(rules,candidates,4,1);
    return best.fold(fn(report)=>report.ranked.map(fn(v)=>Row{key:1,words:[v.key]}),fn(u)=>[]);
}
