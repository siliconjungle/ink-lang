module Graphics.WordTarget;
import "std:render" as render;

// The leftmost column replaces the clear word. Both values have their high
// bit set. Every pixel should be green after the second pass.
fn frame()->render.Frame {
    let fill=render.Pass{
        vertex:"screen",fragment:"storeWord",topology:render.Topology.Triangles,blend:false,
        attachments:[render.clear("labels",0xfedcba98)],
        bindings:[],draw:render.direct(3,1),
    };
    let inspect=render.Pass{
        vertex:"screen",fragment:"verifyWord",topology:render.Topology.Triangles,blend:false,
        attachments:[render.clear("surface",255)],
        bindings:[render.Binding{slot:1,source:"labels",resource:render.Resource.FloatTexture,vertex:false,fragment:true}],
        draw:render.direct(3,1),
    };
    return render.Frame{
        textures:[render.Texture{name:"labels",scale:1,format:render.TextureFormat.Rgba8Unorm}],
        passes:[fill,inspect],
    };
}

graphics {
    @group(0) @binding(1) texture labels:Texture2D<u32>;
    @vertex @builtin(position)
    fn screen(@builtin(vertex_index) i:u32)->Vec4<f32> {
        return Vec4<f32>(f32(i&1u)*4.0-1.0,f32(i>>1u)*4.0-1.0,0.0,1.0);
    }
    @fragment @location(0)
    fn storeWord(@builtin(position) p:Vec4<f32>)->u32 {
        if p.x>=1.0 {discard;}
        return 0x80000001u;
    }
    @fragment @location(0)
    fn verifyWord(@builtin(position) p:Vec4<f32>)->Vec4<f32> {
        let expected=select(0x98badcfeu,0x80000001u,p.x<1.0);
        let value=textureLoad(labels,Vec2<i32>(p.xy),0).x;
        if value!=expected {return Vec4<f32>(1.0,0.0,0.0,1.0);}
        return Vec4<f32>(0.0,1.0,0.0,1.0);
    }
}
