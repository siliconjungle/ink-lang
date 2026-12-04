module procedural_assets;
import "../knowledge/libraries/procedural_words.ink" as generator;
import "../knowledge/libraries/codecs.ink" as codecs;
fn decode(words:List<u32>,maximum:u32)->Result<List<u32>,codecs.DecodeError> {
 return generator.decode(words,maximum);
}
fn numeric(xs:List<f32>)->List<f32> {return xs.map(fn(x)=>x*x+0.5);}
