// turns one decoded yuv picture into rgba, cropped from the middle to the target's aspect,
// with the same bt.709 limited range matrix the cpu path uses

struct Crop {
    // offset xy and size zw of the part of the picture that fills the target, in 0..1 picture coordinates
    rect: vec4<f32>,
};

@group(0) @binding(0) var<uniform> crop: Crop;
@group(0) @binding(1) var y_tex: texture_2d<f32>;
@group(0) @binding(2) var u_tex: texture_2d<f32>;
@group(0) @binding(3) var v_tex: texture_2d<f32>;
@group(0) @binding(4) var samp: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VOut {
    let corner = vec2<f32>(f32(i & 1u), f32((i >> 1u) & 1u));
    var out: VOut;
    out.pos = vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
    out.uv = crop.rect.xy + corner * crop.rect.zw;
    return out;
}

@fragment
fn fs(in: VOut) -> @location(0) vec4<f32> {
    let luma = textureSample(y_tex, samp, in.uv).r * 255.0 - 16.0;
    let cb = textureSample(u_tex, samp, in.uv).r * 255.0 - 128.0;
    let cr = textureSample(v_tex, samp, in.uv).r * 255.0 - 128.0;
    let c = 1.1640625 * luma;
    let rgb = vec3<f32>(c + 1.79296875 * cr, c - 0.21484375 * cb - 0.53125 * cr, c + 2.11328125 * cb) / 255.0;
    return vec4<f32>(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
