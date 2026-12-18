module Field;
import "std:application" as app;
import "std:render" as render;
import "std:random" as random;
import "std:graphics" as gfx;

// A public, synthetic load for exercising an entire update and draw. The CPU
// produces an independently keyed color at every address at every step.
fn configuration()->app.Configuration {
    let size=app.Size{width:512,height:512};
    return app.Configuration{
        id:"org.ink.field",title:"Ink • Color field",size:size,render_size:size,
        buffers:[app.Asset{name:"words",path:"field.bin"}],audio:[],
    };
}
fn frame()->render.Frame {
    let fill=render.Pass{
        vertex:"screen",fragment:"field",topology:render.Topology.Triangles,blend:false,
        attachments:[render.clear("grid",255)],
        bindings:[render.Binding{slot:0,source:"words",resource:render.Resource.ReadOnlyStorage,vertex:false,fragment:true}],
        draw:render.direct(3,1),
    };
    let copy=render.Pass{
        vertex:"screen",fragment:"present",topology:render.Topology.Triangles,blend:false,
        attachments:[render.clear("surface",255)],
        bindings:[render.Binding{slot:1,source:"grid",resource:render.Resource.FloatTexture,vertex:false,fragment:true}],
        draw:render.direct(3,1),
    };
    return render.Frame{
        textures:[render.Texture{name:"grid",scale:1,format:render.TextureFormat.Rgba8Unorm}],
        passes:[fill,copy],
    };
}
fn colors(seed:u32)->List<u32> {
    let b:Buffer<u32>=buffer_fill(4096,0);
    let pixels=repeat(4096,b,fn(i)=>fn(output)=>output.set(i,random.word_v1(seed,i)));
    return pixels.freeze();
}
fn stays_open(e:app.Event)->Bool {
    return match e {
        app.Event.Key(k)=>true,app.Event.Pointer(p)=>true,app.Event.Button(b)=>true,
        app.Event.Wheel(w)=>true,app.Event.Resize(size)=>true,app.Event.Focus(f)=>true,
        app.Event.Text(t)=>true,app.Event.Completion(c)=>true,app.Event.Fault(err)=>true,
        app.Event.Close=>false,
    };
}
fn running(events:List<app.Event>)->Bool {
    return foldl(events,true,fn(e)=>fn(live)=>live && stays_open(e));
}
state Clock:u32=0;
event advanced:u32;
change step(input:app.Input)->app.Output reads(Clock) writes(Clock) emits(advanced) {
    if !running(input.events) { return app.output([app.quit()],false); }
    Clock=Clock+1;
    emit advanced(Clock);
    return app.output([app.upload("words",colors(Clock))],true);
}
graphics {
    @group(0) @binding(0) storage colors: Array<u32>;
    @group(0) @binding(1) texture layer: Texture2D<f32>;
    @vertex @builtin(position)
    fn screen(@builtin(vertex_index) i:u32)->Vec4<f32> {
        let x=f32((i << 1u) & 2u);
        let y=f32(i & 2u);
        return Vec4<f32>(x*2.0-1.0,y*2.0-1.0,0.0,1.0);
    }
    @fragment @location(0)
    fn field(@builtin(position) p:Vec4<f32>)->Vec4<f32> {
        let index=u32(p.y)/8u*64u+u32(p.x)/8u;
        if index>=arrayLength(&colors) {return Vec4<f32>(1.0,0.0,0.0,1.0);}
        let word=colors[index];
        let rgb=Vec3<u32>(word & 255u,(word >> 8u) & 255u,(word >> 16u) & 255u);
        return Vec4<f32>(Vec3<f32>(rgb)/255.0,1.0);
    }
    @fragment @location(0)
    fn present(@builtin(position) p:Vec4<f32>)->Vec4<f32> {
        return gfx.sample_nearest(layer,p.xy/Vec2<f32>(512.0));
    }
}
