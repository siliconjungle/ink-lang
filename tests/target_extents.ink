module TargetExtents;
import "std:application" as app;
import "std:render" as gpu;
import "std:depth" as depth;

// At launch, the fixed map and the shared scene are both 64x48.
// Clearing the scene must preserve the nearer red fragment in the map.
fn configuration()->app.Configuration {
    let size=app.Size{width:64,height:48};
    return app.Configuration{id:"org.ink.extents",title:"Depth extents",
        size:size,render_size:size,buffers:[],audio:[]};
}
state Clock:u32=0;
event advanced:u32;
change step(input:app.Input)->app.Output reads(Clock) writes(Clock) emits(advanced) {
    Clock=Clock+1;
    emit advanced(Clock);
    return app.output([],true);
}
fn paint(v:String,f:String,a:gpu.Attachment)->gpu.Pass {
    return gpu.Pass{vertex:v,fragment:f,topology:gpu.Topology.Triangles,blend:false,
        attachments:[a],bindings:[],draw:gpu.direct(3,1)};
}
fn fetch(slot:u32,id:String)->gpu.Binding {
    return gpu.Binding{slot:slot,source:id,resource:gpu.Resource.FloatTexture,vertex:false,fragment:true};
}
fn frame()->depth.SizedFrame {
    let fmt=gpu.TextureFormat.Rgba8Unorm;
    let scene=depth.relative(gpu.Texture{name:"scene",scale:1,format:fmt});
    let fixed=depth.fixed("atlas",64,48,fmt);
    let strip=depth.fixed("strip",91,17,fmt);
    let red=paint("nearPoint","red",gpu.clear("atlas",255));
    let green=paint("farPoint","green",gpu.clear("scene",255));
    let blue=paint("midPoint","blue",gpu.load("atlas"));
    let rect=paint("midPoint","blue",gpu.clear("strip",255));
    let present=gpu.Pass{vertex:"nearPoint",fragment:"present",topology:gpu.Topology.Triangles,blend:false,
        attachments:[gpu.clear("surface",255)],bindings:[fetch(0,"atlas"),fetch(1,"scene"),fetch(2,"strip")],
        draw:gpu.direct(3,1)};
    return depth.SizedFrame{textures:[fixed,scene,strip],passes:[
        depth.layer(red,depth.Depth.Clear),depth.layer(green,depth.Depth.Clear),
        depth.layer(blue,depth.Depth.Test),depth.layer(rect,depth.Depth.Clear),
        depth.layer(present,depth.Depth.Disabled)]};
}
graphics {
    @group(0) @binding(0) texture lightMap:Texture2D<f32>;
    @group(0) @binding(1) texture sceneMap:Texture2D<f32>;
    @group(0) @binding(2) texture stripMap:Texture2D<f32>;
    fn coords(i:u32,z:f32)->Vec4<f32> {
        let x=f32((i<<1u)&2u);
        let y=f32(i&2u);
        return Vec4<f32>(x*2.0-1.0,y*2.0-1.0,z,1.0);
    }
    @vertex @builtin(position)
    fn nearPoint(@builtin(vertex_index) i:u32)->Vec4<f32> {return coords(i,0.1);}
    @vertex @builtin(position)
    fn midPoint(@builtin(vertex_index) i:u32)->Vec4<f32> {return coords(i,0.5);}
    @vertex @builtin(position)
    // Reverse the scene triangle so both sides of @builtin(front_facing)
    // are exercised offscreen, before the final surface copy.
    fn farPoint(@builtin(vertex_index) i:u32)->Vec4<f32> {return coords(2u-i,0.9);}
    @fragment @location(0)
    fn red(@builtin(front_facing) front:Bool)->Vec4<f32> {
        return Vec4<f32>(select(0.0,1.0,front),0.0,0.0,1.0);
    }
    @fragment @location(0)
    fn green(@builtin(front_facing) front:Bool)->Vec4<f32> {
        return Vec4<f32>(0.0,select(1.0,0.0,front),0.0,1.0);
    }
    @fragment @location(0)
    fn blue()->Vec4<f32> {return Vec4<f32>(0.0,0.0,1.0,1.0);}
    @fragment @location(0)
    fn present(@builtin(position) p:Vec4<f32>)->Vec4<f32> {
        let i=Vec2<i32>(p.xy);
        let corner=Vec2<i32>(90,16);
        return Vec4<f32>(textureLoad(lightMap,i,0).r,textureLoad(sceneMap,i,0).g,
            textureLoad(stripMap,corner,0).b,1.0);
    }
}
