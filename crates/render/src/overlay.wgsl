@group(0) @binding(0) var atlas: texture_2d<f32>;

struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) texel: vec2f,
    @location(1) color: vec4f,
}

@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    // Left, top, right and bottom.
    @location(0) target_edges: vec4f,
    @location(1) source_edges: vec4f,
    @location(2) color: vec4f,
) -> Fragment {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    let position = mix(target_edges.xy, target_edges.zw, corner);
    let texel = mix(source_edges.xy, source_edges.zw, corner);
    return Fragment(vec4f(position, 1.0, 1.0), texel, color);
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4f {
    let color = textureLoad(atlas, vec2i(in.texel), 0) * in.color;
    if color.a == 0.0 {
        discard;
    }
    return color;
}
