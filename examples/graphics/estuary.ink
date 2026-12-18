module Estuary;
import "std:application" as app;
import "std:render" as render;
import "std:random" as random;
import "std:graphics" as gfx;

// The causeway, channel and station are fixed. The seed controls the
// coastline, vegetation and weather. Click, press a key or the first pad
// button to change the season and send a fresh pulse along the channel.
fn configuration()->app.Configuration {
    let size=app.Size{width:1024,height:1024};
    return app.Configuration{
        id:"org.ink.estuary",title:"Ink • Estuary",size:size,render_size:size,
        buffers:[app.Asset{name:"words",path:"field.bin"}],audio:[app.Asset{name:"chime",path:"chime.wav"}],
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

record Session { season:u32, running:Bool, }
state Current:Session=Session{season:0,running:true};
state Clock:u32=0;
state Cells:List<u32>=[];
event weather:u32;
fn advance(s:Session,active:Bool)->Session {
    if !active { return s; }
    return Session{season:s.season+1,running:s.running};
}
fn reduce(s:Session,e:app.Event)->Session {
    return match e {
        app.Event.Key(k) => advance(s,k.down && !k.repeat),
        app.Event.Button(b) => advance(s,b.down),
        app.Event.Close => Session{season:s.season,running:false},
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

// Levels occupy the low byte. The high bits carry terrain, a per-tile
// pattern and the animation phase. Neighbours all read the previous tick.
fn square(n:u32)->u32 { return n*n; }
fn terrain(x:u32,y:u32,key:u32,noise:u32)->u32 {
    // The station and its two jetties always have an open north-south inlet.
    if (x>=25 && x<=29 && y>=29 && y<=33) || (x>=19 && x<=43 && (y==31 || y==32)) { return 6; }
    if x>=30 && x<=34 { return 0; }
    let west=square(x-16)+square(y-37);
    let east=square(x-49)+square(y-23);
    let distance=choose(west<east,west,east);
    let shelf=random.word_v1(key,wrapping_shr(x,2)+wrapping_shr(y,2)*16) & 63;
    let depth=distance+shelf+(noise & 31);
    if depth>369 { return 0; }
    if depth>308 { return 1; }
    if depth>265 { return 2; }
    if depth>198 { return 3; }
    if (noise & 768)==0 { return 5; }
    return 4;
}
fn cell(old:List<u32>,i:u32,clock:u32,key:u32,pulse:Bool)->u32 {
    let x=i & 63;
    let y=wrapping_shr(i,6);
    let noise=random.word_v1(key,i);
    let kind=terrain(x,y,key,noise);
    let left=old.at_or(i-1,0) & 255;
    let right=old.at_or(i+1,0) & 255;
    let north=old.at_or(i-64,0) & 255;
    let south=old.at_or(i+64,0) & 255;
    let prior=old.at_or(i,0) & 255;
    let smoothed=wrapping_shr(left+right+north+south+4*prior,3);
    let tide=random.word_v1(clock,i);
    let source=x==0 || y==0 || x==63 || y==63 || (tide & 1023)==0;
    let wave=pulse && x>=30 && x<=34 && y>=24 && y<=27;
    let water=choose(wave,255,choose(source,tide & 127,smoothed));
    let phase=(clock+wrapping_shr(noise,16)) & 15;
    return choose(kind<2,water,0)+kind*256+(wrapping_shr(noise,8) & 15)*4096+phase*65536;
}
fn evolve(old:List<u32>,clock:u32,season:u32,pulse:Bool)->List<u32> {
    let key=random.word_v1(9731,season);
    let b:Buffer<u32>=buffer_fill(4096,0);
    let next=repeat(4096,b,fn(i)=>fn(out)=>out.set(i,cell(old,i,clock,key,pulse)));
    return next.freeze();
}
change step(input:app.TimedInput)->app.Output reads(Current,Clock,Cells) writes(Current,Clock,Cells) emits(weather) {
    let before=Current.season;
    Current=reduce_events(Current,input.events);
    if !Current.running { return app.output([app.quit()],false); }
    Clock=Clock+1;
    let pulse=Current.season!=before;
    Cells=evolve(Cells,Clock,Current.season,pulse);
    emit weather(Current.season);
    let update=app.upload("words",Cells);
    if pulse && (before & 63)==0 {
        return app.output([update,app.play(1,"chime",0.125,false),app.store(1,"season",[Current.season & 255])],true);
    }
    return app.output([update],true);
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
        let u=u32(p.x);
        let v=u32(p.y);
        let index=v/16u*64u+u/16u;
        if index>=arrayLength(&colors) {return Vec4<f32>(1.0,0.0,0.0,1.0);}
        let word=colors[index];
        let x=u & 15u;
        let y=v & 15u;
        let kind=(word >> 8u) & 15u;
        let fleck=(word >> 12u) & 15u;
        let phase=(word >> 16u) & 15u;
        let foam=(word & 255u) >> 1u;
        var rgb=Vec3<u32>(14u,57u,85u)+Vec3<u32>(foam/2u,foam,foam);
        if kind==1u {rgb=Vec3<u32>(35u,111u,128u)+Vec3<u32>(foam,foam,foam/2u);}
        if kind<2u && y==fleck && ((x+phase) & 15u)<6u {rgb=rgb+Vec3<u32>(22u,17u,15u);}
        if kind==2u {rgb=Vec3<u32>(232u,197u,143u);}
        if kind==3u {rgb=Vec3<u32>(166u,181u,112u);}
        if kind==4u || kind==5u {
            rgb=Vec3<u32>(83u,141u,101u);
            if (x+fleck+2u*y)%23u==0u {rgb=Vec3<u32>(125u,170u,105u);}
        }
        if kind==5u {
            let dx=x-8u;
            let dy=y-7u;
            if dx*dx+dy*dy<48u { rgb=Vec3<u32>(26u,77u,74u); }
            if dx*dx+(dy+2u)*(dy+2u)<32u { rgb=Vec3<u32>(44u,110u,81u); }
        }
        if kind==6u {
            rgb=Vec3<u32>(175u,102u,64u);
            if (x & 3u)!=0u && y>0u {rgb=Vec3<u32>(217u,154u,88u);}
            if u>=416u && u<448u && v>=480u && v<512u {rgb=Vec3<u32>(244u,85u,56u);}
        }
        return Vec4<f32>(Vec3<f32>(rgb)/255.0,1.0);
    }
    @fragment @location(0)
    fn present(@builtin(position) p:Vec4<f32>)->Vec4<f32> {
        return gfx.sample_nearest(layer,p.xy/Vec2<f32>(1024.0));
    }
}
