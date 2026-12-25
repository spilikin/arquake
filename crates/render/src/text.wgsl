@group(0) @binding(0) var font: texture_2d<f32>;

struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) texel: vec2f,
}

@vertex
fn vertex(@location(0) position: vec2f, @location(1) texel: vec2f) -> Fragment {
    return Fragment(vec4f(position, 1.0, 1.0), texel);
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4f {
    let color = textureLoad(font, vec2i(in.texel), 0);
    if color.a < 0.5 {
        discard;
    }
    return vec4f(color.rgb, 1.0);
}
