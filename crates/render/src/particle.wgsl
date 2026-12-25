struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) position: vec3f,
    @location(1) corner: vec2f,
    @location(2) color: vec4f,
}

@vertex
fn vertex(
    @builtin(vertex_index) index: u32,
    @location(0) origin: vec3f,
    @location(1) color: vec4f,
) -> Fragment {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    // Far away ones are drawn larger, or they would vanish.
    let size = 0.4 + 0.0016 * max(dot(origin - frame.position, frame.forward), 0.0);
    let offset = normalize(frame.right) * corner.x + normalize(frame.up) * corner.y;
    var out: Fragment;
    out.position = origin + offset * size;
    out.clip = project(out.position - frame.position);
    out.corner = corner;
    out.color = color;
    return out;
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4f {
    if dot(in.corner, in.corner) > 1.0 {
        discard;
    }
    return vec4f(finish(in.color.rgb, in.position), 1.0);
}
