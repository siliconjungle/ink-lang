module Palette;
import "std:random" as rng;

// Choose a pigment by position. Keep the stream name and slot mapping stable
// when existing seeds should produce the same colors after an upgrade.
fn shade(seed:u32, cell:u32, weights:List<u32>)->u32 {
    let stream = rng.stream_v1(seed, "pigments");
    let draw = rng.weighted_v1(stream, cell, weights);
    return match draw { Some(index) => index, None => 0, };
}
