module generation_tests;
import "std:random" as rng;

fn test_word_v1()->Bool {
    return rng.word_v1(0,0)==2462723854;
}

fn test_weighted_single_positive()->Bool {
    return rng.weighted_v1(17,23,[0,42,0])==Some(1);
}

fn test_sample_preserves_prefix()->Bool {
    let a=rng.sample_v1(5,12,3);
    let b=rng.sample_v1(5,12,6);
    return a==b.map(fn(xs)=>xs.take(3));
}
