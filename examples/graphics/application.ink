module Swatch;
import "std:application" as app;
import "std:render" as render;

fn configuration()->app.Configuration {
    let size=app.Size{width:96,height:64};
    return app.Configuration{
        id:"org.ink.swatch", title:"Ink • Swatch",
        size:app.Size{width:576,height:384}, render_size:size,
        buffers:[app.Asset{name:"settings",path:"settings.bin"}], audio:[],
    };
}

fn frame()->render.Frame {
    let paint=render.Pass{
        vertex:"corner", fragment:"paint", topology:render.Topology.Triangles,
        blend:false, attachments:[render.clear("surface",255)],
        bindings:[render.Binding{
            slot:0, source:"settings", resource:render.Resource.Uniform,
            vertex:false, fragment:true,
        }], draw:render.direct(3,1),
    };
    return render.Frame{textures:[],passes:[paint]};
}

record Session { color:u32, running:Bool, }
state Current:Session=Session{color:0,running:true};
event changed:u32;

fn advance(s:Session,active:Bool)->Session {
    if !active { return s; }
    if s.color==2 { return Session{color:0,running:s.running}; }
    return Session{color:s.color+1,running:s.running};
}
fn reduce(s:Session,e:app.Event)->Session {
    return match e {
        app.Event.Key(k) => advance(s,k.down && !k.repeat),
        app.Event.Button(b) => advance(s,b.down),
        app.Event.Close => Session{color:s.color,running:false},
        app.Event.Pointer(pointer) => s, app.Event.Wheel(wheel) => s,
        app.Event.Resize(size) => s, app.Event.Focus(focus) => s,
        app.Event.Text(text) => s, app.Event.Completion(result) => s,
        app.Event.Fault(fault) => s,
    };
}
fn timed(s:Session,entry:app.TimedEvent)->Session {
    return match entry.event {
        app.ExtendedEvent.Basic(e) => reduce(s,e),
        app.ExtendedEvent.PadButton(p) => advance(s,p.index==0 && p.value>0.5),
        app.ExtendedEvent.Visible(visible) => s, app.ExtendedEvent.PointerLocked(locked) => s,
        app.ExtendedEvent.Controller(controller) => s, app.ExtendedEvent.Axis(axis) => s,
        app.ExtendedEvent.Asset(asset) => s, app.ExtendedEvent.Device(available) => s,
        app.ExtendedEvent.AudioEnded(id) => s,
    };
}
fn reduce_events(initial:Session,events:List<app.TimedEvent>)->Session {
    return foldl(events,initial,fn(e)=>fn(session)=>timed(session,e));
}
change step(input:app.TimedInput)->app.Output reads(Current) writes(Current) emits(changed) {
    let previous=Current.color;
    Current=reduce_events(Current,input.events);
    if Current.color!=previous { emit changed(Current.color); }
    if !Current.running { return app.output([app.quit()],false); }
    return app.output([app.upload("settings",[Current.color,input.sequence,0,0])],true);
}

graphics {
    @group(0) @binding(0)
    uniform settings:Vec4<u32>;

    @vertex @builtin(position)
    fn corner(@builtin(vertex_index) i:u32)->Vec4<f32> {
        let x=f32((i << 1u) & 2u);
        let y=f32(i & 2u);
        return Vec4<f32>(x*2.0-1.0,y*2.0-1.0,0.0,1.0);
    }

    @fragment @location(0)
    fn paint()->Vec4<f32> {
        if settings.x==0u {return Vec4<f32>(0.0,0.0,1.0,1.0);}
        if settings.x==1u {return Vec4<f32>(1.0,0.0,0.0,1.0);}
        return Vec4<f32>(0.0,1.0,0.0,1.0);
    }
}
