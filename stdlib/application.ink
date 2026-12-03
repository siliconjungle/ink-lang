module Ink.Application;

// Ordered application input and effects. These are ordinary source values;
// the host performs commands only after the state transition has committed.
record Size { width:u32, height:u32, }
record Asset { name:String, path:String, }
record Configuration {
    id:String, title:String, size:Size, render_size:Size,
    buffers:List<Asset>, audio:List<Asset>,
}
record Key { code:String, down:Bool, repeat:Bool, }
record Point { x:f32, y:f32, }
record Pointer { position:Option<Point>, delta:Point, }
record Button { button:u32, down:Bool, }
record Wheel { x:f32, y:f32, mode:u32, }
record Completion { token:u32, result:Result<List<u32>,String>, }
record Fault { operation:String, message:String, }
enum Event {
    Key(Key), Pointer(Pointer), Button(Button), Wheel(Wheel), Resize(Size),
    Focus(Bool), Text(String), Completion(Completion), Fault(Fault), Close,
}
record Input { sequence:u32, dt:f32, events:List<Event>, }

record Upload { name:String, words:List<u32>, }
record Play { id:u32, asset:String, gain:f32, looping:Bool, }
record Store { token:u32, key:String, bytes:List<u32>, }
record Load { token:u32, key:String, }
enum Command {
    Upload(Upload), Title(String), PointerLock(Bool), CursorVisible(Bool), Quit,
    Play(Play), Stop(u32), Store(Store), Load(Load),
}
record Output { commands:List<Command>, present:Bool, }

fn upload(name:String,words:List<u32>)->Command {
    return Command.Upload(Upload{name:name,words:words});
}
fn upload_floats(name:String,values:List<f32>)->Command {
    return upload(name,values.map(fn(value)=>f32_bits(value)));
}
fn title(value:String)->Command { return Command.Title(value); }
fn pointer_lock(value:Bool)->Command { return Command.PointerLock(value); }
fn cursor_visible(value:Bool)->Command { return Command.CursorVisible(value); }
fn quit()->Command { return Command.Quit; }
fn play(id:u32,asset:String,gain:f32,looping:Bool)->Command {
    return Command.Play(Play{id:id,asset:asset,gain:gain,looping:looping});
}
fn stop(id:u32)->Command { return Command.Stop(id); }
fn store(token:u32,key:String,bytes:List<u32>)->Command {
    return Command.Store(Store{token:token,key:key,bytes:bytes});
}
fn load(token:u32,key:String)->Command { return Command.Load(Load{token:token,key:key}); }
fn output(commands:List<Command>,present:Bool)->Output {
    return Output{commands:commands,present:present};
}
