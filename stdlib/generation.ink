module ink.std.generation;

// A candidate supplies outcomes of domain predicates in rule order. Hard
// failures veto it. Soft passes earn their weight. Rule IDs explain failures.
record Constraint { id:u32, hard:Bool, weight:u32, }
record Candidate { key:u32, passes:List<Bool>, }
record Score { key:u32, index:u32, valid:Bool, shape_ok:Bool, points:u64, missed:List<u32>, }
record Report { scores:List<Score>, ranked:List<Score>, truncated:Bool, }
record Budget { remaining:u32, depth:u32, }
record Split { parent:Budget, child:Budget, }

fn reserve(parent:Budget,want:u32)->Split {
    let n=choose(parent.depth==0,0,choose(parent.remaining<want,parent.remaining,want));
    let d=choose(parent.depth==0,0,parent.depth-1);
    return Split{parent:Budget{remaining:parent.remaining-n,depth:parent.depth},
        child:Budget{remaining:n,depth:d}};
}

fn assess(rules:List<Constraint>,candidate:Candidate,index:u32)->Score {
    let shape=length(rules)==length(candidate.passes);
    var valid:Bool=shape;
    var missed:Buffer<u32>=Buffer.empty();
    var total:u64=0;
    var i:u32=0;
    for rule in rules {
        let pass=candidate.passes.at_or(i,false);
        if !pass {
            missed=missed.push(rule.id);
            valid=valid && !rule.hard;
        }
        if pass && !rule.hard { total=total+word_widen_u32_to_u64(rule.weight); }
        i=i+1;
    }
    return Score{key:candidate.key,index:index,valid:valid,shape_ok:shape,
        points:total,missed:missed.freeze()};
}

// Use authored keys to break ties. The ordinal distinguishes duplicate keys.
fn precedes(a:Score,b:Score)->Bool {
    if a.points!=b.points { return a.points>b.points; }
    if a.key!=b.key { return a.key<b.key; }
    return a.index<b.index;
}
fn insert(top:List<Score>,item:Score,keep:u32)->List<Score> {
    if !item.valid || keep==0 { return top; }
    var earlier:u32=0;
    for entry in top {
        if precedes(entry,item) { earlier=earlier+1; }
    }
    if earlier>=keep { return top; }
    return top.take(earlier).concat([item]).concat(top.drop(earlier)).take(keep);
}
// Both ranking width and predicate work are bounded by caller-supplied limits.
// Oversized rule sets fail closed, never silently losing a hard constraint.
fn search(rules:List<Constraint>,candidates:List<Candidate>,visits:u32,keep:u32)->Option<Report> {
    if length(rules)>256 || visits>4096 || keep>64 { return None; }
    var scores:Buffer<Score>=Buffer.empty();
    var top:List<Score>=[];
    var i:u32=0;
    for candidate in candidates.take(visits) {
        let score=assess(rules,candidate,i);
        scores=scores.push(score);
        top=insert(top,score,keep);
        i=i+1;
    }
    return Some(Report{scores:scores.freeze(),ranked:top,truncated:length(candidates)>i});
}
