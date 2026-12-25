struct Fragment {
    @builtin(position) clip: vec4f,
    @location(0) position: vec3f,
    @location(1) texel: vec2f,
}

@vertex
fn vertex(
    @location(0) corner: vec2f,
    @location(1) texel: vec2f,
    @location(6) row_x: vec4f,
    @location(7) row_y: vec4f,
    @location(8) row_z: vec4f,
) -> Fragment {
    let local = vec4f(corner, 0.0, 1.0);
    let position = vec3f(dot(row_x, local), dot(row_y, local), dot(row_z, local));
    return Fragment(project(position - frame.position), position, texel);
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4f {
    let color = textureLoad(base, vec2i(in.texel), 0);
    if color.a < 0.5 {
        discard;
    }
    return vec4f(finish(color.rgb, in.position), 1.0);
}
