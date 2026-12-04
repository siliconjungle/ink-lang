module immutable_library_queries;
import "../knowledge/libraries/invariant-values.ink" as values;
import "../knowledge/libraries/sorted_word_queries.ink" as queries;

fn query(model:values.SortedWords,key:u32)->Bool {
    return queries.contains(model,key);
}

fn numeric(items:List<f32>)->List<f32> {
    return items.map(fn(x)=>x*x+0.5);
}
