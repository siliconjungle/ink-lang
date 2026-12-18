module Ink.Graphics;

// Graphics functions live in the shader numerical domain. Call inside graphics blocks.
graphics {
    fn sample_nearest(art:Texture2D<f32>, uv:Vec2<f32>) -> Vec4<f32> {
        let size=Vec2<i32>(textureDimensions(art));
        let pixel=clamp(Vec2<i32>(uv*Vec2<f32>(size)),Vec2<i32>(0),size-Vec2<i32>(1));
        return textureLoad(art,pixel,0);
    }
    fn srgb_channel(linear:f32)->f32 {
        if linear<=0.0031308 {return 12.92*linear;}
        return 1.055*pow(linear,1.0/2.4)-0.055;
    }
    fn srgb(linear:Vec3<f32>)->Vec3<f32> {
        return Vec3<f32>(srgb_channel(linear.r),srgb_channel(linear.g),srgb_channel(linear.b));
    }
}
