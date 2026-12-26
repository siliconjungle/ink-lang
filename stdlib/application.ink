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
// Controller buttons and axes use the standard gamepad index order.
// Connected numbers are stable for a connection, never an account identifier.
record Controller { id:u32, connected:Bool, }
record Control { id:u32, index:u32, value:f32, }
record AssetStatus { name:String, resident:Bool, }
enum Event {
    Key(Key), Pointer(Pointer), Button(Button), Wheel(Wheel), Resize(Size),
    Focus(Bool), Text(String), Completion(Completion), Fault(Fault), Close,
}
enum ExtendedEvent {
    Basic(Event), Visible(Bool), PointerLocked(Bool), Controller(Controller),
    Axis(Control), PadButton(Control), Asset(AssetStatus),
    Device(Bool), AudioEnded(u32),
}
record Input { sequence:u32, dt:f32, events:List<Event>, }

// The alternate step signature retains per-event monotonic seconds.
record TimedEvent { seconds:f64, event:ExtendedEvent, }
record TimedInput { sequence:u32, dt:f32, events:List<TimedEvent>, }

record Upload { name:String, words:List<u32>, }
record Play { id:u32, asset:String, gain:f32, looping:Bool, }
record Store { token:u32, key:String, bytes:List<u32>, }
record Load { token:u32, key:String, }
record Stream { token:u32, asset:String, offset:u32, length:u32, }
record Volume { id:u32, gain:f32, }
// Regions use physical render pixels from the top left of the output.
record Region { x:u32, y:u32, width:u32, height:u32, }
enum Command {
    Upload(Upload), Title(String), PointerLock(Bool), CursorVisible(Bool), Quit,
    Play(Play), Stop(u32), Store(Store), Load(Load),
    Stream(Stream), Prefetch(String), Release(String), Volume(Volume), Subview(List<Region>),
}
record Output { commands:List<Command>, present:Bool, }

// Start another rendering of the frame graph. The following uploads
// affect this rendering and persist until overwritten, as usual. Only
// the specified rectangles replace pixels from the previous rendering.
// The base rendering and all subviews are presented together.
fn subview(regions:List<Region>)->Command { return Command.Subview(regions); }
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

fn stream(token:u32,asset:String,offset:u32,length:u32)->Command {
    return Command.Stream(Stream{token:token,asset:asset,offset:offset,length:length});
}
fn prefetch(asset:String)->Command { return Command.Prefetch(asset); }
fn release(asset:String)->Command { return Command.Release(asset); }
fn volume(id:u32,gain:f32)->Command { return Command.Volume(Volume{id:id,gain:gain}); }
