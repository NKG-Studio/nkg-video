@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

// Bilinear samples combine adjacent taps of a 9x9 Gaussian kernel.
@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let step = 1.0 / vec2f(textureDimensions(scene));
    let offsets = array<f32, 5>(-3.35, -1.43, 0.0, 1.43, 3.35);
    let weights = array<f32, 5>(0.094, 0.304, 0.204, 0.304, 0.094);
    var rgb = vec3f(0.0);
    for (var y=0; y<5; y++) {
        for (var x=0; x<5; x++) {
            let uv = (pos.xy + vec2f(offsets[x], offsets[y])) * step;
            rgb += textureSampleLevel(scene, linear_sampler, uv, 0.0).rgb * weights[x] * weights[y];
        }
    }
    // Limit glare from bright, saturated footage underneath text and controls.
    let luma = dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
    return vec4f(mix(vec3f(luma), rgb, 0.66) * 0.30, 1.0);
}
