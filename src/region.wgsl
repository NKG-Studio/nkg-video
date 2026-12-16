struct Region {
    top_left: vec2<f32>,
    top_right: vec2<f32>,
    bottom_left: vec2<f32>,
    bottom_right: vec2<f32>,
    size: vec2<f32>,
    padding: vec2<f32>,
}
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> region: Region;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let positions = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(positions[index], 0.0, 1.0);
}

fn sample_pixel(p: vec2<i32>) -> vec4<f32> {
    return textureLoad(source, clamp(p, vec2(0), vec2<i32>(textureDimensions(source)) - vec2(1)), 0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = position.xy / region.size;
    let top = mix(region.top_left, region.top_right, uv.x);
    let bottom = mix(region.bottom_left, region.bottom_right, uv.x);
    let texel = mix(top, bottom, uv.y) - vec2(0.5);
    let base = vec2<i32>(floor(texel));
    let weight = fract(texel);
    // Input is already premultiplied in linear light, so transparent edges stay clean.
    return mix(mix(sample_pixel(base), sample_pixel(base + vec2(1, 0)), weight.x),
               mix(sample_pixel(base + vec2(0, 1)), sample_pixel(base + vec2(1, 1)), weight.x), weight.y);
}
