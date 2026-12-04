module evidence_pipelines;

pub fn selected_total(xs:List<u32>,cut:u32)->u32 {
    return sum(xs.filter(fn(x)=>x<cut).map(fn(x)=>x*3+1));
}

pub fn shifted_total(xs:List<u32>,bias:u32)->u32 {
    return sum(xs.map(fn(x)=>x+bias).map(fn(x)=>x*7));
}

pub fn every_below(xs:List<u32>,cut:u32)->Bool {
    return foldl(xs,true,fn(x)=>fn(acc)=>acc && x<cut);
}

pub fn rounded_steps(xs:List<f32>,scale:f32,bias:f32)->List<f32> {
    return xs.map(fn(x)=>x*scale).map(fn(x)=>x+bias);
}
